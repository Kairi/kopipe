use super::*;
use crate::keybind_help::CTRL_HOLD_HELP_DELAY;
use crate::popup::{ResidentPopup, dispatch};
use gpui_kit::test::TestEventExt;
use kopipe_app::OnboardingStep;
use kopipe_core::{
    DefaultPasteAction, DesktopKind, GlobalShortcutsInspection, KopipeConfig, ShortcutSlotStatus,
    THEME_PRESETS, UiKeyAction, UiKeyChord,
};
use kopipe_ipc::UiCommand;
use std::time::Instant;

#[gpui_kit::test]
fn onboarding_four_step_walkthrough_never_pollutes_store_and_clears_pending_marker(
    cx: &mut TestAppContext,
) {
    let _env = TempKopipeEnv::new("onboarding-walkthrough");
    let store = Store::open_default().unwrap();
    let real_clip = record_test_clip(&store, "real history clip");
    kopipe_core::mark_onboarding_pending().unwrap();
    assert!(kopipe_core::is_onboarding_pending());

    let clipboard_writes_before = kopipe_app::backend::CLIPBOARD_WRITES.get();
    let (window, view) = open_window_at_size(cx, CategoryTab::All, 1100., 960.);
    cx.run_until_parked();
    let mut active = Some(ResidentPopup::new(window.into(), &view));

    // Launch onboarding through the resident OpenWelcome IPC command.
    cx.update(|cx| {
        assert!(dispatch(&mut active, UiCommand::OpenWelcome, Instant::now(), cx).is_none());
    });
    cx.run_until_parked();

    interact(cx, window, |w, cx| {
        assert!(w.try_find("kopipe-onboarding-view").is_some());
        assert_eq!(view.read(cx).onboarding.as_ref().unwrap().step, OnboardingStep::Setup);
        assert!(kopipe_core::is_onboarding_pending());

        // Step 1: live language, theme, and Enter-key default choices persist cleanly.
        w.click(("onboarding-lang", 2usize), cx);
        assert_eq!(view.read(cx).app.config.ui.language, "ja");
        w.click(("onboarding-theme", 1usize), cx);
        assert_eq!(view.read(cx).app.config.theme.preset, THEME_PRESETS[1].0);
        w.click(("onboarding-enter-action", 1usize), cx);
        assert_eq!(
            view.read(cx).app.config.paste.default_action,
            DefaultPasteAction::CopyOnly
        );

        // Popup browsing shortcuts must not mutate real history during onboarding.
        for key in ["ctrl-d", "ctrl-s", "ctrl-r", "ctrl-shift-p"] {
            w.press(key, cx);
        }
        assert!(view.read(cx).onboarding.is_some());
        assert!(view.read(cx).reader_view.is_none());
        assert!(view.read(cx).command_palette.is_none());
        assert_eq!(view.read(cx).app.items.len(), 1);
        assert!(!view.read(cx).app.items[0].pinned);

        w.click("onboarding-next", cx);
        assert_eq!(view.read(cx).onboarding.as_ref().unwrap().step, OnboardingStep::Search);
    });

    // Step 2: Romaji search against Japanese practice clips completes the step.
    interact(cx, window, |w, cx| {
        w.input("kaigi", cx);
    });
    interact(cx, window, |w, cx| {
        let state = view.read(cx).onboarding.as_ref().unwrap();
        assert_eq!(state.search_query, "kaigi");
        assert!(state.search_completed);
        assert!(w.try_find("onboarding-search-done").is_some());
        w.press("enter", cx);
        assert_eq!(view.read(cx).onboarding.as_ref().unwrap().step, OnboardingStep::MultiPaste);
    });

    // Step 3: Multi-select with Ctrl+X (picks 0, advances to 1) + Shift+Down (extends 1..=2)
    // and paste in exact numbered order to the in-window mock draft.
    interact(cx, window, |w, cx| {
        w.press("ctrl-x", cx);
        assert_eq!(view.read(cx).onboarding.as_ref().unwrap().picked_ids, vec![0]);
        w.press("shift-down", cx);
        assert_eq!(view.read(cx).onboarding.as_ref().unwrap().picked_ids, vec![0, 1, 2]);
        w.press("enter", cx);
        let state = view.read(cx).onboarding.as_ref().unwrap();
        assert!(state.multi_paste_completed);
        let pasted = state.pasted_output.as_deref().unwrap_or_default();
        assert_eq!(pasted.lines().count(), 3, "expected 3 pasted lines, got: {pasted:?}");
        assert!(w.try_find("onboarding-multi-done").is_some());

        w.click("onboarding-next", cx);
        assert_eq!(view.read(cx).onboarding.as_ref().unwrap().step, OnboardingStep::Explore);
    });

    // Step 4: Toggle Simple/Detailed preview and verify Ctrl-hold Keyboard Guide.
    interact(cx, window, |w, cx| {
        w.press("space", cx);
        let state = view.read(cx).onboarding.as_ref().unwrap();
        assert!(state.details_preview_open);
        assert!(state.tried_details_preview);
        assert!(w.try_find("onboarding-ready-summary").is_some());
    });

    // Holding Ctrl opens the Keyboard Guide and checks off the Explore goal.
    interact(cx, window, |w, cx| {
        w.change_modifiers(gpui_kit::Modifiers::control(), cx);
    });
    cx.executor()
        .advance_clock(CTRL_HOLD_HELP_DELAY + std::time::Duration::from_millis(50));
    cx.run_until_parked();
    interact(cx, window, |w, cx| {
        assert!(view.read(cx).keybind_overlay_open);
        assert!(view.read(cx).onboarding.as_ref().unwrap().tried_key_guide);
        w.change_modifiers(Default::default(), cx);
        assert!(!view.read(cx).keybind_overlay_open);

        // Pinning the guide via button and pressing Esc closes the guide without exiting onboarding.
        w.click("onboarding-open-keyguide", cx);
        assert!(view.read(cx).keybind_overlay_open);
        w.press("escape", cx);
        assert!(!view.read(cx).keybind_overlay_open);
        assert!(view.read(cx).onboarding.is_some());

        // Enter on Step 4 finishes onboarding and clears the pending marker.
        w.press("enter", cx);
        assert!(view.read(cx).onboarding.is_none());
    });

    assert!(!kopipe_core::is_onboarding_pending());
    // Neither real SQLite history nor the OS clipboard may be touched during the tutorial.
    assert_eq!(kopipe_app::backend::CLIPBOARD_WRITES.get(), clipboard_writes_before);
    assert_eq!(store.history_count().unwrap(), 1);
    let stored = store.get_history_item(real_clip.id).unwrap().unwrap();
    assert_eq!(stored.text_content.as_deref(), Some("real history clip"));
    assert!(!stored.pinned);

    let saved_cfg = KopipeConfig::load().unwrap();
    assert_eq!(saved_cfg.ui.language, "ja");
    assert_eq!(saved_cfg.theme.preset, THEME_PRESETS[1].0);
    assert_eq!(saved_cfg.paste.default_action, DefaultPasteAction::CopyOnly);
}

