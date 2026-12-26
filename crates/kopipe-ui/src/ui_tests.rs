use super::{
    CategoryTab, EMBEDDED_CJK_FONT_FAMILY, EMBEDDED_FONT_FAMILY, KopipeWindow, RightPaneMode,
    SecretApprovalPrompt, bind_kopipe_keys, configure_system_fonts, filter_history_indices,
    fit_popup_size_to_display, settings_view::SettingsSection,
};
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{App, AppContext, Context, Entity, TestAppContext, WindowHandle, px, size};
use kopipe_core::{
    ContentKind, HistoryItem, NewHistoryEntry, PopupLayoutDirection, ThemePalette, WindowContext,
    classify_text,
};
use kopipe_store::{Store, now_ms};
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};
use ulid::Ulid;

static ENV_LOCK: Mutex<()> = Mutex::new(());

pub(crate) struct TempKopipeEnv {
    _guard: MutexGuard<'static, ()>,
    root: PathBuf,
    previous: Vec<(&'static str, Option<std::ffi::OsString>)>,
}

impl TempKopipeEnv {
    pub(crate) fn new(name: &str) -> Self {
        let guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // macOS temp paths leave little space for a Unix socket. A descriptive
        // test name can make connect() fail before the local clipboard is tried.
        let root = std::env::temp_dir().join(format!("k-{}", Ulid::new()));
        std::fs::create_dir(&root).unwrap_or_else(|err| panic!("create test directory for {name}: {err}"));
        let data_home = root.join("data");
        let config_home = root.join("config");
        let runtime_dir = root.join("r");
        std::fs::create_dir_all(&data_home).expect("create temp data dir");
        std::fs::create_dir_all(&config_home).expect("create temp config dir");
        std::fs::create_dir_all(&runtime_dir).expect("create temp runtime dir");

        let paths = [
            ("XDG_DATA_HOME", &data_home),
            ("XDG_CONFIG_HOME", &config_home),
            ("XDG_RUNTIME_DIR", &runtime_dir),
            ("HOME", &root),
            ("USERPROFILE", &root),
            ("APPDATA", &data_home),
            ("LOCALAPPDATA", &data_home),
            ("XDG_STATE_HOME", &data_home),
            ("ZDOTDIR", &root),
            ("HISTFILE", &root.join(".bash_history")),
            ("VISUAL", &root.join("no-editor")),
        ];
        let previous = paths
            .into_iter()
            .map(|(key, path)| {
                let old = std::env::var_os(key);
                // SAFETY: Serialized by ENV_LOCK across UI tests in this binary.
                unsafe { std::env::set_var(key, path) };
                (key, old)
            })
            .collect();
        Self { _guard: guard, root, previous }
    }

    fn seed_sample_store(&self) {
        let store = Store::open_default().expect("open temp store");
        let samples = [
            (
                "日本語のクリップボード検索テスト",
                "ghostty",
                "terminal",
            ),
            (
                "https://github.com/Kairi/kopipe",
                "firefox",
                "GitHub",
            ),
            ("#89B4FA", "hyprpicker", "Color Picker"),
            (
                "fn main() {\n    println!(\"hello kopipe\");\n}",
                "zed",
                "main.rs",
            ),
            (
                "Review the Windows CI workflow and verify UI rendering",
                "claude-code",
                "Prompt",
            ),
        ];

        for (text, app, title) in samples {
            let kind = classify_text(text);
            let content_hash = format!("test-hash-{text}");
            store
                .record_history(NewHistoryEntry {
                    source: Some(WindowContext {
                        address: None,
                        app_class: app.to_string(),
                        title: title.to_string(),
                    }),
                    kind,
                    mime_types: vec!["text/plain;charset=utf-8".to_string()],
                    text_content: Some(text.to_string()),
                    blob_bytes: None,
                    image_width: None,
                    image_height: None,
                    content_hash,
                    byte_size: text.len() as u64,
                })
                .expect("record sample item");
        }

        store
            .upsert_snippet(
                None,
                Some("Work"),
                "Greeting".to_string(),
                "Hello {{name}}, welcome to Kopipe!".to_string(),
                Some("greet".to_string()),
            )
            .expect("insert sample snippet");

        store
            .record_secret(
                "OpenAI Test Key".to_string(),
                "openai".to_string(),
                "sk-test-1234567890abcdef1234567890".to_string(),
                Some("ghostty".to_string()),
                24,
            )
            .expect("insert sample secret");
    }
}

impl Drop for TempKopipeEnv {
    fn drop(&mut self) {
        // SAFETY: Serialized by ENV_LOCK across all UI tests in this binary.
        unsafe {
            for (key, old) in &self.previous {
                match old {
                    Some(value) => std::env::set_var(key, value),
                    None => std::env::remove_var(key),
                }
            }
        }
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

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
    open_test_kopipe_window_with_layout(cx, initial_tab, PopupLayoutDirection::TopToBottom)
}

fn open_test_kopipe_window_with_layout(
    cx: &mut TestAppContext,
    initial_tab: CategoryTab,
    layout_direction: PopupLayoutDirection,
) -> (WindowHandle<Root>, Entity<KopipeWindow>) {
    let opened = open_loading_window(cx, initial_tab, layout_direction);
    cx.run_until_parked();
    opened
}

fn open_loading_window(
    cx: &mut TestAppContext,
    initial_tab: CategoryTab,
    layout_direction: PopupLayoutDirection,
) -> (WindowHandle<Root>, Entity<KopipeWindow>) {
    open_window_at_size(cx, initial_tab, layout_direction, 960., 620.)
}

/// Opens the detailed view. `simple_view` covers the window that people see first.
fn open_window_at_size(
    cx: &mut TestAppContext,
    initial_tab: CategoryTab,
    layout_direction: PopupLayoutDirection,
    width: f32,
    height: f32,
) -> (WindowHandle<Root>, Entity<KopipeWindow>) {
    let (window, view) = open_first_view(cx, initial_tab, layout_direction, width, height);
    view.update(cx, |state, _| {
        state.simple = false;
        state.fitted_size = state.view_size();
    });
    (window, view)
}

fn open_first_view(
    cx: &mut TestAppContext,
    initial_tab: CategoryTab,
    layout_direction: PopupLayoutDirection,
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
                layout_direction,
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

fn sample_history_item(text: &str, kind: ContentKind) -> HistoryItem {
    let now = now_ms();
    HistoryItem {
        id: Ulid::new(),
        paste_later: false,
        host_id: "test-host".to_string(),
        hostname: "test-machine".to_string(),
        source_app: Some("ghostty".to_string()),
        source_title: Some("shell".to_string()),
        kind,
        mime_types: vec!["text/plain;charset=utf-8".to_string()],
        text_content: Some(text.to_string()),
        blob_hash: None,
        byte_size: text.len() as u64,
        image_width: None,
        image_height: None,
        content_hash: format!("hash-{text}"),
        pinned: false,
        use_count: 0,
        created_at_ms: now,
        last_used_at_ms: now,
        updated_at_ms: now,
        deleted_at_ms: None,
        link: None,
    }
}

#[gpui_kit::test]
fn renders_main_window_and_cycles_all_tabs(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("tabs");
    env.seed_sample_store();

    let (handle, view) = open_test_kopipe_window(cx, CategoryTab::All);

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);

        assert_eq!(
            gpui_kit::component::Theme::global(cx).font_family.as_ref(),
            EMBEDDED_FONT_FAMILY
        );
        assert_eq!(
            gpui_kit::component::Theme::global(cx)
                .mono_font_family
                .as_ref(),
            EMBEDDED_FONT_FAMILY
        );
        assert_eq!(view.read(cx).ui_font.as_ref(), EMBEDDED_FONT_FAMILY);
        for (language, first) in [("zh", "PingFang SC"), ("en", EMBEDDED_CJK_FONT_FAMILY)] {
            view.update(cx, |state, _| state.config.ui.language = language.into());
            let fonts = view.read(cx).ui_font_fallbacks();
            let fonts = fonts.fallback_list();
            assert_eq!((fonts[0].as_str(), fonts.last().unwrap().as_str()), (first, EMBEDDED_CJK_FONT_FAMILY));
        }

        let visible_tabs = CategoryTab::visible_tabs_from_config(&view.read(cx).config);
        assert!(visible_tabs.len() >= 3);
        assert_eq!(view.read(cx).category, CategoryTab::All);
        assert!(view.read(cx).items.len() >= 5);

        // Cycle forward through every visible tab and render each one.
        for expected in visible_tabs.iter().skip(1) {
            window.press("tab", cx);
            assert_eq!(view.read(cx).category, *expected);
        }

        // Cycle back to the first tab.
        window.press("tab", cx);
        assert_eq!(view.read(cx).category, visible_tabs[0]);

        // Direct Ctrl+2 / Ctrl+1 tab shortcuts.
        window.press("ctrl-2", cx);
        assert_eq!(view.read(cx).category, visible_tabs[1]);
        window.press("ctrl-1", cx);
        assert_eq!(view.read(cx).category, visible_tabs[0]);
    })
    .expect("window update succeeded");
    cx.run_until_parked();
}

#[gpui_kit::test]
fn searches_with_romaji_navigates_and_renders_settings(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("search-settings");
    env.seed_sample_store();

    let (handle, view) = open_test_kopipe_window(cx, CategoryTab::All);

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);

        // Selection navigation.
        assert_eq!(view.read(cx).selected_idx, 0);
        window.press("down", cx);
        assert_eq!(view.read(cx).selected_idx, 1);
        window.press("up", cx);
        assert_eq!(view.read(cx).selected_idx, 0);

        // Romaji search narrows results to the Japanese entry.
        window.click("kopipe-search-input", cx);
        window.input("kurippu", cx);
    })
    .expect("search input update succeeded");

    cx.run_until_parked();

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        {
            let state = view.read(cx);
            assert_eq!(state.query, "kurippu");
            assert_eq!(
                filter_history_indices(&state.items, state.category, &state.query, None, true).len(),
                1
            );
        }

        // Toggle compact mode and expanded preview.
        let initial_compact = view.read(cx).compact_mode;
        window.press("ctrl-/", cx);
        assert_ne!(view.read(cx).compact_mode, initial_compact);

        let initial_expanded = view.read(cx).expanded_preview;
        window.press("ctrl-l", cx);
        assert_ne!(view.read(cx).expanded_preview, initial_expanded);

        // Open settings and render every settings section.
        window.press("ctrl-,", cx);
        assert!(view.read(cx).settings_open);
        for section in SettingsSection::ALL {
            view.update(cx, |this, cx| {
                this.settings_section = section;
                cx.notify();
            });
            window.render_frame(cx);
        }

        // Close settings via Ctrl+, shortcut.
        window.press("ctrl-,", cx);
        assert!(!view.read(cx).settings_open);
    })
    .expect("window update succeeded");
    cx.run_until_parked();
}

#[gpui_kit::test]
fn manual_history_save_keeps_private_text_in_the_form(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("manual-private");
    let store = Store::open_default().unwrap();
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    let mut config = kopipe_core::KopipeConfig::default();
    config.privacy.secret_patterns.push("internal-only".into());
    config.save().unwrap();
    cx.update_window(win.into(), |_, w, cx| {
        view.update(cx, |state, _| state.config.ui.language = "ja".into());
        w.render_frame(cx);
        w.press("ctrl-shift-a", cx);
        let RightPaneMode::NewHistoryForm { body_input, .. } = &view.read(cx).right_mode else {
            panic!("missing new history form")
        };
        let input = body_input.clone();
        for text in [
            "internal-only",
            "notes\nexport BUILD_TOKEN=abcdef123456789",
            "deploy --key sk-demo-1234567890abcdef1234567890",
        ] {
            input.update(cx, |state, cx| state.set_value(text, w, cx));
            w.press("ctrl-s", cx);
            assert_eq!(store.history_count().unwrap(), 0);
            assert!(matches!(view.read(cx).right_mode, RightPaneMode::NewHistoryForm { .. }));
            assert_eq!(input.read(cx).value().to_string(), text);
            let msg = view.read(cx).toast.as_deref().unwrap();
            assert!(msg.contains("シークレット"));
            assert!(!msg.contains(text));
        }
        assert!(store.list_secrets("").unwrap().is_empty());
        config.privacy.secret_detection = false;
        config.save().unwrap();
        let id = Ulid::new();
        for text in [kopipe_core::bundle_get_command(id), kopipe_core::bundle_mcp_call(id)] {
            input.update(cx, |state, cx| state.set_value(text.clone(), w, cx));
            w.press("ctrl-enter", cx);
            assert_eq!(store.history_count().unwrap(), 0);
            assert_eq!(input.read(cx).value().to_string(), text);
            assert!(view.read(cx).toast.as_deref().unwrap().contains("バンドル"));
        }
        input.update(cx, |state, cx| state.set_value("internal-only", w, cx));
        std::fs::write(kopipe_core::default_config_path(), "[invalid").unwrap();
        w.click("new-hist-save", cx);
        assert_eq!(store.history_count().unwrap(), 0);
        assert_eq!(input.read(cx).value().to_string(), "internal-only");
        assert!(view.read(cx).toast.as_deref().unwrap().contains("もう一度"));
        config.save().unwrap();
        w.click("new-hist-save", cx);
        assert_eq!(store.history_count().unwrap(), 1);
        assert!(matches!(view.read(cx).right_mode, RightPaneMode::Preview));
        assert_eq!(view.read(cx).items[0].text_content.as_deref(), Some("internal-only"));
    })
    .unwrap();
}

#[test]
fn manual_history_edits_recheck_the_current_privacy_policy() {
    use super::backend::{HistorySaveError, add_history_text};
    let _env = TempKopipeEnv::new("manual-edit");
    let store = Store::open_default().unwrap();
    let original = record_test_clip(&store, "original");
    let id = original.id;
    let update_history_text = |id, text| super::backend::update_history_text(id, text, &original.content_hash);
    let mut config = kopipe_core::KopipeConfig::default();
    config.privacy.excluded_apps.push("ghostty".into());
    config.save().unwrap();
    assert_eq!(update_history_text(id, "excluded".into()).unwrap_err(), HistorySaveError::Excluded);
    assert_eq!(add_history_text("excluded".into(), "ghostty").unwrap_err(), HistorySaveError::Excluded);
    config.privacy.excluded_apps.pop();
    config.save().unwrap();
    assert_eq!(
        update_history_text(id, kopipe_core::bundle_get_command(Ulid::new())).unwrap_err(),
        HistorySaveError::BundleReference
    );
    assert_eq!(
        update_history_text(id, "sk-demo-1234567890abcdef1234567890".into()).unwrap_err(),
        HistorySaveError::Sensitive
    );
    assert_eq!(store.get_history_item(id).unwrap().unwrap().text_content.as_deref(), Some("original"));
    let private = "winter orchard";
    store.record_secret("trip".into(), "manual".into(), private.into(), None, 0).unwrap();
    for input in [private, "kopipe secret add --label trip --value 'winter orchard'"] {
        assert_eq!(add_history_text(input.into(), "editor").unwrap_err(), HistorySaveError::Sensitive);
        assert_eq!(update_history_text(id, input.into()).unwrap_err(), HistorySaveError::Sensitive);
    }
    assert_eq!(store.history_count().unwrap(), 1);
    let updated = update_history_text(id, "ordinary edit".into()).unwrap();
    assert_eq!(updated.id, id);
    assert_eq!(store.get_history_item(id).unwrap().unwrap().text_content.as_deref(), Some("ordinary edit"));
}

#[gpui_kit::test]
fn manual_history_edit_failure_keeps_the_editor_open(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("edit-failed");
    let store = Store::open_default().unwrap();
    let id = record_test_clip(&store, "original").id;
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    cx.update_window(win.into(), |_, w, cx| {
        view.update(cx, |state, _| state.config.ui.language = "en".into());
        w.render_frame(cx);
        w.press("ctrl-e", cx);
        let RightPaneMode::InlineTextEdit { editor, .. } = &view.read(cx).right_mode else {
            panic!("missing inline editor")
        };
        let editor = editor.clone();
        let command = kopipe_core::bundle_mcp_call(Ulid::new());
        editor.update(cx, |state, cx| state.set_value(command.clone(), w, cx));
        w.press("ctrl-s", cx);
        assert_eq!(editor.read(cx).value().to_string(), command);
        assert!(view.read(cx).toast.as_deref().unwrap().contains("bundle"));
        assert_eq!(store.get_history_item(id).unwrap().unwrap().text_content.as_deref(), Some("original"));
        assert!(store.soft_delete(id).unwrap());
        editor.update(cx, |state, cx| state.set_value("unsaved edit", w, cx));
        w.click("edit-save-paste", cx);
        assert!(matches!(view.read(cx).right_mode, RightPaneMode::InlineTextEdit { .. }));
        assert!(view.read(cx).toast.as_deref().unwrap().contains("try again"));
        assert_eq!(editor.read(cx).value().to_string(), "unsaved edit");
        assert_eq!(store.list_trashed_history(1).unwrap()[0].text_content.as_deref(), Some("original"));
    })
    .unwrap();
}

