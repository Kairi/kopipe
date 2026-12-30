use super::*;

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
                this.app.config.ui.language = code.to_string();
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
            this.app.items
                .insert(0, sample_history_item(&long_doc, ContentKind::Text));
            this.app.selected_idx = 0;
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
        let after_page = view.read(cx).reader_view.as_ref().unwrap().current_line;
        assert!((9..=29).contains(&after_page), "expected dynamic page jump, got {after_page}");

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
fn bottom_anchored_popup_keeps_top_to_bottom_layout_and_navigation(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("bottom-anchored-top-to-bottom");
    env.seed_sample_store();

    let (handle, view) = open_test_kopipe_window(cx, CategoryTab::All);
    let bottom_placement = kopipe_core::compute_popup_placement(
        200.0,
        920.0,
        22.0,
        960.0,
        620.0,
        kopipe_core::WorkAreaRect {
            left: 0.0,
            top: 0.0,
            right: 1920.0,
            bottom: 1080.0,
        },
    );
    assert!(bottom_placement.corner.is_bottom());
    view.update(cx, |this, cx| {
        this.placement = Some(bottom_placement);
        cx.notify();
    });

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);

        let len = view.read(cx).app.visible_len();
        assert!(len >= 5);
        assert_eq!(view.read(cx).app.selected_idx, 0);
        // Logical index 0 sits right after child 0 (the selection bar); last item sits at child len.
        assert_eq!(view.read(cx).list_scroll_child_index(0, len), Some(1));
        assert_eq!(view.read(cx).list_scroll_child_index(len - 1, len), Some(len));

        // Even when anchored above a bottom caret, category tabs stay above the list
        // and the newest item stays at the top of the list.
        let list_bounds = view.read(cx).list_scroll.bounds();
        let tabs_bounds = window.find("category-tabs").bounds();
        assert!(
            tabs_bounds.bottom() <= list_bounds.origin.y + px(16.0),
            "expected category tabs ({:?}) above main list ({:?})",
            tabs_bounds,
            list_bounds,
        );
        let item0_bounds = view
            .read(cx)
            .list_scroll
            .bounds_for_item(1)
            .expect("item 0 rendered bounds");
        let oldest_bounds = view
            .read(cx)
            .list_scroll
            .bounds_for_item(len)
            .expect("oldest item rendered bounds");
        assert!(
            item0_bounds.origin.y < oldest_bounds.origin.y,
            "expected newest item ({:?}) rendered above oldest item ({:?})",
            item0_bounds,
            oldest_bounds,
        );

        // Down (SelectNext) moves forward through older items: 0 -> 1 -> 2.
        window.press("down", cx);
        assert_eq!(view.read(cx).app.selected_idx, 1);
        window.press("ctrl-n", cx);
        assert_eq!(view.read(cx).app.selected_idx, 2);

        // Up (SelectPrev) walks back to newest and wraps: 2 -> 1 -> 0 -> len-1.
        window.press("up", cx);
        assert_eq!(view.read(cx).app.selected_idx, 1);
        window.press("ctrl-p", cx);
        assert_eq!(view.read(cx).app.selected_idx, 0);
        window.press("up", cx);
        assert_eq!(view.read(cx).app.selected_idx, len - 1);
        window.press("down", cx);
        assert_eq!(view.read(cx).app.selected_idx, 0);

        // Shift+Down extends multi-selection downward (0 -> 1 -> 2); Shift+Up walks back and clamps at 0.
        window.press("shift-down", cx);
        assert_eq!(view.read(cx).app.selected_idx, 1);
        assert_eq!(picked_rows(view.read(cx)), [0, 1]);
        window.press("shift-down", cx);
        assert_eq!(view.read(cx).app.selected_idx, 2);
        assert_eq!(picked_rows(view.read(cx)), [0, 1, 2]);
        window.press("shift-up", cx);
        assert_eq!(view.read(cx).app.selected_idx, 1);
        window.press("shift-up", cx);
        assert_eq!(view.read(cx).app.selected_idx, 0);
        window.press("shift-up", cx);
        assert_eq!(view.read(cx).app.selected_idx, 0);

        // Alt+V (OneHandCycle) cycles forward 0 -> 1 -> 2.
        window.click("kopipe-search-input", cx);
        window.press("alt-v", cx);
        assert_eq!(view.read(cx).app.selected_idx, 1);
        window.press("alt-v", cx);
        assert_eq!(view.read(cx).app.selected_idx, 2);
        view.update(cx, |this, _| this.app.one_hand_paste_armed = false);

        // Render across visible tabs and Settings without panic.
        let visible_tabs = CategoryTab::visible_tabs_from_config(&view.read(cx).app.config);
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
            this.app.query = "no-such-item-xyz-99999".to_string();
            cx.notify();
        });
        let len = view.read(cx).app.visible_len();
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

        assert_eq!(view.read(cx).app.config.ui.font_size, 17.0);
        assert_eq!(view.read(cx).app.config.ui.width, 1140.0);
        assert_eq!(window.rem_size(), px(17.0));

        let persisted = kopipe_core::KopipeConfig::load().expect("reload saved config");
        assert_eq!(persisted.ui.font_size, 17.0);
        assert_eq!(persisted.ui.width, 1140.0);

        // Command Palette sizing commands update font size & window size immediately.
        view.update(cx, |this, cx| {
            this.execute_palette_command(
                crate::command_palette::PaletteCommandId::AdjustFontSize(1),
                window,
                cx,
            );
            this.execute_palette_command(
                crate::command_palette::PaletteCommandId::SetWindowSize(820, 540),
                window,
                cx,
            );
        });
        window.render_frame(cx);

        assert_eq!(view.read(cx).app.config.ui.font_size, 18.0);
        assert_eq!(window.rem_size(), px(18.0));
        assert_eq!(view.read(cx).app.config.ui.width, 820.0);
        assert_eq!(view.read(cx).app.config.ui.height, 540.0);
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
                this.app.config.ui.language = lang.to_string();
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
            this.app.items.push(old_item);
            this.app.query = "kopipe".to_string();
            cx.notify();
        });
        window.render_frame(cx);

        // Render Timeline with multi-day items and syntax/search highlights.
        window.press("ctrl-6", cx);
        assert_eq!(view.read(cx).app.category, CategoryTab::Timeline);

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
            view.read(cx).app.config.features.auto_paste,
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
            html_content: None,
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
            view.app.items = vec![clip, prompt];
            view.app.shell_loaded = true;
            view.app.shell_history = vec![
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
            view.app.category = CategoryTab::Text;
            let text_items = view.app.visible_history();
            assert_eq!(text_items.len(), 1);
            assert_eq!(text_items[0].text_content.as_deref(), Some("plain clipboard note"));

            // 2. Timeline tab includes Clipboard + Shell, excludes AI prompts
            view.app.category = CategoryTab::Timeline;
            let tl = view.app.visible_timeline();
            assert_eq!(tl.len(), 3);
            assert!(tl.iter().all(|e| !e.text.contains("USER_REQUEST")));
            assert!(tl.iter().any(|e| matches!(e.source, crate::TimelineSource::Shell)));
            assert!(tl.iter().any(|e| matches!(e.source, crate::TimelineSource::Clipboard)));

            // 3. Prompts tab shows cleaned prompt without XML wrapper
            view.app.category = CategoryTab::Prompts;
            let prompts = view.app.visible_history();
            assert_eq!(prompts.len(), 1);
            assert_eq!(kopipe_app::compact_preview(prompts[0]), "Summarize this PR");

            // 4. Shell tab supports directory filtering & search filter guide bar
            view.app.category = CategoryTab::Shell;
            view.search_help_open = true;
            view.set_search_query_text(view.app.query_in_dir(Some("/home/kairi/kopipe")), window, cx);
            let filtered_shell = view.app.visible_shell_history();
            assert_eq!(filtered_shell.len(), 1);
            assert_eq!(filtered_shell[0].command, "cargo test --workspace");

            // 5. Insert date filter token from search guide
            view.set_search_query_text(view.app.query_with_filter("after:24h"), window, cx);
            assert!(view.app.query.contains("after:24h"));
            assert_eq!(view.app.visible_shell_history().len(), 1);

            // 6. Active filter chips & individual removal
            let pills = view.app.active_search_filter_tokens();
            assert!(pills.iter().any(|p| p == "after:24h"));
            view.set_search_query_text(view.app.query_without_filter("after:24h"), window, cx);
            assert!(!view.app.query.contains("after:24h"));

            // 7. Esc clears search query first before closing popup
            view.search_help_open = false;
            assert!(!view.app.query.is_empty());
            view.handle_escape(window, cx);
            assert!(view.app.query.is_empty());

            // 8. Shell active working directory scope filtering
            view.app.active_shell_cwd = Some("/home/kairi/kopipe".to_string());
            view.app.scope = crate::SearchScope::CurrentApp;
            assert_eq!(view.app.visible_shell_history().len(), 1);
            view.app.scope = crate::SearchScope::Global;

            // 9. Prompts role filter (All / Prompts / Responses)
            let response_item = make_item("Here is the PR summary", "agy:response", now - 500);
            view.app.items.push(response_item);
            view.app.category = CategoryTab::Prompts;
            view.app.prompt_role_filter = crate::PromptRoleFilter::All;
            assert_eq!(view.app.visible_history().len(), 2);
            view.app.prompt_role_filter = crate::PromptRoleFilter::Prompts;
            assert_eq!(view.app.visible_history().len(), 1);
            view.app.prompt_role_filter = crate::PromptRoleFilter::Responses;
            assert_eq!(view.app.visible_history().len(), 1);

            // 10. Delete -> Undo (Ctrl+Z) restores item immediately
            view.app.category = CategoryTab::All;
            let count_before = view.app.items.len();
            view.delete_selected(&crate::DeleteSelected, window, cx);
            assert_eq!(view.app.items.len(), count_before - 1);
            assert!(view.undo.is_some());
            view.undo_last_delete(&crate::UndoDelete, window, cx);
            assert_eq!(view.app.items.len(), count_before);

            cx.notify();
        });
    })
    .expect("prompt exclusion, timeline, shell dir filter, and search help test succeeded");

    cx.run_until_parked();
}