#[gpui_kit::test]
fn onboarding_skip_relaunch_entry_points_and_desktop_guidance(cx: &mut TestAppContext) {
    let _env = TempKopipeEnv::new("onboarding-relaunch");
    kopipe_core::mark_onboarding_pending().unwrap();

    let (window, view) = open_window_at_size(cx, CategoryTab::All, 1100., 900.);
    cx.run_until_parked();

    // 1. Launch from the empty-history guide button.
    interact(cx, window, |w, cx| {
        assert!(w.try_find("first-tutorial").is_some());
        w.click("first-tutorial", cx);
        assert!(view.read(cx).onboarding.is_some());
    });

    // Inject both an unmanaged desktop (GNOME copyable commands) and a conflict banner.
    interact(cx, window, |w, cx| {
        view.update(cx, |v, cx| {
            v.manages_shortcuts = false;
            v.shortcuts_inspection = GlobalShortcutsInspection {
                desktop: DesktopKind::Gnome,
                manages_shortcuts: false,
                toggle: ShortcutSlotStatus {
                    bound: false,
                    conflict: Some("exec other-app".into()),
                },
                toggle_details: ShortcutSlotStatus::default(),
                toggle_command: "kopipe toggle".into(),
                details_command: "kopipe toggle --details".into(),
                note: None,
            };
            cx.notify();
        });
        w.render_frame(cx);
        assert!(w.try_find("onboarding-copy-toggle-cmd").is_some());
        assert!(w.try_find("onboarding-copy-details-cmd").is_some());
        assert!(w.try_find("onboarding-shortcut-conflict").is_some());

        // Esc skips onboarding immediately and clears onboarding.pending.
        w.press("escape", cx);
        assert!(view.read(cx).onboarding.is_none());
    });
    assert!(!kopipe_core::is_onboarding_pending());

    // 2. Relaunch from Settings -> Tutorial button, then dismiss with Skip button.
    interact(cx, window, |w, cx| {
        w.press("ctrl-,", cx);
        assert!(view.read(cx).settings_open);
        w.click("settings-open-tutorial", cx);
        assert!(!view.read(cx).settings_open);
        assert!(view.read(cx).onboarding.is_some());
        w.click("onboarding-skip", cx);
        assert!(view.read(cx).onboarding.is_none());
    });

    // 3. Relaunch from Command Palette.
    interact(cx, window, |w, cx| {
        w.press("ctrl-shift-p", cx);
        assert!(view.read(cx).command_palette.is_some());
        w.input("interactive tutorial", cx);
        w.press("enter", cx);
        assert!(view.read(cx).command_palette.is_none());
        assert!(view.read(cx).onboarding.is_some());
        w.click("onboarding-open-keybindings", cx);
        assert!(view.read(cx).onboarding.is_none());
        assert!(view.read(cx).settings_open);
        assert_eq!(view.read(cx).settings_section, SettingsSection::Keybindings);
    });
}