#[gpui_kit::test]
fn renders_inline_editor_new_snippet_and_secret_approval_modal(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("modals");
    env.seed_sample_store();

    let (handle, view) = open_test_kopipe_window(cx, CategoryTab::All);

    cx.update_window(handle.into(), |_, window, cx| {
        // Ensure a text item is first so Ctrl+E opens InlineTextEdit deterministically.
        view.update(cx, |this, cx| {
            this.items.insert(0, sample_history_item("editable text", ContentKind::Text));
            this.selected_idx = 0;
            cx.notify();
        });
        window.render_frame(cx);

        // Inline text editor via real Ctrl+E keystroke while search input is focused
        // (verifies KopipeSearchInput > Input overrides macOS Emacs ctrl-e MoveEnd).
        window.click("kopipe-search-input", cx);
        window.press("ctrl-e", cx);
        assert!(matches!(
            view.read(cx).right_mode,
            RightPaneMode::InlineTextEdit { .. }
        ));
        window.press("escape", cx);
        assert!(matches!(view.read(cx).right_mode, RightPaneMode::Preview));

        // Ctrl+A on All opens NewHistoryForm; on Snippets opens NewSnippetForm; on Secrets opens NewSecretForm.
        window.click("kopipe-search-input", cx);
        window.press("ctrl-a", cx);
        assert!(matches!(
            view.read(cx).right_mode,
            RightPaneMode::NewHistoryForm { .. }
        ));
        window.press("escape", cx);
        assert!(matches!(view.read(cx).right_mode, RightPaneMode::Preview));

        window.press("ctrl-3", cx); // Snippets
        assert_eq!(view.read(cx).category, CategoryTab::Snippets);
        window.click("kopipe-search-input", cx);
        window.press("ctrl-a", cx);
        assert!(matches!(
            view.read(cx).right_mode,
            RightPaneMode::NewSnippetForm { .. }
        ));
        window.press("escape", cx);
        assert!(matches!(view.read(cx).right_mode, RightPaneMode::Preview));

        window.press("ctrl-shift-7", cx); // Secrets
        assert_eq!(view.read(cx).category, CategoryTab::Secrets);
        window.click("kopipe-search-input", cx);
        window.press("ctrl-a", cx);
        assert!(matches!(
            view.read(cx).right_mode,
            RightPaneMode::NewSecretForm { .. }
        ));
        window.press("escape", cx);
        assert!(matches!(view.read(cx).right_mode, RightPaneMode::Preview));

        // Secret approval prompt overlay.
        view.update(cx, |this, cx| {
            this.pending_approval = Some(SecretApprovalPrompt {
                request_id: "req-test-1".to_string(),
                secret_id: Ulid::new(),
                secret_label: "OpenAI Test Key".to_string(),
                masked_preview: "sk-****7890".to_string(),
                requester: "mcp-client".to_string(),
                reason: Some("CI UI render verification".to_string()),
                close_after: false,
            });
            cx.notify();
        });
        window.render_frame(cx);
        assert!(view.read(cx).pending_approval.is_some());
    })
    .expect("window update succeeded");
    cx.run_until_parked();
}

#[cfg(target_os = "linux")]
#[test]
fn dictation_can_target_the_hyprland_popup_without_an_exclusive_layer() {
    use super::linux_popup_kind;
    use gpui_kit::WindowKind;
    use kopipe_core::WorkAreaRect;

    let area = WorkAreaRect { left: 0., top: 40., right: 1440., bottom: 920. };
    let pos = area.centered_popup(840., 496.);
    assert!(matches!(linux_popup_kind(Some(pos), true), WindowKind::PopUp));

    // Keep the anchored overlay if the compositor can't float a top-level window.
    let WindowKind::LayerShell(layer) = linux_popup_kind(Some(pos), false) else {
        panic!("expected the Wayland overlay");
    };
    assert_eq!(layer.margin, Some((px(212.), px(0.), px(0.), px(280.))));
    let fallback = linux_popup_kind(None, false);
    assert!(matches!(fallback, WindowKind::LayerShell(layer) if layer.margin.is_none()));
}

#[test]
fn clamps_popup_size_to_narrow_display() {
    // On a 1024x768 display (e.g. Windows CI / small laptop), a 1040x680 popup clamps within margins.
    let (w, h) = fit_popup_size_to_display(1040.0, 720.0, Some(size(px(1024.0), px(768.0))));
    assert_eq!(w, 960.0);
    assert_eq!(h, 688.0);

    // On a 1920x1080 display, requested dimensions within bounds are preserved.
    let (w, h) = fit_popup_size_to_display(1040.0, 680.0, Some(size(px(1920.0), px(1080.0))));
    assert_eq!(w, 1040.0);
    assert_eq!(h, 680.0);

    let (w, h) = fit_popup_size_to_display(1060., 680., Some(size(px(396.), px(318.))));
    assert!(w < 396. && h < 318.);

    // Without display info, standard config clamps apply.
    let (w, h) = fit_popup_size_to_display(1040.0, 680.0, None);
    assert_eq!(w, 1040.0);
    assert_eq!(h, 680.0);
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
            content_hash: format!("test-hash-{text}"),
            byte_size: text.len() as u64,
            image_width: None,
            image_height: None,
            blob_bytes: None,
        })
        .unwrap()
}

#[gpui_kit::test]
fn trash_requires_explicit_confirmation_for_the_original_clip(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("trash-confirm");
    let store = Store::open_default().unwrap();
    for text in ["first", "second"] {
        assert!(store.soft_delete(record_test_clip(&store, text).id).unwrap());
    }
    let (handle, view) = open_test_kopipe_window(cx, CategoryTab::Trash);
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        let target = view.read(cx).visible_history()[0].id;
        let other = view.read(cx).visible_history()[1].id;
        for key in ["ctrl-d", "ctrl-d", "down", "enter", "escape"] {
            window.press(key, cx);
        }
        assert!(view.read(cx).pending_purge.is_none());
        assert_eq!(view.read(cx).selected_idx, 0);
        assert_eq!(store.list_trashed_history(10).unwrap().len(), 2);
        assert_eq!(view.read(cx).visible_history().len(), 2);
        window.press("ctrl-d", cx);
        assert!(view.read(cx).pending_purge.is_some());
        view.update(cx, |this, cx| {
            let prompt = SecretApprovalPrompt {
                request_id: "req-purge".into(),
                secret_id: Ulid::new(),
                secret_label: "Test key".into(),
                masked_preview: "masked".into(),
                requester: "test".into(),
                reason: None,
                close_after: false,
            };
            this.request_secret_approval(prompt, std::time::Instant::now(), window, cx);
            assert!(this.pending_approval.is_none());
        });
        view.update(cx, |this, _| this.trashed_items.reverse());
        window.press("ctrl-shift-d", cx);
        assert!(view.read(cx).pending_purge.is_none());
        assert_eq!(view.read(cx).visible_history().len(), 1);
        assert_eq!(view.read(cx).visible_history()[0].id, other);
        let trash = store.list_trashed_history(10).unwrap();
        assert_eq!(trash.len(), 1);
        assert_eq!(trash[0].id, other);
        assert!(store.get_history_item(target).unwrap().is_none());

        window.click("trash-purge-btn", cx);
        window.click("trash-cancel-btn", cx);
        assert_eq!(store.list_trashed_history(10).unwrap().len(), 1);
        window.double_click("trash-purge-btn", cx);
        assert_eq!(store.list_trashed_history(10).unwrap().len(), 1);
        window.click("trash-confirm-btn", cx);
        assert!(store.list_trashed_history(10).unwrap().is_empty());
        assert!(view.read(cx).visible_history().is_empty());
    })
    .unwrap();
}

#[gpui_kit::test]
fn failed_trash_operations_leave_rows_in_place(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("trash-conflict");
    let store = Store::open_default().unwrap();
    let active = record_test_clip(&store, "active").id;
    let trashed = record_test_clip(&store, "trashed").id;
    assert!(store.soft_delete(trashed).unwrap());
    let (handle, view) = open_test_kopipe_window(cx, CategoryTab::Trash);
    cx.update_window(handle.into(), |_, window, cx| {
        view.update(cx, |this, _| this.config.ui.language = "ja".into());
        window.render_frame(cx);
        window.press("ctrl-d", cx);
        assert!(store.restore_history_item(trashed).unwrap());
        window.press("ctrl-shift-d", cx);
        assert_eq!(view.read(cx).visible_history()[0].id, trashed);
        assert_eq!(view.read(cx).toast.as_deref(), Some("完全削除できませんでした"));
        window.click("trash-restore-btn", cx);
        assert_eq!(view.read(cx).visible_history()[0].id, trashed);
        assert_eq!(view.read(cx).toast.as_deref(), Some("復元できませんでした"));
        assert!(store.get_history_item(trashed).unwrap().is_some());

        window.press("ctrl-1", cx);
        assert!(store.soft_delete(active).unwrap());
        window.press("ctrl-d", cx);
        assert_eq!(view.read(cx).visible_history()[0].id, active);
        assert!(view.read(cx).undo.is_none());
        assert_eq!(view.read(cx).toast.as_deref(), Some("ゴミ箱に移動できませんでした"));
    })
    .unwrap();
}

#[gpui_kit::test]
fn ctrl_d_moves_item_to_trash_and_shortcuts_reach_both_tab_rows(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("trash-and-tabs");
    env.seed_sample_store();
    let store = Store::open_default().unwrap();
    let target = record_test_clip(&store, "unique-trash-target").id;
    let (handle, view) = open_test_kopipe_window(cx, CategoryTab::All);

    cx.update_window(handle.into(), |_, window, cx| {
        view.update(cx, |this, cx| {
            this.selected_idx = this.visible_history().iter().position(|row| row.id == target).unwrap();
            cx.notify();
        });
        window.render_frame(cx);

        // Press Ctrl+D while search input is focused -> moves selected item to Trash.
        window.click("kopipe-search-input", cx);
        assert_eq!(view.read(cx).visible_history()[view.read(cx).selected_idx].id, target);
        window.press("ctrl-d", cx);

        assert!(!view.read(cx).items.iter().any(|item| item.id == target));
        assert_eq!(view.read(cx).trashed_items.len(), 1);

        assert_eq!(store.list_trashed_history(1).unwrap()[0].id, target);
        window.press("ctrl-z", cx);
        assert!(store.get_history_item(target).unwrap().is_some());
        assert!(view.read(cx).trashed_items.is_empty());
        view.update(cx, |this, cx| {
            this.selected_idx = 0;
            cx.notify();
        });
        window.click("history-trash-btn", cx);
        assert_eq!(store.list_trashed_history(1).unwrap()[0].id, target);

        // Jump between the two rows and wrap around from Keyring to History.
        window.press("ctrl-6", cx);
        assert_eq!(view.read(cx).category, CategoryTab::Timeline);
        window.press("ctrl-shift-5", cx);
        assert_eq!(view.read(cx).category, CategoryTab::Shell);
        window.press("ctrl-shift-6", cx);
        assert_eq!(view.read(cx).category, CategoryTab::Colors);
        window.press("ctrl-shift-7", cx);
        assert_eq!(view.read(cx).category, CategoryTab::Secrets);
        window.press("tab", cx);
        assert_eq!(view.read(cx).category, CategoryTab::All);
        window.press("ctrl-7", cx);
        assert_eq!(view.read(cx).category, CategoryTab::Trash);

        // Search inside Trash finds the deleted item.
        window.click("kopipe-search-input", cx);
        window.input("unique-trash", cx);
    })
    .expect("trash & tab switching succeeded");

    cx.run_until_parked();

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(view.read(cx).visible_history().len(), 1);
        // Switching back to All does NOT show the trashed item in search.
        window.press("ctrl-1", cx);
        assert_eq!(view.read(cx).category, CategoryTab::All);
        assert_eq!(view.read(cx).visible_history().len(), 0);
    })
    .expect("trash search isolation verified");
    cx.run_until_parked();
}

#[gpui_kit::test]
fn toggles_and_renders_keybind_help_overlay(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("keybind-overlay");
    env.seed_sample_store();

    let (handle, view) = open_test_kopipe_window(cx, CategoryTab::All);

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(!view.read(cx).keybind_overlay_open);

        // Open pinned keybind overlay via toggle and render without panic.
        view.update(cx, |this, cx| this.toggle_keybind_overlay(cx));
        window.render_frame(cx);
        assert!(view.read(cx).keybind_overlay_open);

        // Escape closes the overlay.
        window.click("kopipe-search-input", cx);
        window.press("escape", cx);
        assert!(!view.read(cx).keybind_overlay_open);

        // Pressing Ctrl+N while Ctrl is held marks ctrl_used_combo and suppresses the hold overlay.
        view.update(cx, |this, cx| {
            this.ctrl_pressed = true;
            this.ctrl_used_combo = false;
            cx.notify();
        });
        window.press("ctrl-n", cx);
        assert!(view.read(cx).ctrl_used_combo);
        assert!(!view.read(cx).keybind_overlay_open);
    })
    .expect("keybind overlay test succeeded");
    cx.run_until_parked();
}

mod keybind_help;

#[gpui_kit::test]
fn opening_or_canceling_a_bundle_never_shares_the_selection(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("cancel-bundle");
    env.seed_sample_store();
    let (handle, view) = open_test_kopipe_window(cx, CategoryTab::All);
    cx.run_until_parked();
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("kopipe-search-input", cx);
        window.press("shift-down", cx);
        window.press("ctrl-b", cx);
        window.press("escape", cx);
        assert!(view.read(cx).bundle_view.is_none());
        assert_eq!(view.read(cx).visible_len(), 5);
        assert_eq!(picked_rows(view.read(cx)), [0, 1]);
    })
    .expect("cancel bundle");
    cx.run_until_parked();
    let store = Store::open_default().unwrap();
    assert!(store.find_bundles("", true).unwrap().is_empty());
}

