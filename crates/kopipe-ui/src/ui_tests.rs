use super::{
    CategoryTab, KopipeWindow, RightPaneMode, SecretApprovalPrompt, bind_kopipe_keys,
    filter_history_items, fit_popup_size_to_display, settings_view::SettingsSection,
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

struct TempKopipeEnv {
    _guard: MutexGuard<'static, ()>,
    root: PathBuf,
    prev_data: Option<std::ffi::OsString>,
    prev_config: Option<std::ffi::OsString>,
    prev_runtime: Option<std::ffi::OsString>,
}

impl TempKopipeEnv {
    fn new(name: &str) -> Self {
        let guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let root = std::env::temp_dir().join(format!("kopipe-ui-test-{name}-{}", Ulid::new()));
        let data_home = root.join("data");
        let config_home = root.join("config");
        let runtime_dir = root.join("runtime");
        std::fs::create_dir_all(&data_home).expect("create temp data dir");
        std::fs::create_dir_all(&config_home).expect("create temp config dir");
        std::fs::create_dir_all(&runtime_dir).expect("create temp runtime dir");

        let prev_data = std::env::var_os("XDG_DATA_HOME");
        let prev_config = std::env::var_os("XDG_CONFIG_HOME");
        let prev_runtime = std::env::var_os("XDG_RUNTIME_DIR");
        // SAFETY: Serialized by ENV_LOCK across all UI tests in this binary.
        unsafe {
            std::env::set_var("XDG_DATA_HOME", &data_home);
            std::env::set_var("XDG_CONFIG_HOME", &config_home);
            std::env::set_var("XDG_RUNTIME_DIR", &runtime_dir);
        }

        Self {
            _guard: guard,
            root,
            prev_data,
            prev_config,
            prev_runtime,
        }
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
            match &self.prev_data {
                Some(v) => std::env::set_var("XDG_DATA_HOME", v),
                None => std::env::remove_var("XDG_DATA_HOME"),
            }
            match &self.prev_config {
                Some(v) => std::env::set_var("XDG_CONFIG_HOME", v),
                None => std::env::remove_var("XDG_CONFIG_HOME"),
            }
            match &self.prev_runtime {
                Some(v) => std::env::set_var("XDG_RUNTIME_DIR", v),
                None => std::env::remove_var("XDG_RUNTIME_DIR"),
            }
        }
        let _ = std::fs::remove_dir_all(&self.root);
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
    cx.update(|cx: &mut App| {
        gpui_kit::init(cx);
        bind_kopipe_keys(cx);
    });

    let mut content = None;
    let window = cx.open_window(size(px(960.), px(620.)), |window, cx: &mut Context<Root>| {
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
    }
}

#[gpui_kit::test]
fn renders_main_window_and_cycles_all_tabs(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("tabs");
    env.seed_sample_store();

    let (handle, view) = open_test_kopipe_window(cx, CategoryTab::All);

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);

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
                filter_history_items(&state.items, state.category, &state.query, None, None).len(),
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
        window.render_frame(cx);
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
        window.render_frame(cx);
        assert!(matches!(
            view.read(cx).right_mode,
            RightPaneMode::NewSnippetForm { .. }
        ));
        window.press("escape", cx);
        assert!(matches!(view.read(cx).right_mode, RightPaneMode::Preview));

        window.press("ctrl-=", cx); // Secrets
        assert_eq!(view.read(cx).category, CategoryTab::Secrets);
        window.click("kopipe-search-input", cx);
        window.press("ctrl-a", cx);
        window.render_frame(cx);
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
}

#[test]
fn clamps_popup_size_to_narrow_display() {
    // On a 1024x768 display (e.g. Windows CI / small laptop), a 1040x680 popup clamps within margins.
    let (w, h) = fit_popup_size_to_display(1040.0, 720.0, Some(size(px(1024.0), px(768.0))));
    assert_eq!(w, 992.0);
    assert_eq!(h, 688.0);

    // On a 1920x1080 display, requested dimensions within bounds are preserved.
    let (w, h) = fit_popup_size_to_display(1040.0, 680.0, Some(size(px(1920.0), px(1080.0))));
    assert_eq!(w, 1040.0);
    assert_eq!(h, 680.0);

    // Without display info, standard config clamps apply.
    let (w, h) = fit_popup_size_to_display(1040.0, 680.0, None);
    assert_eq!(w, 1040.0);
    assert_eq!(h, 680.0);
}

#[gpui_kit::test]
fn ctrl_d_moves_item_to_trash_and_ctrl_0_minus_equals_switch_later_tabs(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("trash-and-tabs");
    env.seed_sample_store();

    let (handle, view) = open_test_kopipe_window(cx, CategoryTab::All);

    cx.update_window(handle.into(), |_, window, cx| {
        view.update(cx, |this, cx| {
            this.items.insert(0, sample_history_item("unique-trash-target", ContentKind::Text));
            this.selected_idx = 0;
            cx.notify();
        });
        window.render_frame(cx);

        // Press Ctrl+D while search input is focused -> moves selected item to Trash.
        window.click("kopipe-search-input", cx);
        window.press("ctrl-d", cx);
        window.render_frame(cx);

        assert!(!view.read(cx).items.iter().any(|i| i.text_content.as_deref() == Some("unique-trash-target")));
        assert_eq!(view.read(cx).trashed_items.len(), 1);

        // Ctrl+0, Ctrl+-, Ctrl+= reach tabs 10, 11, 12 (Shell, Colors, Secrets) and Tab reaches Trash.
        window.press("ctrl-5", cx);
        assert_eq!(view.read(cx).category, CategoryTab::Timeline);
        window.press("ctrl-0", cx);
        assert_eq!(view.read(cx).category, CategoryTab::Shell);
        window.press("ctrl--", cx);
        assert_eq!(view.read(cx).category, CategoryTab::Colors);
        window.press("ctrl-=", cx);
        assert_eq!(view.read(cx).category, CategoryTab::Secrets);
        window.press("tab", cx);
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
        window.render_frame(cx);
        assert_eq!(view.read(cx).category, CategoryTab::All);
        assert_eq!(view.read(cx).visible_history().len(), 0);
    })
    .expect("trash search isolation verified");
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
        window.render_frame(cx);
        assert!(!view.read(cx).keybind_overlay_open);

        // Pressing Ctrl+N while Ctrl is held marks ctrl_used_combo and suppresses the hold overlay.
        view.update(cx, |this, cx| {
            this.ctrl_pressed = true;
            this.ctrl_used_combo = false;
            cx.notify();
        });
        window.press("ctrl-n", cx);
        window.render_frame(cx);
        assert!(view.read(cx).ctrl_used_combo);
        assert!(!view.read(cx).keybind_overlay_open);
    })
    .expect("keybind overlay test succeeded");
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
        window.render_frame(cx);
        assert!(view.read(cx).one_hand_paste_armed);
        assert_eq!(view.read(cx).selected_idx, 1);

        // Reset armed state and test Ctrl+B Agent Context Bundle creation.
        view.update(cx, |this, _| this.one_hand_paste_armed = false);
        window.press("ctrl-b", cx);
        window.render_frame(cx);
        assert!(
            view.read(cx)
                .toast
                .as_deref()
                .is_some_and(|t| t.contains("Bundled"))
        );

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
        window.render_frame(cx);
        assert!(matches!(
            view.read(cx).right_mode,
            RightPaneMode::NewSnippetForm { .. }
        ));
    })
    .expect("agent features UI test succeeded");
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
        window.render_frame(cx);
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
        window.render_frame(cx);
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
        window.render_frame(cx);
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
        window.render_frame(cx);
        assert!(view.read(cx).command_palette.is_none());
        assert!(view.read(cx).reader_view.is_some());

        // Open Command Palette directly from Reader View, then close with Escape.
        window.press("ctrl-shift-p", cx);
        window.render_frame(cx);
        assert!(view.read(cx).command_palette.is_some());
        window.press("escape", cx);
        window.render_frame(cx);
        assert!(view.read(cx).command_palette.is_none());
        assert!(view.read(cx).reader_view.is_some());
    })
    .expect("reader view and command palette test succeeded");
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
        assert_eq!(view.read(cx).list_scroll_child_index(0), Some(len));
        assert_eq!(view.read(cx).list_scroll_child_index(len - 1), Some(1));

        // Rendered layout bounds confirm bottom-to-top reversal on screen:
        // category tabs sit below the main list pane, and item 0 sits below the oldest item.
        let list_bounds = view.read(cx).list_scroll.bounds();
        let tabs_bounds = view.read(cx).tabs_scroll.bounds();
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
        assert!(view.read(cx).multi_selected.contains(&0));
        assert!(view.read(cx).multi_selected.contains(&1));
        window.press("shift-up", cx);
        assert_eq!(view.read(cx).selected_idx, 2);
        assert!(view.read(cx).multi_selected.contains(&2));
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
            window.render_frame(cx);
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
        assert_eq!(view.read(cx).list_scroll_child_index(0), None);
        window.render_frame(cx);
    })
    .expect("bottom-to-top layout test succeeded");

    cx.run_until_parked();
}