#[gpui_kit::test]
fn settings_keybindings_rebind_conflict_reset_and_dynamic_ui_reflection(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("settings-ui-keybindings");
    env.seed_sample_store();
    let (window, view) = open_window_at_size(cx, CategoryTab::All, 1200., 1400.);
    cx.run_until_parked();

    interact(cx, window, |w, cx| {
        w.press("ctrl-,", cx);
        w.press("ctrl-8", cx);
        assert_eq!(view.read(cx).settings_section, SettingsSection::Keybindings);
    });

    // Inject conflict + unmanaged desktop banner and confirm both render cleanly.
    interact(cx, window, |w, cx| {
        view.update(cx, |v, cx| {
            v.manages_shortcuts = false;
            v.shortcuts_inspection = GlobalShortcutsInspection {
                desktop: DesktopKind::Gnome,
                manages_shortcuts: false,
                toggle: ShortcutSlotStatus {
                    bound: false,
                    conflict: Some("exec conflicting-launcher".into()),
                },
                toggle_details: ShortcutSlotStatus::default(),
                toggle_command: "kopipe toggle".into(),
                details_command: "kopipe toggle --details".into(),
                note: None,
            };
            cx.notify();
        });
        w.render_frame(cx);
        assert!(w.try_find("keybindings-desktop-banner").is_some());
        assert!(w.try_find("keybindings-toggle-conflict").is_some());
        assert!(w.try_find("keybindings-copy-toggle-cmd").is_some());

        // Move focus down to EditSelected (index 2 + 4 = 6).
        for _ in 0..6 {
            w.press("down", cx);
        }
        assert_eq!(view.read(cx).settings_focus_idx, 6);

        // Reserved fixed popup key (Ctrl+O) and duplicate customizable key (Ctrl+S) are rejected.
        w.press("enter", cx);
        w.press("ctrl-o", cx);
        assert!(view.read(cx).settings_status.is_some());
        assert_eq!(
            view.read(cx)
                .settings_draft
                .keybindings
                .get(UiKeyAction::EditSelected)
                .to_string(),
            "Ctrl+E"
        );
        w.press("ctrl-s", cx);
        assert!(view.read(cx).settings_status.is_some());
        assert_eq!(
            view.read(cx)
                .settings_draft
                .keybindings
                .get(UiKeyAction::EditSelected)
                .to_string(),
            "Ctrl+E"
        );

        // Assign free key Ctrl+G to EditSelected.
        w.press("ctrl-g", cx);
        assert_eq!(
            view.read(cx)
                .settings_draft
                .keybindings
                .get(UiKeyAction::EditSelected)
                .to_string(),
            "Ctrl+G"
        );

        // Move up 2 rows to TogglePin (index 2 + 2 = 4) and rebind to Ctrl+J.
        w.press("up", cx);
        w.press("up", cx);
        assert_eq!(view.read(cx).settings_focus_idx, 4);
        w.press("enter", cx);
        w.press("ctrl-j", cx);
        assert_eq!(
            view.read(cx)
                .settings_draft
                .keybindings
                .get(UiKeyAction::TogglePin)
                .to_string(),
            "Ctrl+J"
        );

        // Ctrl+S MUST still save Settings even though TogglePin was rebound to Ctrl+J.
        w.press("ctrl-s", cx);
        assert_eq!(
            view.read(cx).app.config.keybindings.get(UiKeyAction::EditSelected).to_string(),
            "Ctrl+G"
        );
        assert_eq!(
            view.read(cx).app.config.keybindings.get(UiKeyAction::TogglePin).to_string(),
            "Ctrl+J"
        );
        w.press("escape", cx);
        assert!(!view.read(cx).settings_open);
    });

    // Verify persistence in config.toml.
    let loaded = KopipeConfig::load().unwrap();
    assert_eq!(loaded.keybindings.get(UiKeyAction::EditSelected).to_string(), "Ctrl+G");
    assert_eq!(loaded.keybindings.get(UiKeyAction::TogglePin).to_string(), "Ctrl+J");

    // Verify runtime behavior + dynamic Keyboard Guide & Command Palette labels.
    interact(cx, window, |w, cx| {
        // Old Ctrl+E must no longer open inline editor.
        w.press("ctrl-e", cx);
        assert!(matches!(view.read(cx).right_mode, RightPaneMode::Preview));

        // New Ctrl+G opens inline editor, and Ctrl+S still saves the edited item!
        w.press("ctrl-g", cx);
        assert!(matches!(view.read(cx).right_mode, RightPaneMode::InlineTextEdit { .. }));
        w.input(" [edited]", cx);
        w.press("ctrl-s", cx);
        assert!(
            view.read(cx)
                .app
                .items
                .iter()
                .any(|item| item.text_content.as_deref().is_some_and(|t| t.contains("[edited]"))),
            "Ctrl+S in InlineTextEdit must still save even when TogglePin is rebound to Ctrl+J"
        );
        w.press("escape", cx);
        assert!(matches!(view.read(cx).right_mode, RightPaneMode::Preview));

        // New Ctrl+J toggles pin on the selected history item.
        let was_pinned = view.read(cx).app.items[0].pinned;
        w.press("ctrl-j", cx);
        assert_ne!(view.read(cx).app.items[0].pinned, was_pinned);

        // Dynamic Keyboard Guide and Command Palette show Ctrl+G and Ctrl+J instead of Ctrl+E / Ctrl+S.
        let state = view.read(cx);
        let help = state.keyboard_help(&state.app.visible_rows(), w, cx);
        let help_keys: Vec<_> = help.rows().map(|(k, _)| k.to_owned()).collect();
        assert!(help_keys.iter().any(|k| k == "Ctrl+G"), "help missing Ctrl+G: {help_keys:?}");
        assert!(help_keys.iter().any(|k| k == "Ctrl+J"), "help missing Ctrl+J: {help_keys:?}");
        assert!(!help_keys.iter().any(|k| k == "Ctrl+E"), "help leaked old Ctrl+E: {help_keys:?}");

        let palette_cmds = state.build_palette_commands();
        assert!(
            palette_cmds
                .iter()
                .any(|c| c.shortcut.as_ref() == "Ctrl+G"),
            "palette missing Ctrl+G"
        );
        assert!(
            palette_cmds
                .iter()
                .any(|c| c.shortcut.as_ref() == "Ctrl+J"),
            "palette missing Ctrl+J"
        );

        // Reset defaults button restores Ctrl+E and Ctrl+S after saving.
        w.press("ctrl-,", cx);
        w.press("ctrl-8", cx);
        w.click("keybindings-reset-defaults", cx);
        w.press("ctrl-s", cx);
        w.press("escape", cx);
        w.press("ctrl-g", cx);
        assert!(matches!(view.read(cx).right_mode, RightPaneMode::Preview));
        w.press("ctrl-e", cx);
        assert!(matches!(view.read(cx).right_mode, RightPaneMode::InlineTextEdit { .. }));
    });
}