/// The selected rows of the current tab, in the order of the selection.
fn picked_rows(state: &KopipeWindow) -> Vec<usize> {
    let rows = state.visible_rows();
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

#[gpui_kit::test]
fn first_paste_guide_follows_recording_state_and_manual_entry(cx: &mut TestAppContext) {
    use super::DaemonStatus;
    let _env = TempKopipeEnv::new("welcome");
    let (window, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, window, |w, cx| {
        assert!(w.try_find("first-paste-guide").is_some());
        assert!(w.try_find("recording-offline").is_some());
        assert!(w.try_find("resume-recording").is_none());
        w.click("first-add", cx);
        assert!(matches!(view.read(cx).right_mode, RightPaneMode::NewHistoryForm { .. }));
        w.press("escape", cx);
        view.update(cx, |v, cx| {
            v.daemon_status = DaemonStatus::Paused;
            v.compact_mode = true;
            cx.notify();
        });
        w.render_frame(cx);
        assert!(w.try_find("recording-offline").is_none());
        assert!(w.try_find("resume-recording").is_some());
        view.update(cx, |v, cx| {
            v.daemon_status = DaemonStatus::Live;
            cx.notify();
        });
        w.render_frame(cx);
        assert!(w.try_find("first-paste-guide").is_some());
        assert!(w.try_find("resume-recording").is_none());
        w.click("kopipe-search-input", cx);
        w.press("ctrl-shift-a", cx);
        w.input("My first note", cx);
        w.press("ctrl-s", cx);
    });
    interact(cx, window, |w, cx| {
        assert!(w.try_find("first-paste-guide").is_none());
        assert_eq!(view.read(cx).items.len(), 1);
        assert_eq!(view.read(cx).items[0].text_content.as_deref(), Some("My first note"));
    });
}

#[gpui_kit::test]
fn first_paste_failed_recorder_offers_refresh_and_manual_entry(cx: &mut TestAppContext) {
    use super::DaemonStatus;
    use kopipe_ipc::RecorderError;

    let _env = TempKopipeEnv::new("failed-recorder");
    let (window, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, window, |w, cx| {
        for (paused, error) in [
            (false, RecorderError::MissingDataControl),
            (true, RecorderError::Stopped),
        ] {
            view.update(cx, |v, cx| {
                v.daemon_status = DaemonStatus::from_daemon(paused, Some(error));
                cx.notify();
            });
            w.render_frame(cx);
            assert!(w.try_find("recording-failed").is_some());
            assert!(w.try_find("recording-offline").is_none());
            assert!(w.try_find("resume-recording").is_none());
            assert!(w.try_find("refresh-recording").is_some());
            let v = view.read(cx);
            assert!(v.build_palette_commands().iter().any(|command| {
                command.title == v.l10n().refresh_recording()
            }));
        }
        w.click("first-add", cx);
        assert!(matches!(view.read(cx).right_mode, RightPaneMode::NewHistoryForm { .. }));
        w.press("escape", cx);
        w.click("daemon-status-pill", cx);
        assert!(!view.read(cx).changing_recording);
    });
    interact(cx, window, |w, _| {
        assert!(w.try_find("recording-failed").is_none());
        assert!(w.try_find("recording-offline").is_some());
    });
}

#[gpui_kit::test]
fn first_paste_refresh_finds_first_copies_and_daemon_stop(cx: &mut TestAppContext) {
    use super::DaemonStatus;

    let env = TempKopipeEnv::new("refresh");
    let (window, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, window, |w, cx| {
        assert_eq!(view.read(cx).daemon_status, DaemonStatus::Offline);
        assert!(w.try_find("refresh-recording").is_some(), "no way to refresh recording");
        view.update(cx, |v, cx| {
            v.daemon_status = DaemonStatus::Live;
            cx.notify();
        });
    });
    env.seed_sample_store();
    interact(cx, window, |w, cx| w.click("refresh-recording", cx));
    interact(cx, window, |w, cx| {
        assert_eq!(view.read(cx).daemon_status, DaemonStatus::Offline);
        assert_eq!(view.read(cx).items.len(), 5);
        assert!(w.try_find("first-paste-guide").is_none());
    });
}

#[gpui_kit::test]
fn first_paste_daemon_start_preserves_unsaved_text(cx: &mut TestAppContext) {
    use super::popup::{ResidentPopup, dispatch};
    use kopipe_ipc::UiCommand;
    use std::time::Instant;

    let env = TempKopipeEnv::new("restart");
    let (window, view) = open_test_kopipe_window(cx, CategoryTab::All);
    let mut active = Some(ResidentPopup::new(window.into(), &view));
    interact(cx, window, |w, cx| {
        w.click("first-add", cx);
        w.input("unsaved", cx);
    });
    env.seed_sample_store();
    cx.update(|cx| {
        assert!(dispatch(&mut active, UiCommand::DaemonStarted, Instant::now(), cx).is_none());
    });
    cx.run_until_parked();
    interact(cx, window, |_, cx| {
        let state = view.read(cx);
        assert_eq!(state.items.len(), 5);
        let RightPaneMode::NewHistoryForm { body_input, .. } = &state.right_mode else {
            panic!("refresh closed the draft");
        };
        assert_eq!(body_input.read(cx).value().to_string(), "unsaved");
    });
}

#[gpui_kit::test]
fn first_paste_resume_detects_stopped_daemon(cx: &mut TestAppContext) {
    use super::DaemonStatus;

    let _env = TempKopipeEnv::new("resume");
    let (window, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, window, |w, cx| {
        view.update(cx, |v, cx| {
            v.daemon_status = DaemonStatus::Paused;
            cx.notify();
        });
        w.render_frame(cx);
        w.click("resume-recording", cx);
        assert_eq!(view.read(cx).daemon_status, DaemonStatus::Paused);
    });
    interact(cx, window, |w, cx| {
        assert_eq!(view.read(cx).daemon_status, DaemonStatus::Offline);
        assert!(w.try_find("recording-offline").is_some());
    });
}

#[gpui_kit::test]
fn empty_search_can_broaden_or_clear_without_retyping(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("empty-search");
    env.seed_sample_store();
    let (window, view) = open_test_kopipe_window(cx, CategoryTab::Images);
    interact(cx, window, |w, cx| {
        w.click("kopipe-search-input", cx);
        w.input("kensaku", cx);
    });
    interact(cx, window, |w, cx| {
        assert!(w.try_find("first-paste-guide").is_none());
        w.click("broaden-history", cx);
        assert_eq!(view.read(cx).query, "kensaku");
        assert_eq!(view.read(cx).category, CategoryTab::All);
        assert_eq!(view.read(cx).visible_len(), 1);
        w.press("ctrl-a", cx);
        w.input("no-such-record", cx);
    });
    interact(cx, window, |w, cx| {
        assert!(w.try_find("broaden-history").is_none());
        w.click("clear-empty-search", cx);
        assert!(view.read(cx).query.is_empty());
        assert_eq!(view.read(cx).visible_len(), 5);
        w.input("github", cx);
    });
    view.read_with(cx, |view, _| {
        assert_eq!(view.query, "github");
        assert_eq!(view.visible_len(), 1);
    });
}

#[gpui_kit::test]
fn bundle_review_cancel_reopen_and_revoke_with_only_the_keyboard(cx: &mut TestAppContext) {
    use kopipe_core::{BundleContent, HistoryQuery};
    let env = TempKopipeEnv::new("bundle-review");
    env.seed_sample_store();
    let store = Store::open_default().unwrap();
    let original = store.search_history(&HistoryQuery::default()).unwrap();
    let (window, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, window, |w, cx| {
        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string("keep me".into()));
        w.click("kopipe-search-input", cx);
        w.press("shift-down", cx);
        w.press("shift-down", cx);
        w.press("ctrl-b", cx);
    });
    let selected = view.read_with(cx, |view, _| {
        view.visible_history().iter().take(3).map(|i| i.id).collect::<Vec<_>>()
    });
    interact(cx, window, |w, cx| {
        w.input("Search task", cx);
        w.press("tab", cx);
        w.input("English works", cx);
        w.press("tab", cx);
        w.input("Test Japanese", cx);
        w.press("tab", cx);
        w.press("alt-down", cx);
        w.press("down", cx);
        w.press("delete", cx);
        w.press("ctrl-enter", cx);
        assert!(w.try_find("bundle-confirm").is_some());
        w.press("ctrl-enter", cx);
        w.press("escape", cx);
        assert!(w.try_find("bundle-save").is_some());
        assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), "keep me");
    });
    assert!(store.find_bundles("", true).unwrap().is_empty());
    interact(cx, window, |w, cx| w.press("ctrl-s", cx));
    let results = store.find_bundles("Japanese", true).unwrap();
    assert_eq!(results.len(), 1);
    let first = store.open_bundle(results[0].id).unwrap().unwrap();
    assert_eq!(first.name, "Search task");
    assert_eq!(first.tried, "English works");
    assert_eq!(first.next, "Test Japanese");
    assert_eq!(
        first.entries.iter().map(|e| e.history_id.unwrap()).collect::<Vec<_>>(),
        [selected[1], selected[0]]
    );
    assert!(first.share_id.is_none());
    assert!(store.get_shared_bundle(first.id).unwrap().is_none());
    assert_eq!(original, store.search_history(&HistoryQuery::default()).unwrap());

    interact(cx, window, |w, cx| {
        w.press("escape", cx);
        assert!(view.read(cx).bundle_view.is_none());
    });
    store.save_bundle(&kopipe_core::BundleDraft::new("Other task".to_string())).unwrap();

    let (reopened, _) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, reopened, |w, cx| {
        w.click("kopipe-search-input", cx);
        w.press("ctrl-shift-b", cx);
        w.input("English", cx);
    });
    interact(cx, reopened, |w, cx| {
        assert!(w.try_find("bundle-choose").is_some());
        w.press("enter", cx);
    });
    interact(cx, reopened, |w, cx| {
        assert!(w.try_find("bundle-save").is_some());
        w.press("ctrl-enter", cx);
        w.press("ctrl-shift-enter", cx);
    });
    let id = store.open_bundle(first.id).unwrap().unwrap().share_id.unwrap();
    assert_ne!(id, first.id);
    let shared = Store::read_shared_bundle(id, 0).unwrap().unwrap();
    assert_eq!(shared.name, first.name);
    assert_eq!(shared.tried, first.tried);
    assert_eq!(shared.next, first.next);
    assert_eq!(
        shared.entries,
        first.entries.iter().map(|e| e.content.clone()).collect::<Vec<BundleContent>>()
    );
    interact(cx, reopened, |w, cx| {
        assert!(w.try_find("bundle-copy").is_some());
        assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), "keep me");
        w.press("ctrl-c", cx);
        assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), format!("kopipe bundle get {id} --json"));
        w.press("ctrl-shift-c", cx);
        let prompt = cx.read_from_clipboard().unwrap().text().unwrap();
        assert!(prompt.contains(&format!(r#"clipboard_get_bundle {{"id":"{id}"}}"#)));
        assert!(!prompt.contains(&first.name));
        assert!(!prompt.contains(&first.tried));
        assert!(!prompt.contains(&first.next));
        assert!(kopipe_core::contains_bundle_reference(&prompt));
        w.click("bundle-copy", cx);
        assert_ne!(cx.read_from_clipboard().unwrap().text().unwrap(), prompt);
        w.click("bundle-copy-mcp", cx);
        assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), prompt);
        w.press("ctrl-r", cx);
        w.press("escape", cx);
        w.press("ctrl-g", cx);
    });
    assert!(store.get_shared_bundle(id).unwrap().is_some());
    interact(cx, reopened, |w, cx| {
        w.press("ctrl-r", cx);
        w.press("ctrl-shift-enter", cx);
    });
    assert!(store.get_shared_bundle(id).unwrap().is_none());
    assert!(store.open_bundle(first.id).unwrap().unwrap().share_id.is_none());
}

#[gpui_kit::test]
fn bundle_add_by_search_then_cancel_discard_or_delete_privately(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("bundle-picker");
    env.seed_sample_store();
    let store = Store::open_default().unwrap();
    let (window, view) = open_test_kopipe_window(cx, CategoryTab::Links);
    interact(cx, window, |w, cx| {
        w.click("kopipe-search-input", cx);
        w.press("ctrl-b", cx);
    });
    interact(cx, window, |w, cx| {
        w.input("Notes", cx);
        w.press("ctrl-k", cx);
        w.input("kensaku", cx);
    });
    interact(cx, window, |w, cx| {
        assert!(w.try_find("bundle-choose").is_some());
        w.press("enter", cx);
    });
    interact(cx, window, |w, cx| {
        w.press("escape", cx);
        assert!(w.try_find("bundle-confirm").is_some());
        w.press("escape", cx);
        w.press("ctrl-s", cx);
    });
    let rows = store.find_bundles("検索", true).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].entry_count, 2);
    interact(cx, window, |w, cx| {
        w.press("escape", cx);
        assert!(view.read(cx).bundle_view.is_none());
        assert_eq!(view.read(cx).category, CategoryTab::Links);
        w.click("saved-bundles-btn", cx);
    });
    interact(cx, window, |w, cx| {
        w.click("bundle-delete", cx);
        w.click("bundle-confirm", cx);
    });
    assert!(store.find_bundles("", true).unwrap().is_empty());
    assert_eq!(store.search_history(&Default::default()).unwrap().len(), 5);
}

#[gpui_kit::test]
fn saving_a_bundle_does_not_interrupt_the_next_sentence(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("bundle-focus");
    env.seed_sample_store();
    let (window, _) = open_test_kopipe_window(cx, CategoryTab::Links);
    interact(cx, window, |w, cx| {
        w.click("kopipe-search-input", cx);
        w.press("ctrl-b", cx);
    });
    interact(cx, window, |w, cx| {
        w.input("Notes", cx);
        w.press("tab", cx);
        w.input("first", cx);
        w.press("ctrl-s", cx);
        w.input(" second", cx);
    });
    let store = Store::open_default().unwrap();
    let id = store.find_bundles("Notes", true).unwrap()[0].id;
    assert_eq!(store.open_bundle(id).unwrap().unwrap().tried, "first");
    interact(cx, window, |w, cx| {
        w.input(" third", cx);
        w.press("ctrl-s", cx);
    });
    let saved = store.open_bundle(id).unwrap().unwrap();
    assert_eq!(saved.tried, "first second third");
    assert_eq!(saved.entries.len(), 1);
    assert!(saved.share_id.is_none());
}

#[gpui_kit::test]
fn disabled_shell_history_and_unreadable_config_fail_closed(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("bundle-config");
    env.seed_sample_store();
    let (window, view) = open_test_kopipe_window(cx, CategoryTab::Links);
    interact(cx, window, |w, cx| {
        view.update(cx, |this, cx| {
            this.shell_history = vec![kopipe_platform::ShellHistoryEntry {
                command: "echo hiddencommand".to_string(),
                cwd: None,
                shell: "bash".to_string(),
                timestamp_ms: Some(now_ms()),
                frequency: 1,
            }];
            let mut config = this.config.clone();
            config.features.shell_history = false;
            this.apply_config(config, w, cx);
            assert!(this.shell_history.is_empty());
        });
        w.click("kopipe-search-input", cx);
        w.press("ctrl-b", cx);
    });
    interact(cx, window, |w, cx| {
        w.press("ctrl-k", cx);
        w.input("hiddencommand", cx);
    });
    interact(cx, window, |w, cx| {
        assert!(w.try_find("bundle-choose").is_none());
        w.press("escape", cx);
        w.press("ctrl-enter", cx);
        assert!(w.try_find("bundle-confirm").is_some());
        let path = kopipe_core::default_config_path();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "[mcp").unwrap();
        w.press("ctrl-shift-enter", cx);
    });
    interact(cx, window, |w, _| {
        assert!(w.try_find("bundle-copy").is_none());
        assert!(w.try_find("bundle-confirm").is_some());
    });
    assert!(Store::open_default().unwrap().find_bundles("", true).unwrap().is_empty());
}

#[gpui_kit::test]
fn supports_one_hand_cycle_agent_bundle_and_prompt_promotion(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("agent-features");
    env.seed_sample_store();

    let (handle, view) = open_test_kopipe_window(cx, CategoryTab::All);

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);

        // One-hand Alt+V arms one-hand paste and advances selection.
        assert!(!view.read(cx).one_hand_paste_armed);
        assert_eq!(view.read(cx).selected_idx, 0);
        window.click("kopipe-search-input", cx);
        window.press("alt-v", cx);
        assert!(view.read(cx).one_hand_paste_armed);
        assert_eq!(view.read(cx).selected_idx, 1);

        window.press("alt-l", cx);
        assert_eq!(view.read(cx).category, CategoryTab::Later);
        assert!(!view.read(cx).one_hand_paste_armed, "releasing Alt must not paste after switching tabs");
        window.press("alt-h", cx);
        window.press("ctrl-b", cx);
        assert!(view.read(cx).bundle_view.is_some());
        window.press("escape", cx);
        assert!(view.read(cx).bundle_view.is_none());

        // Ctrl+T promotes selected text with URL/file path into a templated NewSnippetForm.
        view.update(cx, |this, cx| {
            this.items.insert(
                0,
                sample_history_item(
                    "Review crates/kopipe-ui/src/lib.rs and https://github.com/Kairi/kopipe",
                    ContentKind::Text,
                ),
            );
            this.selected_idx = 0;
            cx.notify();
        });
        window.render_frame(cx);
        window.press("ctrl-t", cx);
        assert!(matches!(
            view.read(cx).right_mode,
            RightPaneMode::NewSnippetForm { .. }
        ));
    })
    .expect("agent features UI test succeeded");
    cx.run_until_parked();
}

#[gpui_kit::test]
fn renders_ui_and_settings_in_all_four_languages(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("i18n-four-languages");
    env.seed_sample_store();

    let (handle, view) = open_test_kopipe_window(cx, CategoryTab::All);

    cx.update_window(handle.into(), |_, window, cx| {
        for (code, expected_settings_title) in [
            ("en", "Settings"),
            ("ja", "設定"),
            ("zh", "设置"),
            ("ko", "설정"),
        ] {
            view.update(cx, |this, cx| {
                this.config.ui.language = code.to_string();
                this.settings_draft.ui.language = code.to_string();
                this.settings_open = false;
                this.keybind_overlay_open = true;
                this.keybind_overlay_pinned = true;
                cx.notify();
            });
            assert_eq!(view.read(cx).l10n().settings_title(), expected_settings_title);
            window.render_frame(cx);

            // Render Settings view with live language preview
            view.update(cx, |this, cx| {
                this.keybind_overlay_open = false;
                this.settings_open = true;
                this.settings_section = SettingsSection::Appearance;
                cx.notify();
            });
            assert_eq!(view.read(cx).l10n().settings_title(), expected_settings_title);
            window.render_frame(cx);
        }
    })
    .expect("4-language UI test succeeded");
    cx.run_until_parked();
}

