use super::{
    CategoryTab, EMBEDDED_CJK_FONT_FAMILY, EMBEDDED_FONT_FAMILY, KopipeWindow, RightPaneMode,
    SecretApprovalPrompt, bind_kopipe_keys, configure_system_fonts,
    fit_popup_size_to_display, settings_view::SettingsSection,
};

use gpui_kit::base::Root;

use gpui_kit::test::TestWindowExt;

use gpui_kit::{App, AppContext, Context, Entity, TestAppContext, WindowHandle, px, size};

use kopipe_core::{
    ContentKind, HistoryItem, NewHistoryEntry, ThemePalette, WindowContext,
};

use kopipe_store::{Store, now_ms};

pub(crate) use kopipe_app::testing::{TempKopipeEnv, sample_history_item};

use std::path::PathBuf;

use ulid::Ulid;

#[test]
fn test_paths_never_resolve_to_user_data() {
    let env = TempKopipeEnv::new("paths");
    for path in [
        kopipe_core::default_config_path(),
        kopipe_core::default_data_dir(),
        kopipe_ipc::default_socket_path(),
        kopipe_ipc::default_ui_socket_path(),
        kopipe_core::user_home_dir().unwrap(),
    ] {
        assert!(path.starts_with(&env.root));
    }
    for name in ["APPDATA", "LOCALAPPDATA", "USERPROFILE", "HISTFILE", "ZDOTDIR", "XDG_STATE_HOME"] {
        if let Some(value) = std::env::var_os(name) {
            assert!(PathBuf::from(value).starts_with(&env.root));
        }
    }
}

fn open_test_kopipe_window(
    cx: &mut TestAppContext,
    initial_tab: CategoryTab,
) -> (WindowHandle<Root>, Entity<KopipeWindow>) {
    let opened = open_loading_window(cx, initial_tab);
    cx.run_until_parked();
    opened
}

fn open_loading_window(
    cx: &mut TestAppContext,
    initial_tab: CategoryTab,
) -> (WindowHandle<Root>, Entity<KopipeWindow>) {
    open_window_at_size(cx, initial_tab, 960., 620.)
}

/// Opens the detailed view. `simple_view` covers the window that people see first.
fn open_window_at_size(
    cx: &mut TestAppContext,
    initial_tab: CategoryTab,
    width: f32,
    height: f32,
) -> (WindowHandle<Root>, Entity<KopipeWindow>) {
    let (window, view) = open_first_view(cx, initial_tab, width, height);
    view.update(cx, |state, _| {
        state.simple = false;
        state.fitted_size = state.view_size();
    });
    (window, view)
}

fn open_first_view(
    cx: &mut TestAppContext,
    initial_tab: CategoryTab,
    width: f32,
    height: f32,
) -> (WindowHandle<Root>, Entity<KopipeWindow>) {
    cx.update(|cx: &mut App| {
        gpui_kit::init(cx);
        configure_system_fonts(cx);
        bind_kopipe_keys(cx);
    });

    let mut content = None;
    let window = cx.open_window(size(px(width), px(height)), |window, cx: &mut Context<Root>| {
        let view = cx.new(|cx| {
            KopipeWindow::new(
                ThemePalette::default_dark(),
                None,
                initial_tab,
                true,
                window,
                cx,
            )
        });
        content = Some(view.clone());
        Root::new(view, window, cx)
    });
    (window, content.expect("KopipeWindow created"))
}

fn record_test_clip(store: &Store, text: &str) -> HistoryItem {
    store
        .record_history(NewHistoryEntry {
            source: Some(WindowContext {
                app_class: "ghostty".into(),
                title: "Terminal".into(),
                address: None,
            }),
            kind: ContentKind::Text,
            mime_types: vec!["text/plain".into()],
            text_content: Some(text.into()),
            html_content: None,
            content_hash: format!("test-hash-{text}"),
            byte_size: text.len() as u64,
            image_width: None,
            image_height: None,
            blob_bytes: None,
        })
        .unwrap()
}

pub(crate) mod keybind_help;

/// The selected rows of the current tab, in the order of the selection.
fn picked_rows(state: &KopipeWindow) -> Vec<usize> {
    let rows = state.app.visible_rows();
    let mut picked: Vec<_> =
        (0..rows.len()).filter_map(|i| Some((state.selection_number(&rows, i)?, i))).collect();
    picked.sort();
    picked.into_iter().map(|(_, i)| i).collect()
}

fn interact(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    actions: impl FnOnce(&mut gpui_kit::Window, &mut App),
) {
    cx.update_window(window.into(), |_, w, cx| {
        w.render_frame(cx);
        // GPUI Kit already completes a frame after each press, input or click.
        actions(w, cx);
    })
    .unwrap();
    cx.run_until_parked();
}

mod saving;

mod simple_view;

mod composing;

mod drag_out;

mod folders;

mod clicks;

mod history_workflows;

mod drafts;

mod forms;

mod layout;

mod sync_and_remote;

mod trash;

mod ux_polish;

mod core_views;
mod welcome_and_first_run;
mod views_and_settings;
mod search_and_selection;
mod bundle_workflows;
mod bundle_picker;
mod onboarding_and_keybindings;
