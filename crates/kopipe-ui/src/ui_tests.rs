use super::{
    CategoryTab, EMBEDDED_CJK_FONT_FAMILY, EMBEDDED_FONT_FAMILY, KopipeWindow, RightPaneMode,
    SecretApprovalPrompt, bind_kopipe_keys, configure_system_fonts, filter_history_items,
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
        configure_system_fonts(cx);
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
        assert_eq!(
            view.read(cx).ui_font_fallbacks.fallback_list(),
            &[EMBEDDED_CJK_FONT_FAMILY.to_string()]
        );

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
    cx.run_until_parked();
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
    cx.run_until_parked();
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
    cx.run_until_parked();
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
        window.render_frame(cx);
        assert!(view.read(cx).settings_open);

        view.update(cx, |this, cx| {
            this.set_draft_font_size(17.0, window, cx);
            this.set_draft_window_size(1140.0, 620.0, window, cx);
        });
        window.render_frame(cx);

        assert_eq!(view.read(cx).preview_font_size, 17.0);
        assert_eq!(window.rem_size(), px(17.0));
        assert_eq!(view.read(cx).preview_width, 1140.0);
        assert_eq!(view.read(cx).preview_height, 620.0);

        // Discarding Settings (Ctrl+,) reverts live preview back to saved config.
        window.press("ctrl-,", cx);
        window.render_frame(cx);
        assert!(!view.read(cx).settings_open);
        assert_eq!(view.read(cx).preview_font_size, 16.0);
        assert_eq!(window.rem_size(), px(16.0));
        assert_eq!(view.read(cx).preview_width, 1060.0);
        assert_eq!(view.read(cx).preview_height, 680.0);

        // Re-open Settings, adjust, and Save & Apply.
        window.press("ctrl-,", cx);
        window.render_frame(cx);
        view.update(cx, |this, cx| {
            this.set_draft_font_size(17.0, window, cx);
            this.set_draft_window_size(1140.0, 680.0, window, cx);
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
            ("zh", 18.0f32, 820.0f32, 540.0f32),
            ("ko", 18.0f32, 820.0f32, 540.0f32),
        ] {
            view.update(cx, |this, cx| {
                this.config.ui.language = lang.to_string();
                this.settings_draft.ui.language = lang.to_string();
                this.keybind_overlay_open = true;
                this.keybind_overlay_pinned = true;
                this.set_preview_font_size(font_sz, window, cx);
                this.set_preview_window_size(w, h, window, cx);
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
        window.press("ctrl-5", cx);
        window.render_frame(cx);
        assert_eq!(view.read(cx).category, CategoryTab::Timeline);

        // Open Settings and verify pure keyboard navigation: Tab, Ctrl+3, Down, Enter (toggle), Ctrl+S.
        window.press("ctrl-,", cx);
        window.render_frame(cx);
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
        window.render_frame(cx);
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
        };
        let clip = make_item("plain clipboard note", "ghostty", now);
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
            assert!(view.last_trashed_id.is_some());
            view.undo_last_delete(&super::UndoDelete, window, cx);
            assert_eq!(view.items.len(), count_before);

            cx.notify();
        });
    })
    .expect("prompt exclusion, timeline, shell dir filter, and search help test succeeded");

    cx.run_until_parked();
}