#[gpui_kit::test]
fn keyboard_only_reader_view_and_command_palette_work(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("reader-and-palette");
    env.seed_sample_store();

    let (handle, view) = open_test_kopipe_window(cx, CategoryTab::All);

    // Seed a 40-line long document at index 0.
    let long_doc: String = (1..=40)
        .map(|i| {
            if i == 25 {
                format!("Line {i:02}: needle keyword inside long document")
            } else {
                format!("Line {i:02}: sample paragraph content for reading mode")
            }
        })
        .collect::<Vec<_>>()
        .join("\n");

    cx.update_window(handle.into(), |_, window, cx| {
        view.update(cx, |this, cx| {
            this.items
                .insert(0, sample_history_item(&long_doc, ContentKind::Text));
            this.selected_idx = 0;
            cx.notify();
        });
        window.render_frame(cx);

        // Open Reader View with Ctrl+R while search input is focused.
        window.click("kopipe-search-input", cx);
        window.press("ctrl-r", cx);
        assert!(view.read(cx).reader_view.is_some());
        assert_eq!(view.read(cx).reader_view.as_ref().unwrap().current_line, 0);

        // Navigate purely with keyboard: j, space, b, G, g, w, l, +, -
        window.press("j", cx);
        assert_eq!(view.read(cx).reader_view.as_ref().unwrap().current_line, 1);

        window.press("space", cx);
        assert_eq!(view.read(cx).reader_view.as_ref().unwrap().current_line, 13);

        window.press("b", cx);
        assert_eq!(view.read(cx).reader_view.as_ref().unwrap().current_line, 1);

        window.press("shift-g", cx);
        assert_eq!(view.read(cx).reader_view.as_ref().unwrap().current_line, 39);

        window.press("g", cx);
        assert_eq!(view.read(cx).reader_view.as_ref().unwrap().current_line, 0);

        let initial_wrap = view.read(cx).reader_view.as_ref().unwrap().wrap;
        window.press("w", cx);
        assert_ne!(view.read(cx).reader_view.as_ref().unwrap().wrap, initial_wrap);

        let initial_ln = view.read(cx).reader_view.as_ref().unwrap().show_line_numbers;
        window.press("l", cx);
        assert_ne!(
            view.read(cx).reader_view.as_ref().unwrap().show_line_numbers,
            initial_ln
        );

        // Open in-reader search with `/` and jump to matching line 25 (0-based index 24).
        window.press("/", cx);
        assert!(view.read(cx).reader_view.as_ref().unwrap().search_open);
        window.input("needle", cx);
    })
    .expect("reader search input succeeded");

    cx.run_until_parked();

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        {
            let reader = view.read(cx).reader_view.as_ref().unwrap();
            assert_eq!(reader.match_lines, vec![24]);
            assert_eq!(reader.current_line, 24);
        }

        // Press Enter to return focus to Reader body, then `q` to close search and `q` again to close Reader View.
        window.press("enter", cx);
        window.press("q", cx);
        assert!(!view.read(cx).reader_view.as_ref().unwrap().search_open);
        window.press("q", cx);
        assert!(view.read(cx).reader_view.is_none());

        // Open Command Palette with Ctrl+Shift+P.
        window.click("kopipe-search-input", cx);
        window.press("ctrl-shift-p", cx);
        assert!(view.read(cx).command_palette.is_some());

        // Filter for "reader" and execute via Enter -> opens Reader View!
        window.input("reader", cx);
    })
    .expect("palette input succeeded");

    cx.run_until_parked();

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(!view.read(cx).filtered_palette_commands().is_empty());
        window.press("enter", cx);
        assert!(view.read(cx).command_palette.is_none());
        assert!(view.read(cx).reader_view.is_some());

        // Open Command Palette directly from Reader View, then close with Escape.
        window.press("ctrl-shift-p", cx);
        assert!(view.read(cx).command_palette.is_some());
        window.press("escape", cx);
        assert!(view.read(cx).command_palette.is_none());
        assert!(view.read(cx).reader_view.is_some());
    })
    .expect("reader view and command palette test succeeded");
    cx.run_until_parked();
}

#[gpui_kit::test]
fn bottom_to_top_layout_renders_and_reverses_vertical_navigation(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("bottom-to-top");
    env.seed_sample_store();

    let (handle, view) =
        open_test_kopipe_window_with_layout(cx, CategoryTab::All, PopupLayoutDirection::BottomToTop);

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);

        let len = view.read(cx).visible_len();
        assert!(len >= 5);
        assert_eq!(view.read(cx).selected_idx, 0);
        // Logical index 0 sits at the bottom child (after child 0 spacer); last item sits at child 1.
        assert_eq!(view.read(cx).list_scroll_child_index(0, len), Some(len));
        assert_eq!(view.read(cx).list_scroll_child_index(len - 1, len), Some(1));

        // Rendered layout bounds confirm bottom-to-top reversal on screen:
        // category tabs sit below the main list pane, and item 0 sits below the oldest item.
        let list_bounds = view.read(cx).list_scroll.bounds();
        let tabs_bounds = window.find("category-tabs").bounds();
        assert!(
            tabs_bounds.origin.y >= list_bounds.bottom(),
            "expected category tabs ({:?}) below main list ({:?}) in BottomToTop layout",
            tabs_bounds,
            list_bounds,
        );
        let item0_bounds = view
            .read(cx)
            .list_scroll
            .bounds_for_item(len)
            .expect("item 0 rendered bounds");
        let oldest_bounds = view
            .read(cx)
            .list_scroll
            .bounds_for_item(1)
            .expect("oldest item rendered bounds");
        assert!(
            item0_bounds.origin.y > oldest_bounds.origin.y,
            "expected newest item ({:?}) rendered below oldest item ({:?}) in BottomToTop layout",
            item0_bounds,
            oldest_bounds,
        );

        // Visual Up (SelectPrev) walks away from the bottom search bar: 0 -> 1 -> 2.
        window.press("up", cx);
        assert_eq!(view.read(cx).selected_idx, 1);
        window.press("ctrl-p", cx);
        assert_eq!(view.read(cx).selected_idx, 2);

        // Visual Down (SelectNext) walks back toward the bottom search bar and wraps: 2 -> 1 -> 0 -> len-1.
        window.press("down", cx);
        assert_eq!(view.read(cx).selected_idx, 1);
        window.press("ctrl-n", cx);
        assert_eq!(view.read(cx).selected_idx, 0);
        window.press("down", cx);
        assert_eq!(view.read(cx).selected_idx, len - 1);
        window.press("up", cx);
        assert_eq!(view.read(cx).selected_idx, 0);

        // Shift+Up extends multi-selection upward (0 -> 1 -> 2); Shift+Down walks back and clamps at 0.
        window.press("shift-up", cx);
        assert_eq!(view.read(cx).selected_idx, 1);
        assert_eq!(picked_rows(view.read(cx)), [0, 1]);
        window.press("shift-up", cx);
        assert_eq!(view.read(cx).selected_idx, 2);
        assert_eq!(picked_rows(view.read(cx)), [0, 1, 2]);
        window.press("shift-down", cx);
        assert_eq!(view.read(cx).selected_idx, 1);
        window.press("shift-down", cx);
        assert_eq!(view.read(cx).selected_idx, 0);
        window.press("shift-down", cx);
        assert_eq!(view.read(cx).selected_idx, 0);

        // Alt+V (OneHandCycle) preserves logical forward cycling 0 -> 1 -> 2.
        window.click("kopipe-search-input", cx);
        window.press("alt-v", cx);
        assert_eq!(view.read(cx).selected_idx, 1);
        window.press("alt-v", cx);
        assert_eq!(view.read(cx).selected_idx, 2);
        view.update(cx, |this, _| this.one_hand_paste_armed = false);

        // Render across visible tabs and Settings in BottomToTop layout without panic.
        let visible_tabs = CategoryTab::visible_tabs_from_config(&view.read(cx).config);
        for _ in 0..visible_tabs.len() {
            window.press("tab", cx);
        }

        window.press("ctrl-,", cx);
        assert!(view.read(cx).settings_open);
        for section in SettingsSection::ALL {
            view.update(cx, |this, cx| {
                this.settings_section = section;
                cx.notify();
            });
            window.render_frame(cx);
        }
        window.press("ctrl-,", cx);
        assert!(!view.read(cx).settings_open);

        // Empty list returns None for list_scroll_child_index.
        view.update(cx, |this, cx| {
            this.query = "no-such-item-xyz-99999".to_string();
            cx.notify();
        });
        let len = view.read(cx).visible_len();
        assert_eq!(view.read(cx).list_scroll_child_index(0, len), None);
        window.render_frame(cx);
    })
    .expect("bottom-to-top layout test succeeded");

    cx.run_until_parked();
}

#[gpui_kit::test]
fn customizes_font_size_and_window_size_live_with_discard_and_save(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("ui-sizing");
    env.seed_sample_store();

    let (handle, view) = open_test_kopipe_window(cx, CategoryTab::All);

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);

        assert_eq!(window.rem_size(), px(16.0));
        assert_eq!(view.read(cx).preview_font_size, 16.0);
        assert_eq!(view.read(cx).preview_width, 1060.0);
        assert_eq!(view.read(cx).preview_height, 680.0);

        // Open Settings (Appearance) and adjust font & window size via live preview handlers.
        window.press("ctrl-,", cx);
        assert!(view.read(cx).settings_open);

        view.update(cx, |this, cx| {
            this.set_draft_font_size(17.0, window, cx);
            this.set_draft_window_size(1140.0, 620.0, cx);
        });
        window.render_frame(cx);

        assert_eq!(view.read(cx).preview_font_size, 17.0);
        assert_eq!(window.rem_size(), px(17.0));
        assert_eq!(view.read(cx).preview_width, 1140.0);
        assert_eq!(view.read(cx).preview_height, 620.0);

        // Discarding Settings (Ctrl+,) reverts live preview back to saved config.
        window.press("ctrl-,", cx);
        assert!(!view.read(cx).settings_open);
        assert_eq!(view.read(cx).preview_font_size, 16.0);
        assert_eq!(window.rem_size(), px(16.0));
        assert_eq!(view.read(cx).preview_width, 1060.0);
        assert_eq!(view.read(cx).preview_height, 680.0);

        // Re-open Settings, adjust, and Save & Apply.
        window.press("ctrl-,", cx);
        view.update(cx, |this, cx| {
            this.set_draft_font_size(17.0, window, cx);
            this.set_draft_window_size(1140.0, 680.0, cx);
            this.save_settings_draft(window, cx);
        });
        window.render_frame(cx);

        assert_eq!(view.read(cx).config.ui.font_size, 17.0);
        assert_eq!(view.read(cx).config.ui.width, 1140.0);
        assert_eq!(window.rem_size(), px(17.0));

        let persisted = kopipe_core::KopipeConfig::load().expect("reload saved config");
        assert_eq!(persisted.ui.font_size, 17.0);
        assert_eq!(persisted.ui.width, 1140.0);

        // Command Palette sizing commands update font size & window size immediately.
        view.update(cx, |this, cx| {
            this.execute_palette_command(
                super::command_palette::PaletteCommandId::AdjustFontSize(1),
                window,
                cx,
            );
            this.execute_palette_command(
                super::command_palette::PaletteCommandId::SetWindowSize(820, 540),
                window,
                cx,
            );
        });
        window.render_frame(cx);

        assert_eq!(view.read(cx).config.ui.font_size, 18.0);
        assert_eq!(window.rem_size(), px(18.0));
        assert_eq!(view.read(cx).config.ui.width, 820.0);
        assert_eq!(view.read(cx).config.ui.height, 540.0);
    })
    .expect("UI sizing test succeeded");

    cx.run_until_parked();
}

#[gpui_kit::test]
fn japanese_help_overlay_stays_within_window_bounds(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("ja-help-bounds");
    env.seed_sample_store();

    let (handle, view) = open_test_kopipe_window(cx, CategoryTab::All);

    cx.update_window(handle.into(), |_, window, cx| {
        for (lang, font_sz, w, h) in [
            ("ja", 16.0f32, 960.0f32, 620.0f32),
            ("ja", 20.0f32, 820.0f32, 540.0f32),
            ("ja", 22.0f32, 640.0f32, 420.0f32),
            ("en", 22.0f32, 640.0f32, 420.0f32),
            ("zh", 18.0f32, 820.0f32, 540.0f32),
            ("ko", 18.0f32, 820.0f32, 540.0f32),
        ] {
            view.update(cx, |this, cx| {
                this.config.ui.language = lang.to_string();
                this.settings_draft.ui.language = lang.to_string();
                this.keybind_overlay_open = true;
                this.keybind_overlay_pinned = true;
                this.set_preview_font_size(font_sz, window, cx);
                this.set_preview_window_size(w, h, cx);
            });
            window.render_frame(cx);

            let vp = window.viewport_size();
            let help_bounds = view.read(cx).help_scroll.bounds();
            assert!(
                f32::from(help_bounds.size.height) > 100.0,
                "help scroll body collapsed for lang={lang} font={font_sz}: {help_bounds:?}"
            );
            assert!(
                f32::from(help_bounds.right()) <= f32::from(vp.width) + 0.5,
                "help overlay overflowed horizontally for lang={lang} font={font_sz}: bounds={help_bounds:?} vp={vp:?}"
            );
            assert!(
                f32::from(help_bounds.bottom()) <= f32::from(vp.height) + 0.5,
                "help overlay overflowed vertically for lang={lang} font={font_sz}: bounds={help_bounds:?} vp={vp:?}"
            );
        }
    })
    .expect("Japanese help overlay bounds test succeeded");

    cx.run_until_parked();
}

#[gpui_kit::test]
fn settings_keyboard_nav_date_separators_and_highlighting_work(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("ui-polish");
    env.seed_sample_store();

    let (handle, view) = open_test_kopipe_window(cx, CategoryTab::All);

    cx.update_window(handle.into(), |_, window, cx| {
        // Seed an older item from 3 days ago so date separators activate alongside Today items.
        view.update(cx, |this, cx| {
            let mut old_item = sample_history_item(
                "pub fn demo() -> bool { true } // kopipe highlight",
                ContentKind::Code,
            );
            old_item.last_used_at_ms = now_ms() - 3 * 86_400_000;
            this.items.push(old_item);
            this.query = "kopipe".to_string();
            cx.notify();
        });
        window.render_frame(cx);

        // Render Timeline with multi-day items and syntax/search highlights.
        window.press("ctrl-6", cx);
        assert_eq!(view.read(cx).category, CategoryTab::Timeline);

        // Open Settings and verify pure keyboard navigation: Tab, Ctrl+3, Down, Enter (toggle), Ctrl+S.
        window.press("ctrl-,", cx);
        assert!(view.read(cx).settings_open);
        assert_eq!(view.read(cx).settings_section, SettingsSection::Appearance);

        window.press("tab", cx);
        assert_eq!(view.read(cx).settings_section, SettingsSection::TabsAndLayout);

        window.press("ctrl-3", cx);
        assert_eq!(view.read(cx).settings_section, SettingsSection::Features);
        assert_eq!(view.read(cx).settings_focus_idx, 0);

        window.press("down", cx);
        assert_eq!(view.read(cx).settings_focus_idx, 1);

        let initial_auto_paste = view.read(cx).settings_draft.features.auto_paste;
        window.press("enter", cx);
        assert_ne!(
            view.read(cx).settings_draft.features.auto_paste,
            initial_auto_paste
        );

        // Ctrl+S saves & applies Settings directly from keyboard.
        window.press("ctrl-s", cx);
        assert_eq!(
            view.read(cx).config.features.auto_paste,
            !initial_auto_paste
        );
    })
    .expect("settings keyboard nav & UI polish test succeeded");

    cx.run_until_parked();
}

#[gpui_kit::test]
fn excludes_prompts_from_text_and_timeline_and_supports_dir_and_search_help(
    cx: &mut TestAppContext,
) {
    let _env = TempKopipeEnv::new("prompts-timeline-dir");
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);

    win.update(cx, |_, window, cx| {
        let now = now_ms();
        let make_item = |text: &str, app: &str, ts: i64| HistoryItem {
            id: Ulid::new(),
            paste_later: false,
            host_id: "h1".to_string(),
            hostname: "test".to_string(),
            source_app: Some(app.to_string()),
            source_title: None,
            kind: ContentKind::Text,
            mime_types: vec!["text/plain;charset=utf-8".to_string()],
            text_content: Some(text.to_string()),
            blob_hash: None,
            byte_size: text.len() as u64,
            image_width: None,
            image_height: None,
            content_hash: format!("hash-{ts}"),
            pinned: false,
            use_count: 0,
            created_at_ms: ts,
            last_used_at_ms: ts,
            updated_at_ms: ts,
            deleted_at_ms: None,
            link: None,
        };
        let clip = record_test_clip(&Store::open_default().unwrap(), "plain clipboard note");
        let prompt = make_item(
            "<USER_REQUEST>\nSummarize this PR\n</USER_REQUEST>\n<ADDITIONAL_METADATA>meta</ADDITIONAL_METADATA>",
            "agy:prompt",
            now - 1_000,
        );
        view.update(cx, |view, cx| {
            view.items = vec![clip, prompt];
            view.shell_loaded = true;
            view.shell_history = vec![
                kopipe_platform::ShellHistoryEntry {
                    command: "cargo test --workspace".to_string(),
                    shell: "zsh".to_string(),
                    cwd: Some("/home/kairi/kopipe".to_string()),
                    timestamp_ms: Some(now - 2_000),
                    frequency: 4,
                },
                kopipe_platform::ShellHistoryEntry {
                    command: "git status".to_string(),
                    shell: "zsh".to_string(),
                    cwd: Some("/home/kairi/other".to_string()),
                    timestamp_ms: Some(now - 3_000),
                    frequency: 2,
                },
            ];

            // 1. Text tab excludes AI prompts
            view.category = CategoryTab::Text;
            let text_items = view.visible_history();
            assert_eq!(text_items.len(), 1);
            assert_eq!(text_items[0].text_content.as_deref(), Some("plain clipboard note"));

            // 2. Timeline tab includes Clipboard + Shell, excludes AI prompts
            view.category = CategoryTab::Timeline;
            let tl = view.visible_timeline();
            assert_eq!(tl.len(), 3);
            assert!(tl.iter().all(|e| !e.text.contains("USER_REQUEST")));
            assert!(tl.iter().any(|e| matches!(e.source, super::TimelineSource::Shell)));
            assert!(tl.iter().any(|e| matches!(e.source, super::TimelineSource::Clipboard)));

            // 3. Prompts tab shows cleaned prompt without XML wrapper
            view.category = CategoryTab::Prompts;
            let prompts = view.visible_history();
            assert_eq!(prompts.len(), 1);
            assert_eq!(super::compact_preview(prompts[0]), "Summarize this PR");

            // 4. Shell tab supports directory filtering & search filter guide bar
            view.category = CategoryTab::Shell;
            view.search_help_open = true;
            view.set_shell_dir_filter(Some("/home/kairi/kopipe"), window, cx);
            let filtered_shell = view.visible_shell_history();
            assert_eq!(filtered_shell.len(), 1);
            assert_eq!(filtered_shell[0].command, "cargo test --workspace");

            // 5. Insert date filter token from search guide
            view.insert_search_filter_token("after:24h", window, cx);
            assert!(view.query.contains("after:24h"));
            assert_eq!(view.visible_shell_history().len(), 1);

            // 6. Active filter chips & individual removal
            let pills = view.active_search_filter_tokens();
            assert!(pills.iter().any(|p| p == "after:24h"));
            view.remove_search_filter_token("after:24h", window, cx);
            assert!(!view.query.contains("after:24h"));

            // 7. Esc clears search query first before closing popup
            view.search_help_open = false;
            assert!(!view.query.is_empty());
            view.handle_escape(window, cx);
            assert!(view.query.is_empty());

            // 8. Shell active working directory scope filtering
            view.active_shell_cwd = Some("/home/kairi/kopipe".to_string());
            view.scope = super::SearchScope::CurrentApp;
            assert_eq!(view.visible_shell_history().len(), 1);
            view.scope = super::SearchScope::Global;

            // 9. Prompts role filter (All / Prompts / Responses)
            let response_item = make_item("Here is the PR summary", "agy:response", now - 500);
            view.items.push(response_item);
            view.category = CategoryTab::Prompts;
            view.prompt_role_filter = super::PromptRoleFilter::All;
            assert_eq!(view.visible_history().len(), 2);
            view.prompt_role_filter = super::PromptRoleFilter::Prompts;
            assert_eq!(view.visible_history().len(), 1);
            view.prompt_role_filter = super::PromptRoleFilter::Responses;
            assert_eq!(view.visible_history().len(), 1);

            // 10. Delete -> Undo (Ctrl+Z) restores item immediately
            view.category = CategoryTab::All;
            let count_before = view.items.len();
            view.delete_selected(&super::DeleteSelected, window, cx);
            assert_eq!(view.items.len(), count_before - 1);
            assert!(view.undo.is_some());
            view.undo_last_delete(&super::UndoDelete, window, cx);
            assert_eq!(view.items.len(), count_before);

            cx.notify();
        });
    })
    .expect("prompt exclusion, timeline, shell dir filter, and search help test succeeded");

    cx.run_until_parked();
}

