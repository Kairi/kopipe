//! Runtime synchronization of customizable popup-internal keybindings via GPUI `Unbind` + `KeyBinding::load`.

use crate::{
    CycleScope, DeleteSelected, EditSelected, NewSnippet, OpenCommandPalette, OpenReaderView,
    OpenSettings, SelectRow, ToggleCompactMode, ToggleDetail, ToggleExpandPreview, TogglePin,
};
use gpui_kit::{Action, App, KeyBinding, KeyBindingContextPredicate, SharedString, Unbind};
use kopipe_core::{UiKeyAction, UiKeybindingsConfig};
use std::rc::Rc;

fn action_meta(action: UiKeyAction) -> (&'static str, &'static [&'static str]) {
    match action {
        UiKeyAction::ToggleDetail => (
            ToggleDetail.name(),
            &["KopipePopup", "KopipeSearchInput > Input"],
        ),
        UiKeyAction::SelectRow => (
            SelectRow.name(),
            &["KopipePopup", "KopipeSearchInput > Input"],
        ),
        UiKeyAction::TogglePin => (TogglePin.name(), &["KopipePopup"]),
        UiKeyAction::DeleteSelected => (
            DeleteSelected.name(),
            &["KopipePopup", "KopipeSearchInput > Input"],
        ),
        UiKeyAction::EditSelected => (
            EditSelected.name(),
            &["KopipePopup", "KopipeSearchInput > Input"],
        ),
        UiKeyAction::OpenReader => (
            OpenReaderView.name(),
            &["KopipePopup", "KopipeSearchInput > Input"],
        ),
        UiKeyAction::OpenSettings => (
            OpenSettings.name(),
            &["KopipePopup", "KopipeSettingsSearch > Input"],
        ),
        UiKeyAction::OpenCommandPalette => (
            OpenCommandPalette.name(),
            &[
                "KopipePopup",
                "KopipeSearchInput > Input",
                "KopipeReaderView",
                "KopipePaletteInput > Input",
            ],
        ),
        UiKeyAction::CycleScope => (
            CycleScope.name(),
            &["KopipePopup", "KopipeSearchInput > Input"],
        ),
        UiKeyAction::NewItem => (
            NewSnippet.name(),
            &["KopipePopup", "KopipeSearchInput > Input"],
        ),
        UiKeyAction::ToggleCompact => (ToggleCompactMode.name(), &["KopipePopup"]),
        UiKeyAction::ToggleExpandPreview => (ToggleExpandPreview.name(), &["KopipePopup"]),
    }
}

fn boxed_action(action: UiKeyAction) -> Box<dyn Action> {
    match action {
        UiKeyAction::ToggleDetail => Box::new(ToggleDetail),
        UiKeyAction::SelectRow => Box::new(SelectRow),
        UiKeyAction::TogglePin => Box::new(TogglePin),
        UiKeyAction::DeleteSelected => Box::new(DeleteSelected),
        UiKeyAction::EditSelected => Box::new(EditSelected),
        UiKeyAction::OpenReader => Box::new(OpenReaderView),
        UiKeyAction::OpenSettings => Box::new(OpenSettings),
        UiKeyAction::OpenCommandPalette => Box::new(OpenCommandPalette),
        UiKeyAction::CycleScope => Box::new(CycleScope),
        UiKeyAction::NewItem => Box::new(NewSnippet),
        UiKeyAction::ToggleCompact => Box::new(ToggleCompactMode),
        UiKeyAction::ToggleExpandPreview => Box::new(ToggleExpandPreview),
    }
}

fn load_binding(
    keystroke: &str,
    action: Box<dyn Action>,
    context: &'static str,
    cx: &App,
) -> Option<KeyBinding> {
    let predicate = KeyBindingContextPredicate::parse(context).ok().map(Rc::new);
    KeyBinding::load(keystroke, action, predicate, false, None, cx).ok()
}

/// Applies incremental keybinding overrides without clearing `gpui_kit` or static default bindings.
///
/// Unbinds changed chords first, then binds every changed action's new chord so swapping two
/// actions (e.g. `Ctrl+E` <-> `Ctrl+R`) resolves cleanly in one pass.
pub(crate) fn apply_ui_keybindings_diff(
    previous: &UiKeybindingsConfig,
    next: &UiKeybindingsConfig,
    cx: &mut App,
) {
    if previous == next {
        return;
    }
    let mut updates: Vec<KeyBinding> = Vec::new();
    for action in UiKeyAction::ALL {
        let old = previous.get(action);
        let new = next.get(action);
        if old == new {
            continue;
        }
        let (name, contexts) = action_meta(action);
        let old_key = old.to_gpui_keystroke();
        for &ctx in contexts {
            if let Some(binding) =
                load_binding(&old_key, Box::new(Unbind(SharedString::from(name))), ctx, cx)
            {
                updates.push(binding);
            }
        }
    }
    for action in UiKeyAction::ALL {
        let old = previous.get(action);
        let new = next.get(action);
        if old == new {
            continue;
        }
        let (_, contexts) = action_meta(action);
        let new_key = new.to_gpui_keystroke();
        for &ctx in contexts {
            if let Some(binding) = load_binding(&new_key, boxed_action(action), ctx, cx) {
                updates.push(binding);
            }
        }
        // Keep Ctrl+S saving Settings, inline editors, and forms even if TogglePin is rebound.
        if action == UiKeyAction::TogglePin {
            for ctx in [
                "KopipeSettings",
                "KopipeEditor",
                "KopipeFormInput",
                "KopipeSnippetForm",
                "KopipeImageEdit",
                "KopipeSettingsSearch > Input",
            ] {
                if let Some(binding) = load_binding("ctrl-s", Box::new(TogglePin), ctx, cx) {
                    updates.push(binding);
                }
            }
        }
    }
    if !updates.is_empty() {
        cx.bind_keys(updates);
    }
}
