use super::*;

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
            view.update(cx, |state, _| state.app.config.ui.language = language.into());
            let fonts = view.read(cx).ui_font_fallbacks();
            let fonts = fonts.fallback_list();
            assert_eq!((fonts[0].as_str(), fonts.last().unwrap().as_str()), (first, EMBEDDED_CJK_FONT_FAMILY));
        }

        let visible_tabs = CategoryTab::visible_tabs_from_config(&view.read(cx).app.config);
        assert!(visible_tabs.len() >= 3);
        assert_eq!(view.read(cx).app.category, CategoryTab::All);
        assert!(view.read(cx).app.items.len() >= 5);

        // Cycle forward through every visible tab and render each one.
        for expected in visible_tabs.iter().skip(1) {
            window.press("tab", cx);
            assert_eq!(view.read(cx).app.category, *expected);
        }

        // Cycle back to the first tab.
        window.press("tab", cx);
        assert_eq!(view.read(cx).app.category, visible_tabs[0]);

        // Direct Ctrl+2 / Ctrl+1 tab shortcuts.
        window.press("ctrl-2", cx);
        assert_eq!(view.read(cx).app.category, visible_tabs[1]);
        window.press("ctrl-1", cx);
        assert_eq!(view.read(cx).app.category, visible_tabs[0]);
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
        assert_eq!(view.read(cx).app.selected_idx, 0);
        window.press("down", cx);
        assert_eq!(view.read(cx).app.selected_idx, 1);
        window.press("up", cx);
        assert_eq!(view.read(cx).app.selected_idx, 0);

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
            assert_eq!(state.app.query, "kurippu");
            assert_eq!(
                kopipe_app::filter_history_indices(&state.app.items, state.app.category, &state.app.query, None, true).len(),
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
        view.update(cx, |state, _| state.app.config.ui.language = "ja".into());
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
        assert_eq!(view.read(cx).app.items[0].text_content.as_deref(), Some("internal-only"));
    })
    .unwrap();
}

#[test]
fn manual_history_edits_recheck_the_current_privacy_policy() {
    use crate::backend::{HistorySaveError, add_history_text};
    let _env = TempKopipeEnv::new("manual-edit");
    let store = Store::open_default().unwrap();
    let original = record_test_clip(&store, "original");
    let id = original.id;
    let update_history_text = |id, text| crate::backend::update_history_text(id, text, &original.content_hash);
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
        view.update(cx, |state, _| state.app.config.ui.language = "en".into());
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
            this.app.items.insert(0, sample_history_item("editable text", ContentKind::Text));
            this.app.selected_idx = 0;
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
        assert_eq!(view.read(cx).app.category, CategoryTab::Snippets);
        window.click("kopipe-search-input", cx);
        window.press("ctrl-a", cx);
        assert!(matches!(
            view.read(cx).right_mode,
            RightPaneMode::NewSnippetForm { .. }
        ));
        window.press("escape", cx);
        assert!(matches!(view.read(cx).right_mode, RightPaneMode::Preview));

        window.press("ctrl-shift-7", cx); // Secrets
        assert_eq!(view.read(cx).app.category, CategoryTab::Secrets);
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
    use crate::linux_popup_kind;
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
        let target = view.read(cx).app.visible_history()[0].id;
        let other = view.read(cx).app.visible_history()[1].id;
        for key in ["ctrl-d", "ctrl-d", "down", "enter", "escape"] {
            window.press(key, cx);
        }
        assert!(view.read(cx).pending_purge.is_none());
        assert_eq!(view.read(cx).app.selected_idx, 0);
        assert_eq!(store.list_trashed_history(10).unwrap().len(), 2);
        assert_eq!(view.read(cx).app.visible_history().len(), 2);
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
        view.update(cx, |this, _| this.app.trashed_items.reverse());
        window.press("ctrl-shift-d", cx);
        assert!(view.read(cx).pending_purge.is_none());
        assert_eq!(view.read(cx).app.visible_history().len(), 1);
        assert_eq!(view.read(cx).app.visible_history()[0].id, other);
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
        assert!(view.read(cx).app.visible_history().is_empty());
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
        view.update(cx, |this, _| this.app.config.ui.language = "ja".into());
        window.render_frame(cx);
        window.press("ctrl-d", cx);
        assert!(store.restore_history_item(trashed).unwrap());
        window.press("ctrl-shift-d", cx);
        assert_eq!(view.read(cx).app.visible_history()[0].id, trashed);
        assert_eq!(view.read(cx).toast.as_deref(), Some("完全削除できませんでした"));
        window.click("trash-restore-btn", cx);
        assert_eq!(view.read(cx).app.visible_history()[0].id, trashed);
        assert_eq!(view.read(cx).toast.as_deref(), Some("復元できませんでした"));
        assert!(store.get_history_item(trashed).unwrap().is_some());

        window.press("ctrl-1", cx);
        assert!(store.soft_delete(active).unwrap());
        window.press("ctrl-d", cx);
        assert_eq!(view.read(cx).app.visible_history()[0].id, active);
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
            this.app.selected_idx = this.app.visible_history().iter().position(|row| row.id == target).unwrap();
            cx.notify();
        });
        window.render_frame(cx);

        // Press Ctrl+D while search input is focused -> moves selected item to Trash.
        window.click("kopipe-search-input", cx);
        assert_eq!(view.read(cx).app.visible_history()[view.read(cx).app.selected_idx].id, target);
        window.press("ctrl-d", cx);

        assert!(!view.read(cx).app.items.iter().any(|item| item.id == target));
        assert_eq!(view.read(cx).app.trashed_items.len(), 1);

        assert_eq!(store.list_trashed_history(1).unwrap()[0].id, target);
        window.press("ctrl-z", cx);
        assert!(store.get_history_item(target).unwrap().is_some());
        assert!(view.read(cx).app.trashed_items.is_empty());
        view.update(cx, |this, cx| {
            this.app.selected_idx = 0;
            cx.notify();
        });
        window.click("history-trash-btn", cx);
        assert_eq!(store.list_trashed_history(1).unwrap()[0].id, target);

        // Jump between the two rows and wrap around from Keyring to History.
        window.press("ctrl-6", cx);
        assert_eq!(view.read(cx).app.category, CategoryTab::Timeline);
        window.press("ctrl-shift-5", cx);
        assert_eq!(view.read(cx).app.category, CategoryTab::Shell);
        window.press("ctrl-shift-6", cx);
        assert_eq!(view.read(cx).app.category, CategoryTab::Colors);
        window.press("ctrl-shift-7", cx);
        assert_eq!(view.read(cx).app.category, CategoryTab::Secrets);
        window.press("tab", cx);
        assert_eq!(view.read(cx).app.category, CategoryTab::All);
        window.press("ctrl-7", cx);
        assert_eq!(view.read(cx).app.category, CategoryTab::Trash);

        // Search inside Trash finds the deleted item.
        window.click("kopipe-search-input", cx);
        window.input("unique-trash", cx);
    })
    .expect("trash & tab switching succeeded");

    cx.run_until_parked();

    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(view.read(cx).app.visible_history().len(), 1);
        // Switching back to All does NOT show the trashed item in search.
        window.press("ctrl-1", cx);
        assert_eq!(view.read(cx).app.category, CategoryTab::All);
        assert_eq!(view.read(cx).app.visible_history().len(), 0);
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