#[gpui_kit::test]
fn finds_the_501st_clip_when_typing_immediately(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("full-history");
    let store = Store::open_default().unwrap();
    let record = |text: String| {
        store
            .record_history(NewHistoryEntry {
                source: None,
                kind: ContentKind::Text,
                mime_types: vec!["text/plain".into()],
                content_hash: text.clone(),
                byte_size: text.len() as u64,
                text_content: Some(text),
                blob_bytes: None,
                image_width: None,
                image_height: None,
            })
            .unwrap()
            .id
    };
    let old_id = record("検索 hello".into());
    for n in 0..500 {
        store.toggle_pin(record(format!("entry {n}"))).unwrap();
    }

    let (win, view) = open_loading_window(cx, CategoryTab::All, PopupLayoutDirection::TopToBottom);
    cx.update_window(win.into(), |_, window, cx| {
        window.input("kensaku", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(win.into(), |_, window, cx| {
        let state = view.read(cx);
        assert_eq!(state.query, "kensaku");
        assert_eq!(state.visible_len(), 1);
        assert_eq!(state.visible_history()[0].id, old_id);
        assert_eq!(state.tab_item_count(CategoryTab::All), 1);
        assert_eq!(state.tab_item_count(CategoryTab::Text), 1);
        assert_eq!(state.tab_item_count(CategoryTab::Pinned), 0);
        window.press("escape", cx);
        window.input("へっぉ", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(win.into(), |_, window, cx| {
        let state = view.read(cx);
        assert_eq!(state.query, "へっぉ");
        assert_eq!(state.visible_history()[0].id, old_id);
        window.press("ctrl-r", cx);
        assert!(view.read(cx).reader_view.is_some());
        window.press("escape", cx);
        window.press("ctrl-d", cx);
        assert!(
            view.read(cx)
                .trashed_items
                .iter()
                .any(|item| item.id == old_id)
        );
    })
    .unwrap();
    cx.run_until_parked();
    win.update(cx, |_, _, cx| {
        assert!(view.read(cx).visible_history().is_empty());
    })
    .unwrap();
}

#[gpui_kit::test]
fn renders_the_keyboard_selection_beyond_120_in_both_directions(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("long-list");
    for direction in [
        PopupLayoutDirection::TopToBottom,
        PopupLayoutDirection::BottomToTop,
    ] {
        let (win, view) = open_test_kopipe_window_with_layout(cx, CategoryTab::All, direction);
        cx.update_window(win.into(), |_, window, cx| {
            view.update(cx, |state, cx| {
                state.items = (0..150)
                    .map(|i| sample_history_item(&format!("row {i}"), ContentKind::Text))
                    .collect();
                cx.notify();
            });
            window.render_frame(cx);
            window.press(
                if direction.is_reversed() {
                    "down"
                } else {
                    "up"
                },
                cx,
            );
            window.render_frame(cx);
            assert_eq!(view.read(cx).selected_idx, 149);
            let list = &view.read(cx).virtual_list;
            let idx = if direction.is_reversed() { 0 } else { 149 };
            let row = list.bounds_for_item(idx).unwrap_or_else(|| {
                panic!(
                    "row {idx} missing in {:?}, top {:?}",
                    list.viewport_bounds(),
                    list.logical_scroll_top()
                )
            });
            assert!(list.viewport_bounds().contains(&row.center()));
            view.update(cx, |state, cx| {
                state.selected_idx = 119;
                state.scroll_list_to_selected();
                cx.notify();
            });
            window.render_frame(cx);
            window.press(
                if direction.is_reversed() {
                    "up"
                } else {
                    "down"
                },
                cx,
            );
            window.render_frame(cx);
            assert_eq!(view.read(cx).selected_idx, 120);
            let list = &view.read(cx).virtual_list;
            let idx = if direction.is_reversed() { 29 } else { 120 };
            let row = list.bounds_for_item(idx).expect("row 121 rendered");
            assert!(list.viewport_bounds().contains(&row.center()));
        })
        .unwrap();
    }
}

#[gpui_kit::test]
fn secondary_lists_reveal_rows_beyond_120_in_both_directions(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("long-tabs");
    env.seed_sample_store();
    for direction in [
        PopupLayoutDirection::TopToBottom,
        PopupLayoutDirection::BottomToTop,
    ] {
        let (win, view) = open_test_kopipe_window_with_layout(cx, CategoryTab::Shell, direction);
        interact(cx, win, |window, cx| {
            view.update(cx, |state, _| {
                state.items.clear();
                state.shell_loaded = true;
                state.shell_history = (0..260).map(|i| kopipe_platform::ShellHistoryEntry {
                    command: if i % 2 == 0 { format!("command-{i}") } else { format!("skip-{i}") },
                    shell: "bash".into(), timestamp_ms: Some(260 - i), cwd: None, frequency: 1,
                }).collect();
                state.snippets.snippets = vec![state.snippets.snippets[0].clone(); 130];
                state.secrets = vec![state.secrets[0].clone(); 130];
                state.recent_files = (0..130).map(|i| kopipe_platform::RecentFile {
                    path: env.root.join(format!("file-{i}")), file_name: format!("file-{i}"),
                    folder_label: "test".into(), byte_size: 10, modified_ms: 1,
                    is_image: false, file_uri: format!("file:///file-{i}"),
                }).collect();
            });
            for (tab, row_id) in [
                (CategoryTab::Shell, "shell-row"),
                (CategoryTab::Timeline, "timeline-row-body"),
                (CategoryTab::Snippets, "snip-row"),
                (CategoryTab::Secrets, "secret-row"),
                (CategoryTab::Files, "file-row"),
            ] {
                view.update(cx, |state, cx| {
                    state.category = tab;
                    let query = match tab {
                        CategoryTab::Shell | CategoryTab::Timeline => "command",
                        _ => "",
                    };
                    state.set_search_query_text(query.into(), window, cx);
                });
                window.render_frame(cx);
                assert_eq!(view.read(cx).visible_len(), 130, "{tab:?}");
                window.press(if direction.is_reversed() { "down" } else { "up" }, cx);
                assert_eq!(view.read(cx).selected_idx, 129, "{tab:?}");
                let row = window.find((row_id, 129usize)).bounds();
                assert!(view.read(cx).virtual_list.viewport_bounds().contains(&row.center()));
                assert!(window.try_find((row_id, 0usize)).is_none());
                window.click((row_id, 128usize), cx);
                assert_eq!(view.read(cx).selected_idx, 128, "{tab:?}");
                if matches!(tab, CategoryTab::Shell | CategoryTab::Timeline) {
                    window.press("ctrl-r", cx);
                    assert_eq!(view.read(cx).reader_view.as_ref().unwrap().text, "command-256");
                    window.press("escape", cx);
                }
            }
        });
    }
}

#[gpui_kit::test]
fn search_follows_the_best_match_until_the_user_moves_the_cursor(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("choose-top");
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, win, |window, cx| {
        view.update(cx, |state, cx| {
            let log = sample_history_item(&format!("needle {}", "log ".repeat(1300)), ContentKind::Text);
            let a = sample_history_item("needle one", ContentKind::Text);
            let b = sample_history_item("needle two", ContentKind::Text);
            state.items = vec![log.clone(), a.clone(), b.clone()];
            state.set_search_query_text("needle".into(), window, cx);
            assert_eq!(state.visible_history()[0].id, a.id);
            let token = state.current_search().unwrap().token.clone();
            let rows = vec![log.clone(), a.clone(), b.clone()];
            state.apply_history_matches(&token, rows.clone(), Default::default());
            assert_eq!(state.visible_history()[state.selected_idx].id, log.id);

            state.set_search_query_text("need".into(), window, cx);
            state.select_next(&super::SelectNext, window, cx);
            state.select_prev(&super::SelectPrev, window, cx);
            let token = state.current_search().unwrap().token.clone();
            state.apply_history_matches(&token, rows, Default::default());
            assert_eq!(state.visible_history()[state.selected_idx].id, a.id);
        });
    });
}

#[gpui_kit::test]
fn search_enter_does_not_retry_a_failed_clipboard_write(cx: &mut TestAppContext) {
    use super::backend::CLIPBOARD_WRITES;

    let _env = TempKopipeEnv::new("failed-write");
    record_test_clip(&Store::open_default().unwrap(), "needle");
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, win, |w, cx| w.input("needle", cx));

    for key in ["enter", "shift-enter", "secondary-enter"] {
        CLIPBOARD_WRITES.set(0);
        interact(cx, win, |w, cx| w.press(key, cx));
        assert_eq!(CLIPBOARD_WRITES.get(), 1, "{key}");
        view.read_with(cx, |state, _| {
            let error = state.l10n().clipboard_error(kopipe_ipc::ClipboardWriteError::Failed);
            assert_eq!(state.toast.as_deref(), Some(error));
            assert!(state.pending_paste.is_none());
        });
    }
}

#[gpui_kit::test]
fn snippet_enter_does_not_retry_a_failed_clipboard_write(cx: &mut TestAppContext) {
    use super::backend::CLIPBOARD_WRITES;

    let env = TempKopipeEnv::new("snippet-write");
    env.seed_sample_store();
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::Snippets);
    interact(cx, win, |w, cx| w.press("enter", cx));
    interact(cx, win, |w, cx| w.input("Alice", cx));
    for key in ["enter", "ctrl-enter"] {
        CLIPBOARD_WRITES.set(0);
        interact(cx, win, |w, cx| w.press(key, cx));
        assert_eq!(CLIPBOARD_WRITES.get(), 1, "{key}");
        view.read_with(cx, |state, cx| {
            assert_eq!(state.collect_snippet_form_values(cx)["name"], "Alice");
        });
    }
}

#[gpui_kit::test]
fn ctrl_enter_restores_only_one_clip_without_pasting_the_next(cx: &mut TestAppContext) {
    use super::backend::CLIPBOARD_WRITES;

    let _env = TempKopipeEnv::new("trash-restore");
    let store = Store::open_default().unwrap();
    for text in ["first", "second"] {
        assert!(store.soft_delete(record_test_clip(&store, text).id).unwrap());
    }
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::Trash);
    let selected = view.read_with(cx, |state, _| state.visible_history()[0].id);
    CLIPBOARD_WRITES.set(0);
    interact(cx, win, |w, cx| w.press("ctrl-enter", cx));
    assert!(store.get_history_item(selected).unwrap().is_some());
    assert_eq!(store.list_trashed_history(10).unwrap().len(), 1);
    assert_eq!(CLIPBOARD_WRITES.get(), 0);
}

#[gpui_kit::test]
fn typing_and_enter_in_one_frame_wait_for_the_typed_query(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("startup-enter-query");
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, win, |w, cx| {
        view.update(cx, |state, _| state.history_loaded = false);
        w.input("kensaku", cx);
        w.press("enter", cx);
    });
    interact(cx, win, |w, cx| {
        let state = view.read(cx);
        assert_eq!(state.query, "kensaku");
        assert!(state.pending_paste.is_some());
        w.input("x", cx);
    });
    view.read_with(cx, |state, _| assert!(state.pending_paste.is_none()));
}

#[gpui_kit::test]
fn enter_at_startup_waits_for_the_initial_list_and_cancels_on_typing(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("startup-enter");
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, win, |w, cx| {
        view.update(cx, |state, _| state.history_loaded = false);
        w.press("enter", cx);
    });
    interact(cx, win, |w, cx| {
        assert!(view.read(cx).pending_paste.is_some());
        w.input("other", cx);
    });
    view.read_with(cx, |state, _| assert!(state.pending_paste.is_none()));
}

#[gpui_kit::test]
fn snippets_with_user_fields_never_paste_blanks_in_a_batch(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("snippet-batch");
    env.seed_sample_store();
    Store::open_default().unwrap().upsert_snippet(None, None, "Closing".into(), "Regards, {{sender}}".into(), None).unwrap();
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::Snippets);
    interact(cx, win, |w, cx| {
        w.press("shift-down", cx);
        assert_eq!(picked_rows(view.read(cx)), [0, 1]);
        assert!(w.try_find("selection-hint").is_some());
        assert!(w.try_find("selection-paste").is_none());
        assert!(view.read(cx).selected_text().is_none());
        w.press("enter", cx);
        assert_eq!(picked_rows(view.read(cx)), [0, 1]);
        assert!(view.read(cx).toast.is_some());
    });
}

#[gpui_kit::test]
fn shell_and_timeline_navigation_never_select_unrendered_commands(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("visible-command");
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::Shell);
    interact(cx, win, |window, cx| {
        view.update(cx, |state, cx| {
            state.shell_loaded = true;
            state.shell_history = (0..200).map(|i| kopipe_platform::ShellHistoryEntry {
                command: format!("command-{i}"), shell: "bash".into(),
                timestamp_ms: Some(i), cwd: None, frequency: 1,
            }).collect();
            for tab in [CategoryTab::Shell, CategoryTab::Timeline] {
                state.category = tab;
                state.selected_idx = 0;
                state.select_prev(&super::SelectPrev, window, cx);
                assert_eq!(state.selected_idx + 1, state.visible_len());
                state.extend_select_next(&super::ExtendSelectNext, window, cx);
                assert!(state.picked.is_empty());
                state.one_hand_cycle(&super::OneHandCycle, window, cx);
                assert_eq!(state.selected_idx, 0);
            }
        });
    });
}

#[gpui_kit::test]
fn entering_a_query_then_changing_course_cancels_the_early_paste(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("paste-cancel");
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, win, |w, cx| {
        view.update(cx, |state, _| state.history_loaded = false);
        w.input("kensaku", cx);
    });
    for (key, change) in [("enter", "more"), ("shift-enter", "escape"), ("enter", "tab")] {
        interact(cx, win, |w, cx| w.press(key, cx));
        interact(cx, win, |w, cx| {
            assert!(view.read(cx).pending_paste.is_some(), "{key} with query {}", view.read(cx).query);
            match change {
                "more" => w.input(change, cx),
                _ => w.press(change, cx),
            }
        });
        interact(cx, win, |w, cx| {
            assert!(view.read(cx).pending_paste.is_none());
            if change == "escape" { w.input("kensaku", cx); }
        });
    }
    cx.update(|cx| {
        assert!(view.read(cx).pending_paste.is_none());
    });
}

#[gpui_kit::test]
fn changing_romaji_search_cancels_a_queued_paste(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("paste-romaji");
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, win, |window, cx| {
        view.update(cx, |state, cx| {
            state.set_search_query_text("kensaku".into(), window, cx);
            state.activate_selected(super::PasteStrategy::Auto, window, cx);
            let mut config = state.config.clone();
            state.apply_config(config.clone(), window, cx);
            assert!(state.pending_paste.is_some());

            config.features.romaji_search = !config.features.romaji_search;
            state.apply_config(config, window, cx);
            assert!(state.pending_paste.is_none());
        });
    });
}