#[gpui_kit::test]
fn swapping_two_ui_keybindings_rebinds_both_actions_cleanly(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("swap-ui-keybindings");
    env.seed_sample_store();
    let (window, view) = open_window_at_size(cx, CategoryTab::All, 1100., 800.);
    cx.run_until_parked();

    interact(cx, window, |w, cx| {
        let mut cfg = view.read(cx).app.config.clone();
        cfg.keybindings
            .set(UiKeyAction::EditSelected, "Ctrl+R".parse::<UiKeyChord>().unwrap());
        cfg.keybindings
            .set(UiKeyAction::OpenReader, "Ctrl+E".parse::<UiKeyChord>().unwrap());
        cfg.keybindings.validate().unwrap();
        view.update(cx, |v, cx| v.apply_config(cfg, w, cx));

        // Ctrl+R now triggers inline edit, and Ctrl+E now triggers reader view.
        w.press("ctrl-r", cx);
        assert!(matches!(view.read(cx).right_mode, RightPaneMode::InlineTextEdit { .. }));
        w.press("escape", cx);
        assert!(matches!(view.read(cx).right_mode, RightPaneMode::Preview));

        w.press("ctrl-e", cx);
        assert!(view.read(cx).reader_view.is_some());
        w.press("escape", cx);
        assert!(view.read(cx).reader_view.is_none());
    });
}