#[cfg(target_os = "linux")]
#[gpui_kit::test]
fn settings_record_the_keys_that_open_kopipe_and_write_them_to_hyprland(cx: &mut TestAppContext) {
    use crate::popup::{ResidentPopup, dispatch};
    let env = TempKopipeEnv::new("settings-shortcuts");
    let hypr = env.root.join("config/hypr");
    std::fs::create_dir_all(&hypr).unwrap();
    let file = hypr.join("hyprland.lua");
    let user = "hl.bind(\"SUPER + K\", hl.dsp.exec_cmd(\"mine\"))\n";
    std::fs::write(&file, user).unwrap();
    let (win, view) = open_window_at_size(cx, CategoryTab::All, 1200., 1400.);
    interact(cx, win, |w, cx| {
        view.update(cx, |view, _| view.manages_shortcuts = true);
        for key in ["ctrl-,", "ctrl-8"] {
            w.press(key, cx);
        }
        let keys = |cx: &App| {
            let keys = &view.read(cx).settings_draft.shortcuts;
            (keys.toggle.to_string(), keys.toggle_details.to_string())
        };
        // Keys that are not usable, or that Settings itself knows, never leave the card.
        for key in ["enter", "j", "shift-j", "ctrl-v"] {
            w.press(key, cx);
        }
        assert!(view.read(cx).settings_status.is_some());
        w.press("ctrl-super-1", cx);
        assert_eq!(keys(cx).0, "Super+Ctrl+1");
        w.press("enter", cx);
        w.press("escape", cx);
        assert!(view.read(cx).settings_open);
        assert_eq!(keys(cx).0, "Super+Ctrl+1");

        w.press("down", cx);
        w.press("enter", cx);
        w.press("backspace", cx);
        assert_eq!(keys(cx).1, "");
        w.press("ctrl-s", cx);
        assert_eq!(view.read(cx).app.config.shortcuts, view.read(cx).settings_draft.shortcuts);
    });
    let saved = std::fs::read_to_string(&file).unwrap();
    assert!(saved.starts_with(user) && saved.contains("\"SUPER + CTRL + 1\""), "{saved}");
    assert!(!saved.contains("--details") && !saved.contains("CTRL + V"), "{saved}");

    // The key that opens kopipe now reaches it as a command.
    let mut active = Some(ResidentPopup::new(win.into(), &view));
    interact(cx, win, |w, cx| w.press("enter", cx));
    let cmd = kopipe_ipc::UiCommand::Toggle { details: false };
    cx.update(|cx| assert!(dispatch(&mut active, cmd, std::time::Instant::now(), cx).is_none()));
    interact(cx, win, |w, cx| {
        assert_eq!(view.read(cx).settings_draft.shortcuts.toggle_details.to_string(), "Super+Ctrl+1");
        // Both cannot use one key, and neither can use one of the user's.
        w.press("ctrl-s", cx);
        assert!(view.read(cx).settings_status.as_ref().unwrap().contains("both"));
        w.press("enter", cx);
        w.press("super-k", cx);
        w.press("ctrl-s", cx);
        assert!(view.read(cx).settings_status.as_ref().unwrap().contains("Super+K is already used"));
        assert!(view.read(cx).app.config.shortcuts.toggle_details.is_off());
    });
    assert_eq!(std::fs::read_to_string(&file).unwrap(), saved);
    assert!(kopipe_core::KopipeConfig::load().unwrap().shortcuts.toggle_details.is_off());
}