#[gpui_kit::test]
fn changing_scope_or_tab_waits_for_the_best_match_of_the_same_scan(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("paste-filters");
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, win, |window, cx| {
        view.update(cx, |state, cx| {
            let a = sample_history_item("match A", ContentKind::Text);
            let b = sample_history_item("match B", ContentKind::Text);
            state.items = vec![a.clone(), b.clone()];
            state.set_search_query_text("match".into(), window, cx);
            let token = state.current_search().unwrap().token.clone();

            state.select_next(&super::SelectNext, window, cx);
            state.cycle_scope(&super::CycleScope, window, cx);
            assert!(state.waiting_for_best_match());
            state.activate_selected(super::PasteStrategy::Auto, window, cx);
            assert!(state.pending_paste.is_some());
            state.next_category(&super::NextCategory, window, cx);
            state.prev_category(&super::PrevCategory, window, cx);
            assert!(state.pending_paste.is_none());

            state.select_next(&super::SelectNext, window, cx);
            state.switch_to_tab(CategoryTab::Text, window, cx);
            assert!(state.waiting_for_best_match());
            let best = sample_history_item("match", ContentKind::Text);
            state.apply_history_matches(&token, vec![best.clone(), a, b], Default::default());
            assert_eq!(state.visible_history()[state.selected_idx].id, best.id);
            state.cycle_scope(&super::CycleScope, window, cx);
            assert!(!state.history_pending());
        });
    });
}

#[gpui_kit::test]
fn replace_the_current_query_without_creating_a_record(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("replace-query");
    env.seed_sample_store();
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, win, |w, cx| w.input("kaigi", cx));
    interact(cx, win, |w, cx| {
        w.press("ctrl-a", cx);
        w.input("kensaku", cx);
    });
    interact(cx, win, |w, cx| {
        assert!(matches!(view.read(cx).right_mode, RightPaneMode::Preview));
        assert_eq!(view.read(cx).query, "kensaku");
        assert_eq!(view.read(cx).visible_len(), 1);
        w.press("ctrl-shift-a", cx);
        assert!(matches!(view.read(cx).right_mode, RightPaneMode::NewHistoryForm { .. }));
    });
}

#[gpui_kit::test]
fn timeline_pastes_all_selected_text_and_never_substitutes_ocr(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("timeline-batch");
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::Timeline);
    interact(cx, win, |w, cx| {
        view.update(cx, |state, cx| {
            let item = sample_history_item("schedule", ContentKind::Text);
            state.shell_history = vec![kopipe_platform::ShellHistoryEntry {
                command: "date -u".into(), shell: "bash".into(), cwd: None,
                timestamp_ms: Some(item.last_used_at_ms - 1000), frequency: 1,
            }];
            state.items = vec![item];
            cx.notify();
        });
        w.render_frame(cx);
        w.press("shift-down", cx);
        assert!(w.try_find("selection-tray").is_some());
        assert_eq!(view.read(cx).selected_text().as_deref(), Some("schedule\ndate -u"));
        w.press("shift-up", cx);
        view.update(cx, |state, cx| {
            state.items[0].kind = ContentKind::Image;
            cx.notify();
        });
        w.press("shift-down", cx);
        assert!(view.read(cx).selected_text().is_none());
        w.press("shift-enter", cx);
        assert!(view.read(cx).toast.is_some());
    });
}

#[gpui_kit::test]
fn timeline_keeps_the_newest_150_and_source_order_on_ties(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("timeline-order");
    let (_, view) = open_test_kopipe_window(cx, CategoryTab::Timeline);
    view.update(cx, |state, _| {
        state.items = (0..100)
            .map(|i| {
                let mut item = sample_history_item(&format!("clip {i}"), ContentKind::Text);
                item.last_used_at_ms = 1_000 - i / 2;
                item
            })
            .collect();
        state.shell_history = (0..100)
            .map(|i| kopipe_platform::ShellHistoryEntry {
                command: format!("command {i}"), shell: "bash".into(), cwd: None,
                timestamp_ms: Some(1_000 - i / 2), frequency: 1,
            })
            .collect();
        let texts: Vec<_> = state.visible_timeline().into_iter().map(|entry| entry.text).collect();
        let expected: Vec<_> = (0..50)
            .flat_map(|t| ["clip", "command"].map(|kind| [2 * t, 2 * t + 1].map(|i| format!("{kind} {i}"))))
            .flatten()
            .take(150)
            .collect();
        assert_eq!(texts, expected);
        state.query = "command 9".into();
        assert_eq!(state.visible_timeline().len(), 19);
    });
}

#[gpui_kit::test]
fn selection_follows_the_order_of_the_meeting_invitation(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("meeting-order");
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, win, |w, cx| {
        view.update(cx, |state, cx| {
            state.items = vec![
                sample_history_item("Exclude me", ContentKind::Text),
                sample_history_item("https://example.org/room/34", ContentKind::Url),
                sample_history_item("Thursday at 2", ContentKind::Text),
            ];
            cx.notify();
        });
        w.render_frame(cx);
        w.press("down", cx);
        w.press("down", cx);
        w.press("shift-up", cx);
        w.press("shift-up", cx);
        w.press("shift-down", cx);
        assert_eq!(picked_rows(view.read(cx)), [2, 1]);
        assert_eq!(view.read(cx).selected_text().unwrap(), "Thursday at 2\nhttps://example.org/room/34");
        w.press("ctrl-b", cx);
    });
    interact(cx, win, |w, cx| w.press("ctrl-s", cx));
    let store = Store::open_default().unwrap();
    let summary = store.find_bundles("", false).unwrap().pop().unwrap();
    let draft = store.open_bundle(summary.id).unwrap().unwrap();
    let texts: Vec<_> = draft.entries.iter().map(|entry| match &entry.content {
        kopipe_core::BundleContent::Text { text, .. } => text.as_str(),
        _ => panic!("unexpected image"),
    }).collect();
    assert_eq!(texts, ["Thursday at 2", "https://example.org/room/34"]);
}

#[gpui_kit::test]
fn a_selection_outlives_another_search_and_a_visit_to_another_tab(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("batch-selection");
    env.seed_sample_store();
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, win, |w, cx| {
        w.press("shift-down", cx);
        w.input("kensaku", cx);
    });
    interact(cx, win, |w, cx| {
        assert_eq!(view.read(cx).selection().len(), 2);
        w.press("escape", cx);
    });
    interact(cx, win, |w, cx| {
        assert_eq!(picked_rows(view.read(cx)), [0, 1]);
        view.update(cx, |state, cx| state.switch_to_tab(CategoryTab::Snippets, w, cx));
        assert!(view.read(cx).selection().is_empty());
        view.update(cx, |state, cx| state.switch_to_tab(CategoryTab::All, w, cx));
        assert_eq!(picked_rows(view.read(cx)), [0, 1]);

        // Choosing where the clips cannot be shown starts a new selection.
        view.update(cx, |state, cx| state.switch_to_tab(CategoryTab::Snippets, w, cx));
        w.press("ctrl-x", cx);
        assert_eq!(picked_rows(view.read(cx)), [0]);
        view.update(cx, |state, cx| state.switch_to_tab(CategoryTab::All, w, cx));
        assert!(view.read(cx).selection().is_empty());
    });
}

#[gpui_kit::test]
fn late_results_preserve_selected_ids_and_ignore_superseded_queries(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("late-search");
    env.seed_sample_store();
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    cx.update_window(win.into(), |_, window, cx| {
        view.update(cx, |state, cx| {
            let a = sample_history_item("match one", ContentKind::Text);
            let b = sample_history_item("match two", ContentKind::Text);
            let extra = sample_history_item("match three", ContentKind::Text);
            state.items = vec![a.clone(), b.clone()];
            state.set_search_query_text("match".into(), window, cx);
            let stale = state.current_search().unwrap().token.clone();
            state.set_search_query_text("different".into(), window, cx);
            state.set_search_query_text("match".into(), window, cx);
            let latest = state.current_search().unwrap().token.clone();
            state.toggle_row(0, cx);
            state.toggle_row(1, cx);
            state.apply_history_matches(&latest, vec![extra, a, b.clone()], Default::default());
            state.apply_history_matches(&stale, vec![], Default::default());
            let rows = state.visible_history();
            assert_eq!(rows.len(), 3);
            assert_eq!(rows[state.selected_idx].id, b.id);
            assert_eq!(picked_rows(state), [1, 2]);
        });
    })
    .unwrap();
    cx.run_until_parked();
}

#[gpui_kit::test]
fn distinguishes_links_locally_without_fetching_them(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("url-preview");
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    cx.update_window(win.into(), |_, window, cx| {
        view.update(cx, |state, cx| {
            let mut link = sample_history_item(
                "https://meet.example.org/a/very/long/common/path/room-42",
                ContentKind::Url,
            );
            link.source_title = Some("Weekly meeting".into());
            let title = super::compact_preview(&link);
            assert!(title.starts_with("meet.example.org"));
            assert!(title.ends_with("room-42"));
            assert!(super::history::row_metadata(&link, state.l10n()).contains("Weekly meeting"));
            state.items = vec![link];
            cx.notify();
        });
        window.render_frame(cx);
        assert!(view.read(cx).loading_pages.is_empty());
    })
    .unwrap();
}

#[gpui_kit::test]
fn ctrl_i_requests_only_the_selected_link_and_shows_the_page(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("link-page");
    // Nothing listens on port 1, so the request fails without leaving this machine.
    let url = "http://127.0.0.1:1/room";
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    cx.update_window(win.into(), |_, window, cx| {
        view.update(cx, |state, cx| {
            state.items = vec![
                sample_history_item(url, ContentKind::Url),
                sample_history_item("plain", ContentKind::Text),
            ];
            cx.notify();
        });
        window.render_frame(cx);
        assert!(window.try_find("link-card").is_some());
        window.press("ctrl-i", cx);
        let link = view.read(cx).items[0].id;
        assert_eq!(view.read(cx).loading_pages, [link]);
        window.press("down", cx);
        window.press("ctrl-i", cx);
        assert_eq!(view.read(cx).loading_pages, [link]);
        window.render_frame(cx);
        assert!(window.try_find("link-card").is_none());
    })
    .unwrap();
}

