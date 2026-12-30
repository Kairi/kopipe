//! Runtime synchronization of customizable popup-internal keybindings via GPUI `Unbind` + `KeyBinding::load`.

use crate::{
    CycleScope, DeleteSelected, EditSelected, NewSnippet, OpenCommandPalette, OpenReaderView,
    OpenSettings, SaveForm, SelectRow, ToggleCompactMode, ToggleDetail, ToggleExpandPreview,
    TogglePin,
};
use gpui_kit::{Action, App, Global, KeyBinding, KeyBindingContextPredicate, SharedString, Unbind};
use kopipe_core::{UiKeyAction, UiKeybindingsConfig};
use std::rc::Rc;

/// Process-wide record of the UI keybindings currently installed in GPUI's global keymap.
///
/// Resident popups open and close windows inside one long-lived GPUI `App`, while
/// `bind_kopipe_keys` runs only once at startup. Storing the installed map on the `App`
/// ensures that CLI edits (`kopipe config set keybindings.*`) and resets while the window
/// is closed always diff cleanly without leaving stale chords or appending duplicates.
#[derive(Clone)]
struct AppliedUiKeybindings(UiKeybindingsConfig);

impl Global for AppliedUiKeybindings {}

const SAVE_FORM_CONTEXTS: [&str; 6] = [
    "KopipeSettings",
    "KopipeEditor",
    "KopipeFormInput",
    "KopipeSnippetForm",
    "KopipeImageEdit",
    "KopipeSettingsSearch > Input",
];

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

/// Records that the static default keybindings were just installed on `cx`.
pub(crate) fn init_applied_keybindings(cx: &mut App) {
    cx.set_global(AppliedUiKeybindings(UiKeybindingsConfig::default()));
}

/// Synchronizes GPUI's process-wide keymap to `next` without clearing `gpui_kit` defaults.
///
/// Unbinds changed chords first, then binds new chords so swaps (e.g. `Ctrl+E <-> Ctrl+R`)
/// resolve cleanly in one pass, and always keeps `Ctrl+S` bound to `SaveForm` at highest
/// precedence in Settings, editors, and forms so even assigning `Ctrl+S` to another popup
/// action cannot make `Ctrl+S` discard a draft.
pub(crate) fn sync_ui_keybindings(next: &UiKeybindingsConfig, cx: &mut App) {
    let previous = cx
        .try_global::<AppliedUiKeybindings>()
        .map(|g| g.0.clone())
        .unwrap_or_default();
    if previous == *next {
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
    }
    // Always re-assert Ctrl+S -> SaveForm last in every save context so custom bindings
    // (for example, moving TogglePin to F9 and assigning Ctrl+S to OpenSettings) never shadow saving.
    for ctx in SAVE_FORM_CONTEXTS {
        if let Some(binding) = load_binding("ctrl-s", Box::new(SaveForm), ctx, cx) {
            updates.push(binding);
        }
    }
    if !updates.is_empty() {
        cx.bind_keys(updates);
    }
    cx.set_global(AppliedUiKeybindings(next.clone()));
}