#[gpui_kit::test]
fn resident_ui_syncs_cli_keybinding_reset_across_popup_reopen(cx: &mut TestAppContext) {
    let env = TempKopipeEnv::new("resident-keybind-reopen");
    env.seed_sample_store();
    let mut custom = KopipeConfig::default();
    custom.set_key("keybindings.edit_selected", "Ctrl+G").unwrap();
    custom.save().unwrap();

    // Window 1 installs default keys once + applies Ctrl+G from config.toml.
    let (win1, view1) = open_window_at_size(cx, CategoryTab::All, 1100., 800.);
    cx.run_until_parked();
    interact(cx, win1, |w, cx| {
        w.press("ctrl-g", cx);
        assert!(matches!(view1.read(cx).right_mode, RightPaneMode::InlineTextEdit { .. }));
        w.press("escape", cx);
        w.remove_window();
    });

    // CLI resets edit_selected back to Ctrl+E while no popup window is open.
    KopipeConfig::default().save().unwrap();

    // Window 2 opens in the SAME GPUI App WITHOUT re-calling bind_kopipe_keys.
    let mut view2_slot = None;
    let win2 = cx.open_window(size(px(1100.), px(800.)), |window, cx: &mut Context<Root>| {
        let view = cx.new(|cx| {
            KopipeWindow::new(
                ThemePalette::default_dark(),
                None,
                CategoryTab::All,
                true,
                window,
                cx,
            )
        });
        view2_slot = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view2 = view2_slot.unwrap();
    view2.update(cx, |state, _| {
        state.simple = false;
        state.fitted_size = state.view_size();
    });
    cx.run_until_parked();

    interact(cx, win2, |w, cx| {
        // Stale Ctrl+G must no longer open the inline editor; restored Ctrl+E must work.
        w.press("ctrl-g", cx);
        assert!(matches!(view2.read(cx).right_mode, RightPaneMode::Preview));
        w.press("ctrl-e", cx);
        assert!(matches!(view2.read(cx).right_mode, RightPaneMode::InlineTextEdit { .. }));
    });
}

#[gpui_kit::test]
fn save_form_protects_ctrl_s_when_pin_moves_and_open_settings_uses_ctrl_s(
    cx: &mut TestAppContext,
) {
    let env = TempKopipeEnv::new("save-form-ctrl-s");
    env.seed_sample_store();
    let (window, view) = open_window_at_size(cx, CategoryTab::All, 1200., 900.);
    cx.run_until_parked();

    interact(cx, window, |w, cx| {
        let mut cfg = view.read(cx).app.config.clone();
        cfg.keybindings
            .set(UiKeyAction::TogglePin, "F9".parse::<UiKeyChord>().unwrap());
        cfg.keybindings
            .set(UiKeyAction::OpenSettings, "Ctrl+S".parse::<UiKeyChord>().unwrap());
        cfg.keybindings
            .set(UiKeyAction::OpenCommandPalette, "Ctrl+Shift+K".parse::<UiKeyChord>().unwrap());
        cfg.keybindings.validate().unwrap();
        cfg.save().unwrap();
        view.update(cx, |v, cx| v.apply_config(cfg, w, cx));

        // Open Settings via rebound Ctrl+S, edit a draft setting, focus Settings search, press Ctrl+S.
        w.press("ctrl-s", cx);
        assert!(view.read(cx).settings_open);
        view.update(cx, |v, cx| {
            v.settings_draft.ui.compact_mode = true;
            cx.notify();
        });
        w.press("/", cx);
        w.press("ctrl-s", cx);
        // Ctrl+S MUST save Settings instead of toggling Settings closed and discarding the draft.
        assert!(view.read(cx).settings_open);
        assert!(view.read(cx).app.config.ui.compact_mode);
        // First Esc leaves Settings search input; second Esc closes Settings.
        w.press("escape", cx);
        w.press("escape", cx);
        assert!(!view.read(cx).settings_open);

        // In InlineTextEdit, rebound TogglePin (F9) must NOT save/paste the editor.
        let writes_before = kopipe_app::backend::CLIPBOARD_WRITES.get();
        w.press("ctrl-e", cx);
        assert!(matches!(view.read(cx).right_mode, RightPaneMode::InlineTextEdit { .. }));
        w.press("f9", cx);
        assert_eq!(kopipe_app::backend::CLIPBOARD_WRITES.get(), writes_before);
        w.press("escape", cx);

        // Reader Keyboard Guide reflects rebound Command Palette key (Ctrl+Shift+K, not Ctrl+Shift+P).
        w.press("ctrl-r", cx);
        assert!(view.read(cx).reader_view.is_some());
        let state = view.read(cx);
        let help = state.keyboard_help(&state.app.visible_rows(), w, cx);
        let keys: Vec<_> = help.rows().map(|(k, _)| k.to_owned()).collect();
        assert!(keys.iter().any(|k| k == "Ctrl+Shift+K"), "reader help missing Ctrl+Shift+K: {keys:?}");
        assert!(!keys.iter().any(|k| k == "Ctrl+Shift+P"), "reader help leaked Ctrl+Shift+P: {keys:?}");
    });
}

#[gpui_kit::test]
fn onboarding_blocks_bin_restore_restores_settings_preview_and_supports_keyboard_setup(
    cx: &mut TestAppContext,
) {
    let _env = TempKopipeEnv::new("onboarding-hardening");
    let store = Store::open_default().unwrap();
    let clip = record_test_clip(&store, "trashed clip");
    store.soft_delete(clip.id).unwrap();
    assert_eq!(store.history_count().unwrap(), 0);
    kopipe_core::mark_onboarding_pending().unwrap();

    let (window, view) = open_window_at_size(cx, CategoryTab::Trash, 1100., 900.);
    cx.run_until_parked();

    interact(cx, window, |w, cx| {
        // Open Settings, tweak font preview without saving, then click Tutorial.
        w.press("ctrl-,", cx);
        assert!(view.read(cx).settings_open);
        view.update(cx, |v, cx| v.set_draft_font_size(21.0, w, cx));
        assert!((view.read(cx).preview_font_size - 21.0).abs() < 0.1);
        w.click("settings-open-tutorial", cx);
        assert!(!view.read(cx).settings_open);
        assert!(view.read(cx).onboarding.is_some());
        // Unsaved preview font size must have reverted to the saved 16px default.
        assert!((view.read(cx).preview_font_size - 16.0).abs() < 0.1);

        // Ctrl+Enter while onboarding is open over Bin must NOT restore the trashed clip!
        w.press("ctrl-enter", cx);
        assert_eq!(store.history_count().unwrap(), 0);

        // Operate Step 1 entirely with the keyboard: Right changes language, Tab moves to Theme, Right changes theme.
        let initial_lang = view.read(cx).app.config.ui.language.clone();
        w.press("right", cx);
        assert_ne!(view.read(cx).app.config.ui.language, initial_lang);
        let initial_theme = view.read(cx).app.config.theme.preset.clone();
        w.press("tab", cx);
        w.press("right", cx);
        assert_ne!(view.read(cx).app.config.theme.preset, initial_theme);

        // Enter advances to Step 2; Alt+Left returns to Step 1.
        w.press("enter", cx);
        assert_eq!(view.read(cx).onboarding.as_ref().unwrap().step, OnboardingStep::Search);
        w.press("alt-left", cx);
        assert_eq!(view.read(cx).onboarding.as_ref().unwrap().step, OnboardingStep::Setup);

        // Jump to Step 4 while launch shortcut is unbound: honest banner must show copy command, not a bound key pill.
        w.click(("onboarding-step-pill", 3usize), cx);
        assert_eq!(view.read(cx).onboarding.as_ref().unwrap().step, OnboardingStep::Explore);
        assert!(w.try_find("onboarding-ready-key-pill").is_none());
        assert!(w.try_find("onboarding-ready-copy-cmd").is_some());
        assert!(w.try_find("onboarding-back-to-setup").is_some());

        // Leaving onboarding via Ctrl+, must clear onboarding.pending too!
        w.press("ctrl-,", cx);
        assert!(view.read(cx).onboarding.is_none());
        assert!(view.read(cx).settings_open);
    });
    assert!(!kopipe_core::is_onboarding_pending());
}