#[gpui_kit::test]
fn pinning_a_deep_search_result_preserves_the_selection_during_refresh(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("deep-pin");
    let store = Store::open_default().unwrap();
    for n in 0..531 {
        let text = if n < 31 {
            format!("rare {n}")
        } else {
            format!("filler {n}")
        };
        let row = store
            .record_history(NewHistoryEntry {
                source: None,
                kind: ContentKind::Text,
                mime_types: vec!["text/plain".into()],
                text_content: Some(text.clone()),
                content_hash: text.clone(),
                byte_size: text.len() as u64,
                blob_bytes: None,
                image_width: None,
                image_height: None,
            })
            .unwrap();
        if n >= 31 {
            store.toggle_pin(row.id).unwrap();
        }
    }
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    cx.update_window(win.into(), |_, window, cx| window.input("rare", cx))
        .unwrap();
    cx.run_until_parked();
    let selected = cx
        .update_window(win.into(), |_, window, cx| {
            window.render_frame(cx);
            window.press("up", cx);
            let state = view.read(cx);
            assert_eq!(state.selected_idx, 30);
            let id = state.visible_history()[30].id;
            assert!(!state.items.iter().any(|row| row.id == id));
            window.press("ctrl-s", cx);
            let state = view.read(cx);
            let row = state.visible_history()[state.selected_idx];
            assert_eq!(row.id, id);
            assert!(row.pinned);
            id
        })
        .unwrap();
    cx.run_until_parked();
    cx.update_window(win.into(), |_, window, cx| {
        let state = view.read(cx);
        assert_eq!(state.visible_history()[state.selected_idx].id, selected);
        window.press("escape", cx);
        window.press("ctrl-2", cx);
        assert!(
            view.read(cx)
                .visible_history()
                .iter()
                .any(|item| item.id == selected)
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn returning_to_a_query_edited_on_another_tab_restarts_the_search(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("interrupted-search");
    env.seed_sample_store();
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    win.update(cx, |_, window, cx| {
        view.update(cx, |state, cx| {
            state.set_search_query_text("kensaku".into(), window, cx);
            state.category = CategoryTab::Snippets;
            state.set_search_query_text("other".into(), window, cx);
        });
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(win.into(), |_, window, cx| {
        view.update(cx, |state, cx| {
            state.set_search_query_text("kensaku".into(), window, cx);
        });
        window.render_frame(cx);
        window.press("ctrl-1", cx);
    })
    .unwrap();
    cx.run_until_parked();
    win.update(cx, |_, _, cx| {
        assert!(!view.read(cx).current_search().unwrap().pending());
        assert_eq!(view.read(cx).visible_len(), 1);
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_late_ocr_update_keeps_batch_selection_and_changing_filters_disarms_paste(
    cx: &mut TestAppContext,
) {
    let env = TempKopipeEnv::new("late-ocr");
    env.seed_sample_store();
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    cx.update_window(win.into(), |_, window, cx| {
        view.update(cx, |state, cx| {
            let a = sample_history_item("match A", ContentKind::Text);
            let b = sample_history_item("match B", ContentKind::Text);
            let mut image = sample_history_item("match image", ContentKind::Image);
            state.items = vec![a.clone(), b.clone(), image.clone()];
            state.set_search_query_text("match".into(), window, cx);
            state.toggle_row(0, cx);
            state.toggle_row(1, cx);
            image.text_content = Some("match from OCR".into());
            state.patch_history_item(
                image.id,
                |row| row.text_content = image.text_content.clone(),
                cx,
            );
            assert!(state.history_pending());
            assert_eq!(state.visible_history()[1].id, b.id);
            assert_eq!(picked_rows(state), [0, 1]);
            let latest = state.current_search().unwrap().token.clone();
            state.apply_history_matches(&latest, vec![image, a, b.clone()], Default::default());
            assert_eq!(state.visible_history()[state.selected_idx].id, b.id);
            assert_eq!(picked_rows(state), [1, 2]);
            state.one_hand_paste_armed = true;
            state.set_search_query_text("other".into(), window, cx);
            assert!(!state.one_hand_paste_armed);
            assert_eq!(state.selection().len(), 2);
        });
    })
    .unwrap();
    cx.run_until_parked();
}

#[gpui_kit::test]
fn inspect_bundle_png_without_confirming_or_leaking_ocr(cx: &mut TestAppContext) {
    use kopipe_core::BundleContent;
    let _env = TempKopipeEnv::new("inspect-bundle-images");
    // This fixture pins the large image so it can exercise zoom and pan first.
    let mut config = kopipe_core::KopipeConfig::default();
    config.ui.pins_first = true;
    config.save().unwrap();
    let store = Store::open_default().unwrap();
    let mut expected = Vec::new();
    for (width, height) in [(560u32, 320u32), (60, 40)] {
        // Uncompressed RGB BMP with rows already aligned to four bytes.
        let size = 54 + width * height * 3;
        let mut bmp = vec![0; size as usize];
        bmp[..2].copy_from_slice(b"BM");
        for (offset, value) in [(2, size), (10, 54), (14, 40), (18, width), (22, height)] {
            bmp[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        }
        bmp[26] = 1;
        bmp[28] = 24;
        expected.push(BundleContent::from_image(&bmp).unwrap());
        let item = store
            .record_history(NewHistoryEntry {
                source: None,
                kind: ContentKind::Image,
                mime_types: vec!["image/bmp".into()],
                content_hash: format!("image-{width}"),
                byte_size: size as u64,
                text_content: Some("Private OCR label".into()),
                blob_bytes: Some(bmp),
                image_width: Some(width),
                image_height: Some(height),
            })
            .unwrap();
        if expected.len() == 1 {
            store.toggle_pin(item.id).unwrap();
        }
    }
    let (window, _) = open_test_kopipe_window(cx, CategoryTab::Images);
    interact(cx, window, |w, cx| {
        w.press("shift-down", cx);
        w.press("ctrl-b", cx);
    });
    interact(cx, window, |w, cx| {
        w.input("Screens", cx);
        w.press("ctrl-enter", cx);
        assert!(w.try_find("bundle-inspect").is_some());
        w.press("i", cx);
        let native = w.find("bundle-image-pixels").bounds();
        assert_eq!(native.size, size(px(560.), px(320.)));
        assert!(w.try_find("bundle-confirm").is_none());
        w.press("space", cx);
        let enlarged = w.find("bundle-image-pixels").bounds();
        assert_eq!(enlarged.size, size(px(1120.), px(640.)));
        w.press("right", cx);
        w.press("down", cx);
        let panned = w.find("bundle-image-pixels").bounds();
        assert!(panned.origin.x < enlarged.origin.x && panned.origin.y < enlarged.origin.y);
        w.press("tab", cx);
        assert_eq!(
            w.find("bundle-image-pixels").bounds().size,
            size(px(60.), px(40.))
        );
        w.press("shift-tab", cx);
        assert_eq!(w.find("bundle-image-pixels").bounds().size, native.size);
        w.press("enter", cx);
        w.press("ctrl-shift-enter", cx);
        assert!(w.try_find("bundle-image-back").is_some());
        w.press("escape", cx);
        assert!(w.try_find("bundle-confirm").is_some());
    });
    assert!(store.find_bundles("", false).unwrap().is_empty());
    interact(cx, window, |w, cx| w.press("ctrl-shift-enter", cx));
    let id = store.find_bundles("", false).unwrap()[0].share_id.unwrap();
    let shared = Store::read_shared_bundle(id, 1_000_000).unwrap().unwrap();
    assert_eq!(shared.entries, expected);
    interact(cx, window, |w, cx| {
        w.press("i", cx);
        w.press("ctrl-r", cx);
        w.press("ctrl-shift-enter", cx);
        assert!(w.try_find("bundle-image-back").is_some());
        w.press("escape", cx);
        assert!(w.try_find("bundle-copy").is_some());
        w.click(("bundle-png", 0usize), cx);
        w.click("bundle-image-zoom", cx);
        assert_eq!(
            w.find("bundle-image-pixels").bounds().size,
            size(px(1120.), px(640.))
        );
        w.click("bundle-image-back", cx);
        w.click("bundle-inspect", cx);
        w.click("bundle-image-next", cx);
        assert_eq!(
            w.find("bundle-image-pixels").bounds().size,
            size(px(60.), px(40.))
        );
        w.click("bundle-image-back", cx);
        assert!(w.try_find("bundle-copy").is_some());
    });
    assert!(store.get_shared_bundle(id).unwrap().is_some());
}

#[gpui_kit::test]
fn resident_commands_keep_edits_review_and_inflight_publication(cx: &mut TestAppContext) {
    use super::popup::{ResidentPopup, dispatch};
    use kopipe_ipc::UiCommand;
    use std::time::Instant;

    let env = TempKopipeEnv::new("popup-commands");
    env.seed_sample_store();
    let (window, view) = open_test_kopipe_window(cx, CategoryTab::All);
    let mut active = Some(ResidentPopup::new(window.into(), &view));
    let mut send = |cmd, cx: &mut App| {
        assert!(dispatch(&mut active, cmd, Instant::now(), cx).is_none());
    };

    interact(cx, window, |w, cx| w.press("ctrl-b", cx));
    interact(cx, window, |w, cx| w.input("Keep my work", cx));
    cx.update(|cx| send(UiCommand::Toggle { details: false }, cx));
    interact(cx, window, |w, cx| {
        assert!(w.try_find("bundle-confirm").is_some());
        w.press("escape", cx);
        w.press("ctrl-enter", cx);
    });
    cx.update(|cx| {
        send(UiCommand::Open { tab: "images".into() }, cx);
        send(UiCommand::Close, cx);
        send(UiCommand::Toggle { details: false }, cx);
    });
    interact(cx, window, |w, _| assert!(w.try_find("bundle-confirm").is_some()));
    cx.update_window(window.into(), |_, w, cx| {
        w.press("ctrl-shift-enter", cx);
    }).unwrap();
    cx.update(|cx| send(UiCommand::Close, cx));
    cx.run_until_parked();
    interact(cx, window, |w, cx| {
        assert!(w.try_find("bundle-copy").is_some());
        w.press("escape", cx);
    });
    let store = Store::open_default().unwrap();
    let saved = store.find_bundles("Keep my work", false).unwrap();
    assert_eq!(saved.len(), 1);
    assert!(saved[0].share_id.is_some());
    cx.update(|cx| {
        send(UiCommand::Toggle { details: false }, cx);
        assert!(!cx.windows().contains(&window.into()));
    });
}

#[gpui_kit::test]
fn resident_commands_target_content_and_expire_approvals(cx: &mut TestAppContext) {
    use super::popup::{ResidentPopup, dispatch};
    use kopipe_ipc::UiCommand;
    use std::time::{Duration, Instant};

    let env = TempKopipeEnv::new("popup-approval");
    env.seed_sample_store();
    let (window, view) = open_test_kopipe_window(cx, CategoryTab::All);
    let mut active = Some(ResidentPopup::new(window.into(), &view));
    let mut send = |cmd, cx: &mut App| {
        assert!(dispatch(&mut active, cmd, Instant::now(), cx).is_none());
    };
    let prompt = || UiCommand::PromptSecretApproval {
        request_id: Ulid::new().to_string(),
        secret_id: Ulid::new(),
        secret_label: "test".into(),
        masked_preview: "masked".into(),
        requester: "test".into(),
        reason: None,
    };
    let mut cfg = kopipe_core::KopipeConfig::default();
    cfg.features.romaji_search = false;
    cfg.save().unwrap();
    cx.update(|cx| {
        send(UiCommand::ReloadConfig, cx);
        assert!(!view.read(cx).config.features.romaji_search);
    });
    interact(cx, window, |w, cx| w.press("ctrl-b", cx));
    cx.update(|cx| send(prompt(), cx));
    interact(cx, window, |w, cx| {
        assert!(view.read(cx).pending_approval.is_none());
        assert!(w.try_find("bundle-message").is_some());
        assert!(w.try_find("bundle-save").is_some());
        w.press("escape", cx);
    });
    cx.update(|cx| {
        assert!(view.read(cx).pending_approval.is_none());
        send(prompt(), cx);
        assert!(view.read(cx).pending_approval.is_some());
    });
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_secs(31));
    cx.run_until_parked();
    cx.update(|cx| {
        assert!(view.read(cx).pending_approval.is_none());
        send(UiCommand::Close, cx);
        assert!(!cx.windows().contains(&window.into()));
    });
}

#[gpui_kit::test]
fn shows_the_matching_log_context_and_keeps_the_full_reader_text(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("long-log");
    let log = format!(
        "{}🔧 exit code 7 検索 failed\n{}",
        "🗂 before\n".repeat(800),
        "after\n".repeat(900)
    );
    let store = Store::open_default().unwrap();
    let row = store
        .record_history(NewHistoryEntry {
            source: None,
            kind: ContentKind::Text,
            mime_types: vec!["text/plain".into()],
            text_content: Some(log.clone()),
            content_hash: "long-log".into(),
            byte_size: log.len() as u64,
            blob_bytes: None,
            image_width: None,
            image_height: None,
        })
        .unwrap();
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    cx.update_window(win.into(), |_, window, cx| window.input("kensaku", cx))
        .unwrap();
    cx.run_until_parked();
    cx.update_window(win.into(), |_, window, cx| {
        window.render_frame(cx);
        let state = view.read(cx);
        let item = state.visible_history()[0];
        assert_eq!(item.id, row.id);
        assert!(state.history_row_title(item).contains("検索 failed"));
        let preview = state.text_preview.as_ref().unwrap();
        assert!(preview.text.starts_with("…🔧 exit code 7 検索 failed"));
        assert!(preview.clipped);
        assert_eq!(&preview.text[preview.ranges[0].clone()], "検索");
        assert!(preview.text.chars().count() <= 4002);
        assert_eq!(preview.line_count, log.lines().count());
        assert_eq!(preview.char_count, log.chars().count());
        assert_eq!(state.history_action_text(item.id).unwrap(), log.as_str());
        assert_eq!(item.text_content.as_deref(), Some(log.as_str()));
        window.press("ctrl-r", cx);
        assert_eq!(view.read(cx).reader_view.as_ref().unwrap().text, log);
    })
    .unwrap();
}

#[gpui_kit::test]
fn bundle_reload_disarms_removed_command_until_the_user_selects_a_row(cx: &mut TestAppContext) {
    use super::popup::{ResidentPopup, dispatch};
    let env = TempKopipeEnv::new("bundle-reload-shell");
    env.seed_sample_store();
    let (window, view) = open_test_kopipe_window(cx, CategoryTab::Links);
    let mut active = Some(ResidentPopup::new(window.into(), &view));
    interact(cx, window, |w, cx| {
        view.update(cx, |this, _| {
            this.shell_loaded = true;
            this.shell_history = vec![kopipe_platform::ShellHistoryEntry {
                command: "echo Windows".into(),
                cwd: None,
                shell: "bash".into(),
                timestamp_ms: None,
                frequency: 1,
            }];
        });
        w.press("ctrl-b", cx);
    });
    interact(cx, window, |w, cx| {
        w.input("Keep the draft", cx);
        w.press("tab", cx);
        w.input("Keep the notes", cx);
        w.press("ctrl-k", cx);
        w.input("Windows", cx);
    });
    interact(cx, window, |w, cx| {
        assert!(w.try_find("bundle-choose").is_some());
        w.press("down", cx);
    });

    let mut config = kopipe_core::KopipeConfig::default();
    config.features.shell_history = false;
    config.save().unwrap();
    cx.update(|cx| {
        dispatch(&mut active, kopipe_ipc::UiCommand::ReloadConfig, std::time::Instant::now(), cx);
    });
    cx.run_until_parked();
    interact(cx, window, |w, cx| {
        w.press("enter", cx);
        assert!(w.try_find("bundle-choose").is_none());
        w.press("down", cx);
        assert!(w.try_find("bundle-choose").is_some());
        w.press("enter", cx);
    });
    interact(cx, window, |w, cx| w.press("ctrl-enter", cx));
    config.privacy.secret_patterns.push("Windows".into());
    config.save().unwrap();
    cx.update(|cx| {
        dispatch(&mut active, kopipe_ipc::UiCommand::ReloadConfig, std::time::Instant::now(), cx);
    });
    cx.run_until_parked();
    interact(cx, window, |w, cx| {
        assert!(w.try_find("bundle-secret-warning").is_some());
        assert!(w.try_find("bundle-share-anyway").is_some());
        w.press("ctrl-shift-enter", cx);
        w.press("escape", cx);
        w.press("ctrl-s", cx);
    });
    let store = Store::open_default().unwrap();
    let rows = store.find_bundles("Keep the draft", false).unwrap();
    assert_eq!(rows.len(), 1);
    assert!(rows[0].share_id.is_none());
    assert_eq!(rows[0].tried, "Keep the notes");
    assert_eq!(rows[0].entry_count, 2);
    assert!(store.find_bundles("echo Windows", false).unwrap().is_empty());
    assert_eq!(store.find_bundles("Windows CI", false).unwrap().len(), 1);
}

#[gpui_kit::test]
fn bundle_reload_refilters_open_query_and_cancels_a_pending_add(cx: &mut TestAppContext) {
    use super::popup::{ResidentPopup, dispatch};
    let env = TempKopipeEnv::new("bundle-reload-privacy");
    env.seed_sample_store();
    let (window, view) = open_test_kopipe_window(cx, CategoryTab::Links);
    let mut active = Some(ResidentPopup::new(window.into(), &view));
    let mut reload = |cx: &mut App| {
        dispatch(&mut active, kopipe_ipc::UiCommand::ReloadConfig, std::time::Instant::now(), cx);
    };
    interact(cx, window, |w, cx| w.press("ctrl-b", cx));
    interact(cx, window, |w, cx| {
        w.input("Privacy", cx);
        w.press("ctrl-k", cx);
        w.input("kensaku", cx);
    });
    cx.update_window(window.into(), |_, w, cx| {
        w.render_frame(cx);
        assert!(w.try_find("bundle-choose").is_some());
        w.press("enter", cx);
    }).unwrap();
    let mut cfg = kopipe_core::KopipeConfig::default();
    cfg.privacy.secret_patterns.push("検索".into());
    cfg.save().unwrap();
    cx.update(&mut reload);
    cx.run_until_parked();
    interact(cx, window, |w, cx| {
        assert!(w.try_find("bundle-save").is_none());
        assert!(w.try_find("bundle-choose").is_none());
        w.press("enter", cx);
    });
    std::fs::write(kopipe_core::default_config_path(), "broken = [").unwrap();
    cx.update(&mut reload);
    cx.run_until_parked();
    interact(cx, window, |w, _| assert!(w.try_find("bundle-choose").is_none()));

    cfg.privacy.secret_patterns.clear();
    cfg.privacy.excluded_apps.push("ghostty".into());
    cfg.save().unwrap();
    cx.update(&mut reload);
    cx.run_until_parked();
    interact(cx, window, |w, cx| {
        w.press("down", cx);
        assert!(w.try_find("bundle-choose").is_none());
    });
    cfg.privacy.excluded_apps.pop();
    cfg.save().unwrap();
    cx.update(&mut reload);
    cx.run_until_parked();
    interact(cx, window, |w, cx| {
        w.press("down", cx);
        assert!(w.try_find("bundle-choose").is_some());
        w.press("escape", cx);
        w.press("ctrl-s", cx);
    });
    let store = Store::open_default().unwrap();
    assert_eq!(store.find_bundles("Privacy", false).unwrap()[0].entry_count, 1);
}

#[gpui_kit::test]
fn mixed_bundle_selection_keeps_safe_items_in_selection_order(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("bundle-skipped");
    env.seed_sample_store();
    let (window, view) = open_test_kopipe_window(cx, CategoryTab::All);
    let first = sample_history_item("first safe", ContentKind::Text);
    let second = sample_history_item("second safe", ContentKind::Text);
    let mut excluded = sample_history_item("excluded", ContentKind::Text);
    excluded.source_app = Some("hiddenapp".into());
    let expected = [second.id, first.id];
    interact(cx, window, |w, cx| {
        view.update(cx, |state, cx| {
            state.config.privacy.secret_patterns.push("private-marker".into());
            state.config.privacy.excluded_apps.push("hiddenapp".into());
            state.items = vec![
                first, sample_history_item("private-marker", ContentKind::Text),
                second, excluded, sample_history_item("", ContentKind::Image),
            ];
            for row in [2, 1, 4, 0, 3] {
                state.toggle_row(row, cx);
            }
        });
        w.press("ctrl-b", cx);
    });
    interact(cx, window, |w, cx| {
        assert!(w.try_find("bundle-skipped").is_some());
        w.input("Mixed selection", cx);
        w.press("ctrl-s", cx);
    });
    let store = Store::open_default().unwrap();
    let id = store.find_bundles("Mixed selection", false).unwrap()[0].id;
    let draft = store.open_bundle(id).unwrap().unwrap();
    assert_eq!(draft.entries.iter().map(|e| e.history_id.unwrap()).collect::<Vec<_>>(), expected);
}

#[gpui_kit::test]
fn review_warns_about_notes_and_numbered_items_before_explicit_override(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("bundle-warning");
    env.seed_sample_store();
    let store = Store::open_default().unwrap();
    let (window, view) = open_test_kopipe_window(cx, CategoryTab::Links);
    interact(cx, window, |w, cx| w.press("ctrl-b", cx));
    interact(cx, window, |w, cx| {
        w.input("Task marker", cx);
        w.press("tab", cx);
        w.input("Tried marker", cx);
        w.press("tab", cx);
        w.input("Next marker", cx);
        w.press("ctrl-enter", cx);
        assert!(w.try_find("bundle-confirm").is_some());
        let mut cfg = view.read(cx).config.clone();
        cfg.privacy.secret_patterns = vec!["marker".into(), "github.com".into()];
        cfg.save().unwrap();
        view.update(cx, |state, cx| state.apply_config(cfg, w, cx));
        w.render_frame(cx);
        assert!(w.try_find("bundle-secret-warning").is_some());
        assert!(w.try_find("bundle-confirm").is_none());
        w.press("ctrl-shift-enter", cx);
    });
    assert!(store.find_bundles("", false).unwrap().is_empty());
    interact(cx, window, |w, cx| {
        w.press("escape", cx);
        assert!(w.try_find("bundle-save").is_some());
        w.press("ctrl-enter", cx);
        assert!(w.try_find("bundle-share-anyway").is_some());
        w.press("ctrl-alt-enter", cx);
    });
    let id = store.find_bundles("Task marker", false).unwrap()[0].share_id.unwrap();
    let shared = Store::read_shared_bundle(id, 0).unwrap().unwrap();
    assert_eq!(shared.tried, "Tried marker");
    assert_eq!(shared.next, "Next marker");
    assert_eq!(shared.entries.len(), 1);
}

#[gpui_kit::test]
fn publishing_checks_for_changed_privacy_rules_before_writing(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("bundle-review-policy");
    env.seed_sample_store();
    let (window, view) = open_test_kopipe_window(cx, CategoryTab::Links);
    interact(cx, window, |w, cx| w.press("ctrl-b", cx));
    interact(cx, window, |w, cx| {
        w.input("Private marker", cx);
        w.press("ctrl-enter", cx);
        let mut cfg = view.read(cx).config.clone();
        cfg.privacy.secret_patterns = vec!["marker".into()];
        cfg.save().unwrap();
        w.press("ctrl-shift-enter", cx);
    });
    assert!(Store::open_default().unwrap().find_bundles("", false).unwrap().is_empty());
    interact(cx, window, |w, cx| {
        assert!(w.try_find("bundle-secret-warning").is_some());
        let mut cfg = view.read(cx).config.clone();
        cfg.privacy.secret_detection = false;
        cfg.save().unwrap();
        view.update(cx, |state, cx| state.apply_config(cfg, w, cx));
        w.render_frame(cx);
        assert!(w.try_find("bundle-secret-warning").is_none());
        assert!(w.try_find("bundle-confirm").is_some());
        w.press("ctrl-shift-enter", cx);
    });
    assert!(Store::open_default().unwrap().find_bundles("", false).unwrap()[0].share_id.is_some());
}

#[gpui_kit::test]
fn large_review_waits_for_detection_and_escape_cancels_the_pending_check(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("bundle-large-review");
    env.seed_sample_store();
    let (window, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, window, |w, cx| {
        view.update(cx, |state, cx| {
            state.items = vec![sample_history_item(&"log entry  ".repeat(3200), ContentKind::Text)];
            cx.notify();
        });
        w.press("ctrl-b", cx);
    });
    interact(cx, window, |w, cx| {
        w.input("sk-demo-1234567890abcdef1234567890", cx);
        w.press("ctrl-enter", cx);
        w.press("ctrl-shift-enter", cx);
        w.press("ctrl-alt-enter", cx);
        w.press("escape", cx);
        assert!(w.try_find("bundle-save").is_some());
    });
    interact(cx, window, |w, cx| {
        assert!(w.try_find("bundle-secret-warning").is_none());
        w.press("ctrl-enter", cx);
    });
    interact(cx, window, |w, cx| {
        assert!(w.try_find("bundle-secret-warning").is_some());
        w.press("escape", cx);
    });
    assert!(Store::open_default().unwrap().find_bundles("", false).unwrap().is_empty());
}

#[gpui_kit::test]
fn bundle_keep_adding_retains_filter_skips_added_rows_and_returns_to_last(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("bundle-keep-adding");
    env.seed_sample_store();
    let (window, view) = open_test_kopipe_window(cx, CategoryTab::Shell);
    interact(cx, window, |w, cx| {
        view.update(cx, |state, cx| {
            state.shell_loaded = true;
            state.shell_history = ["needle seed", "needle first", "needle last", "needle wrapped", "unrelated"]
                .into_iter().zip([2000, 3000, 1000, 4000, 500])
                .map(|(command, time)| kopipe_platform::ShellHistoryEntry {
                    shell: "bash".into(), command: command.into(), cwd: None,
                    timestamp_ms: Some(time), frequency: 1,
                }).collect();
            cx.notify();
        });
        w.press("ctrl-b", cx);
    });
    interact(cx, window, |w, cx| {
        w.input("Collect notes", cx);
        w.press("ctrl-k", cx);
        w.input("needle", cx);
    });
    interact(cx, window, |w, cx| {
        w.press("down", cx);
        w.press("shift-enter", cx);
        w.press("shift-enter", cx);
    });
    interact(cx, window, |w, cx| {
        assert!(w.try_find("bundle-add-more").is_some());
        w.press("shift-enter", cx);
    });
    interact(cx, window, |w, cx| w.press("shift-enter", cx));
    interact(cx, window, |w, cx| {
        assert!(w.try_find("bundle-matches-added").is_some());
        w.press("shift-enter", cx);
        w.press("enter", cx);
        w.press("escape", cx);
        w.press("alt-up", cx);
        w.press("ctrl-s", cx);
    });
    let store = Store::open_default().unwrap();
    let rows = store.find_bundles("Collect notes", false).unwrap();
    assert_eq!(rows.len(), 1);
    assert!(rows[0].share_id.is_none());
    let draft = store.open_bundle(rows[0].id).unwrap().unwrap();
    let texts = draft.entries.iter().map(|e| match &e.content {
        kopipe_core::BundleContent::Text { text, .. } => text.as_str(),
        _ => panic!("unexpected image"),
    }).collect::<Vec<_>>();
    assert_eq!(texts, ["needle seed", "needle first", "needle wrapped", "needle last"]);
}

#[gpui_kit::test]
fn bundle_add_more_allows_another_search_then_enter_returns(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("bundle-add-filter");
    env.seed_sample_store();
    let (window, _) = open_test_kopipe_window(cx, CategoryTab::Links);
    interact(cx, window, |w, cx| w.press("ctrl-b", cx));
    interact(cx, window, |w, cx| {
        w.input("More notes", cx);
        w.press("ctrl-k", cx);
        w.input("kensaku", cx);
    });
    interact(cx, window, |w, cx| w.click("bundle-add-more", cx));
    interact(cx, window, |w, cx| {
        assert!(w.try_find("bundle-matches-added").is_some());
        w.press("ctrl-a", cx);
        w.input("Windows", cx);
    });
    interact(cx, window, |w, cx| w.press("enter", cx));
    interact(cx, window, |w, cx| {
        assert!(w.try_find("bundle-save").is_some());
        w.press("ctrl-s", cx);
    });
    let store = Store::open_default().unwrap();
    assert_eq!(store.find_bundles("More notes", false).unwrap()[0].entry_count, 3);
    assert_eq!(store.find_bundles("Windows CI", false).unwrap().len(), 1);
    assert_eq!(store.find_bundles("検索", false).unwrap().len(), 1);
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
mod trash;

#[gpui_kit::test]
fn bundle_immediate_enter_adds_the_new_match_once(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("bundle-immediate-picker");
    env.seed_sample_store();
    let (window, _) = open_test_kopipe_window(cx, CategoryTab::Links);
    interact(cx, window, |w, cx| {
        w.activate_window();
        w.press("ctrl-b", cx);
    });
    interact(cx, window, |w, cx| {
        w.input("Immediate", cx);
        w.press("ctrl-k", cx);
        w.input("kensaku", cx);
        w.press("shift-enter", cx);
    });
    interact(cx, window, |w, cx| {
        assert!(w.try_find("bundle-matches-added").is_some(), "Shift+Enter lost the match");
        w.press("ctrl-a", cx);
        w.input("Windows", cx);
        w.press("enter", cx);
    });
    interact(cx, window, |w, cx| {
        assert!(w.try_find("bundle-save").is_some(), "Enter did not return to the editor");
        w.press("ctrl-s", cx);
    });
    let store = Store::open_default().unwrap();
    assert_eq!(store.find_bundles("Immediate", false).unwrap()[0].entry_count, 3);
    assert_eq!(store.find_bundles("Windows CI", false).unwrap().len(), 1);
    assert_eq!(store.find_bundles("検索", false).unwrap().len(), 1);
}

#[gpui_kit::test]
fn saved_bundle_keyboard_navigation_respects_the_search(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("bundle-navigation");
    let store = Store::open_default().unwrap();
    for name in ["Work A", "Personal", "Work B", "Work C"] {
        store.save_bundle(&kopipe_core::BundleDraft::new(name.into())).unwrap();
    }
    let expected = store.find_bundles("Work", false).unwrap()[1].id;
    let (window, _) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, window, |w, cx| {
        w.press("ctrl-shift-b", cx);
        w.input("Work", cx);
    });
    interact(cx, window, |w, cx| {
        for key in ["ctrl-n", "ctrl-n", "ctrl-p", "enter"] {
            w.press(key, cx);
        }
    });
    interact(cx, window, |w, cx| {
        w.press("tab", cx);
        w.press("tab", cx);
        w.input("Selected", cx);
        w.press("ctrl-s", cx);
    });
    assert_eq!(store.open_bundle(expected).unwrap().unwrap().tried, "Selected");
}

#[gpui_kit::test]
fn bundle_immediate_enter_opens_the_matching_saved_bundle(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("bundle-immediate-library");
    let store = Store::open_default().unwrap();
    store.save_bundle(&kopipe_core::BundleDraft::new("Target".into())).unwrap();
    store.save_bundle(&kopipe_core::BundleDraft::new("Another task".into())).unwrap();
    let (window, _) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, window, |w, _| w.activate_window());
    interact(cx, window, |w, cx| {
        w.press("ctrl-shift-b", cx);
        w.input("Target", cx);
        w.press("enter", cx);
    });
    interact(cx, window, |w, cx| {
        assert!(w.try_find("bundle-save").is_some(), "Enter did not open the matching saved bundle");
        w.press("tab", cx);
        w.press("tab", cx);
        w.input("Opened", cx);
        w.press("ctrl-s", cx);
    });
    assert_eq!(store.find_bundles("Target", false).unwrap()[0].tried, "Opened");
}

#[gpui_kit::test]
fn bundle_immediate_enter_cancels_on_later_input_or_blur(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("bundle-immediate-cancel");
    env.seed_sample_store();
    let (window, _) = open_test_kopipe_window(cx, CategoryTab::Links);
    interact(cx, window, |w, cx| {
        w.activate_window();
        w.press("ctrl-b", cx);
    });
    interact(cx, window, |w, cx| {
        w.input("Cancel", cx);
        w.press("ctrl-k", cx);
    });
    for (query, change) in [
        ("W", "down"), ("Wi", "tab"), ("Win", "left"),
        ("Windo", "edit"), ("Wind", "click"), ("Window", "blur"),
    ] {
        interact(cx, window, |w, cx| {
            w.press("ctrl-a", cx);
            w.input(query, cx);
            w.press("enter", cx);
            match change {
                "edit" => w.input("ws", cx),
                "blur" => w.blur(cx),
                "click" => w.click("input-state", cx),
                key => w.press(key, cx),
            }
        });
        interact(cx, window, |w, cx| {
            assert!(w.try_find("bundle-choose").is_some(), "stale Enter after {change}");
            w.click("input-state", cx);
        });
    }
    interact(cx, window, |w, cx| {
        w.press("ctrl-a", cx);
        w.input("kensaku", cx);
        w.press("shift-enter", cx);
        w.press("escape", cx);
    });
    interact(cx, window, |w, cx| w.press("ctrl-s", cx));
    assert_eq!(Store::open_default().unwrap().find_bundles("Cancel", false).unwrap()[0].entry_count, 1);
}

#[gpui_kit::test]
fn bundle_picker_explains_hidden_sources_even_after_search(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("bundle-hidden");
    env.seed_sample_store();
    let mut cfg = kopipe_core::KopipeConfig::default();
    cfg.privacy.secret_patterns.push("検索".into());
    cfg.save().unwrap();
    let (window, _) = open_test_kopipe_window(cx, CategoryTab::Links);
    interact(cx, window, |w, cx| w.press("ctrl-b", cx));
    interact(cx, window, |w, cx| {
        w.press("ctrl-k", cx);
        w.input("kensaku", cx);
    });
    interact(cx, window, |w, cx| {
        assert!(w.try_find("bundle-choose").is_none());
        assert!(w.try_find("bundle-hidden").is_some(), "missing exclusion hint");
        w.press("ctrl-a", cx);
        w.input("Windows", cx);
    });
    interact(cx, window, |w, _| {
        assert!(w.try_find("bundle-choose").is_some());
        assert!(w.try_find("bundle-hidden").is_some());
    });
}

#[gpui_kit::test]
fn bundle_immediate_enter_waits_for_initial_selection_and_catalog(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("bundle-immediate-catalog");
    env.seed_sample_store();
    let (window, _) = open_test_kopipe_window(cx, CategoryTab::Links);
    interact(cx, window, |w, _| w.activate_window());
    interact(cx, window, |w, cx| {
        w.press("ctrl-b", cx);
        w.press("ctrl-k", cx);
        w.input("kensaku", cx);
        w.press("enter", cx);
    });
    interact(cx, window, |w, cx| {
        assert!(w.try_find("bundle-save").is_some());
        w.press("ctrl-s", cx);
    });
    let rows = Store::open_default().unwrap().find_bundles("検索", false).unwrap();
    assert_eq!(rows.len(), 1, "missing search match after Ctrl+B, Ctrl+K, query, Enter");
    assert_eq!(rows[0].entry_count, 2);
}

#[gpui_kit::test]
fn bundle_immediate_enter_does_not_queue_a_second_add(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("bundle-immediate-repeat");
    env.seed_sample_store();
    let (window, _) = open_test_kopipe_window(cx, CategoryTab::Links);
    interact(cx, window, |w, cx| {
        w.activate_window();
        w.press("ctrl-b", cx);
    });
    interact(cx, window, |w, cx| w.press("ctrl-k", cx));
    // Flush input notifications without letting the background search finish.
    cx.update_window(window.into(), |_, w, cx| w.input("i", cx)).unwrap();
    interact(cx, window, |w, cx| {
        w.press("shift-enter", cx);
        w.press("shift-enter", cx);
    });
    interact(cx, window, |w, cx| {
        assert!(w.try_find("bundle-add-more").is_some());
        w.press("escape", cx);
        w.press("ctrl-s", cx);
    });
    assert_eq!(Store::open_default().unwrap().find_bundles("", false).unwrap()[0].entry_count, 2);
}

#[gpui_kit::test]
fn missing_image_keeps_popup_and_selection_for_retry(cx: &mut TestAppContext) {
    use gpui_kit::Focusable;
    let _env = TempKopipeEnv::new("missing-image");
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, win, |w, cx| {
        view.update(cx, |state, _| {
            state.config.ui.language = "en".into();
            state.items = vec![
                sample_history_item("first", ContentKind::Text),
                sample_history_item("private caption", ContentKind::Image),
            ];
            state.selected_idx = 1;
        });
        w.press("enter", cx);
        let state = view.read(cx);
        assert_eq!(state.toast.as_deref(), Some("Couldn't copy. Try again."));
        assert_eq!(state.selected_idx, 1);
        assert!(state.search_input.focus_handle(cx).is_focused(w));
    });
}

#[gpui_kit::test]
fn failed_copy_keeps_batch_and_inline_draft_focused(cx: &mut TestAppContext) {
    use gpui_kit::Focusable;
    let _env = TempKopipeEnv::new("copy-failed");
    let store = Store::open_default().unwrap();
    record_test_clip(&store, "first");
    record_test_clip(&store, "second");
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, win, |w, cx| {
        view.update(cx, |state, _| state.config.ui.language = "ja".into());
        w.press("shift-down", cx);
        assert_eq!(picked_rows(view.read(cx)), [0, 1]);
        w.press("shift-enter", cx);
        assert_eq!(picked_rows(view.read(cx)), [0, 1]);
        assert_eq!(view.read(cx).toast.as_deref(), Some("コピーできませんでした。もう一度お試しください"));
        w.press("up", cx);
        w.press("ctrl-e", cx);
        let RightPaneMode::InlineTextEdit { editor, .. } = &view.read(cx).right_mode else {
            panic!("missing inline editor")
        };
        let editor = editor.clone();
        editor.update(cx, |state, cx| state.set_value("private draft", w, cx));
        view.update(cx, |state, _| state.toast = None);
        w.press("ctrl-enter", cx);
        assert!(view.read(cx).pending_discard.is_some());
        w.render_frame(cx);
        w.press("ctrl-enter", cx);
        assert_eq!(view.read(cx).toast.as_deref(), Some("コピーできませんでした。もう一度お試しください"));
        assert_eq!(editor.read(cx).value().to_string(), "private draft");
        assert!(editor.focus_handle(cx).is_focused(w));
    });
}

#[gpui_kit::test]
fn saved_edit_survives_failed_paste_without_a_discard_prompt(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("saved-edit");
    let store = Store::open_default().unwrap();
    let id = record_test_clip(&store, "original").id;
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, win, |w, cx| {
        view.update(cx, |state, _| state.config.ui.language = "en".into());
        w.press("ctrl-e", cx);
        let RightPaneMode::InlineTextEdit { editor, .. } = &view.read(cx).right_mode else {
            panic!("missing inline editor")
        };
        editor.clone().update(cx, |state, cx| state.set_value("saved edit", w, cx));
        w.press("ctrl-s", cx);
        assert_eq!(store.get_history_item(id).unwrap().unwrap().text_content.as_deref(), Some("saved edit"));
        assert_eq!(view.read(cx).toast.as_deref(), Some("Saved. Couldn't copy. Try again."));
        w.press("escape", cx);
        assert!(view.read(cx).pending_discard.is_none());
        assert!(matches!(view.read(cx).right_mode, RightPaneMode::Preview));
        assert_eq!(view.read(cx).visible_history()[0].text_content.as_deref(), Some("saved edit"));
    });
}

#[gpui_kit::test]
fn one_key_pins_or_unpins_the_whole_selection(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("batch-pin");
    let store = Store::open_default().unwrap();
    for text in ["first", "second", "third"] {
        store.toggle_pin(record_test_clip(&store, text).id).unwrap();
    }
    let saved = || store.popup_history(10).unwrap().iter().filter(|item| item.pinned).count();
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::Pinned);
    interact(cx, win, |w, cx| {
        w.press("shift-down", cx);
        w.press("ctrl-s", cx);
        assert_eq!(view.read(cx).visible_len(), 1);
        assert_eq!(saved(), 1);
        // The unpinned clips left this tab, and one key still reaches both.
        assert_eq!(view.read(cx).selection().len(), 2);
        w.press("ctrl-s", cx);
        assert_eq!(view.read(cx).visible_len(), 3);
        assert_eq!(saved(), 3);
    });
}

#[gpui_kit::test]
fn batch_after_cancelled_promotion_does_not_select_unrelated_snippets(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("batch-promote");
    let store = Store::open_default().unwrap();
    for text in ["first", "second"] {
        record_test_clip(&store, text);
        store
            .upsert_snippet(None, None, text.into(), format!("unrelated {text}"), None)
            .unwrap();
    }
    let (win, view) = open_test_kopipe_window(cx, CategoryTab::All);
    interact(cx, win, |w, cx| {
        w.press("shift-down", cx);
        let focused = view.read(cx).visible_history()[1].id;
        w.press("ctrl-t", cx);
        assert!(matches!(view.read(cx).right_mode, RightPaneMode::NewSnippetForm { .. }));
        w.click("new-snip-cancel", cx);
        let state = view.read(cx);
        assert!(matches!(state.right_mode, RightPaneMode::Preview));
        assert_eq!(state.category, CategoryTab::All);
        assert_eq!(state.visible_history()[state.selected_idx].id, focused);
        assert_eq!(picked_rows(state), [0, 1]);
        w.press("ctrl-t", cx);
        w.press("ctrl-enter", cx);
        let state = view.read(cx);
        assert_eq!(state.category, CategoryTab::Snippets);
        assert_eq!(state.visible_snippets()[state.selected_idx].body, "second\nfirst");
        assert!(state.picked.is_empty());
    });
}
