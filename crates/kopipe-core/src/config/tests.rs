use super::*;

#[test]
fn resolves_terminal_vs_gui_paste_strategy() {
    let cfg = KopipeConfig::default();
    assert_eq!(
        cfg.resolve_paste_strategy(Some("com.mitchellh.ghostty")),
        PasteStrategy::CtrlShiftV
    );
    assert_eq!(
        cfg.resolve_paste_strategy(Some("Alacritty")),
        PasteStrategy::CtrlShiftV
    );
    assert_eq!(
        cfg.resolve_paste_strategy(Some("firefox")),
        PasteStrategy::CtrlV
    );
}

#[test]
fn detects_excluded_password_managers() {
    let mut cfg = KopipeConfig::default();
    assert!(cfg.is_app_excluded("1Password"));
    assert!(cfg.is_app_excluded("org.keepassxc.KeePassXC"));
    assert!(!cfg.is_app_excluded("firefox"));

    // Blank entries must not match every app.
    cfg.privacy.excluded_apps.push(String::new());
    cfg.privacy.excluded_apps.push("   ".to_string());
    assert!(!cfg.is_app_excluded("firefox"));

    cfg.paste.terminal_apps.push(String::new());
    assert_eq!(
        cfg.resolve_paste_strategy(Some("firefox")),
        PasteStrategy::CtrlV
    );
}

#[test]
fn config_roundtrip_save_load_and_key_get_set() {
    let tmp = std::env::temp_dir().join(format!("kopipe-cfg-{}.toml", ulid::Ulid::new()));
    let mut cfg = KopipeConfig::default();
    assert_eq!(cfg.get_key("features.rich_text").unwrap(), "false");
    cfg.set_key("features.rich_text", "true").unwrap();
    cfg.set_key("features.auto_paste", "false").unwrap();
    cfg.set_key("history.max_history_items", "2500").unwrap();
    cfg.set_key("ui.tabs", "all,snippets,secrets").unwrap();
    cfg.set_key("ui.width", "1260").unwrap();
    cfg.set_key("ui.height", "780").unwrap();
    cfg.set_key("ui.font_size", "18").unwrap();
    cfg.set_key("mcp.secret_access_policy", "deny").unwrap();
    cfg.save_to(&tmp).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(&tmp).unwrap().permissions().mode() & 0o777, 0o600);
    }

    let loaded = KopipeConfig::load_from(&tmp).unwrap();
    assert!(!loaded.features.auto_paste);
    assert!(loaded.features.rich_text);
    assert_eq!(loaded.history.max_history_items, 2500);
    assert_eq!(loaded.ui.tabs, vec!["all", "snippets", "secrets"]);
    assert_eq!(loaded.ui.clamped_width(), 1260.0);
    assert_eq!(loaded.ui.clamped_height(), 780.0);
    assert_eq!(loaded.ui.clamped_font_size(), 18.0);
    assert_eq!(loaded.mcp.secret_access_policy, SecretAccessPolicy::Deny);
    assert_eq!(loaded.get_key("ui.tabs").unwrap(), "all, snippets, secrets");
    assert_eq!(
        loaded.effective_paste_strategy(Some("firefox")),
        PasteStrategy::CopyOnly
    );

    let _ = fs::remove_file(&tmp);
}

#[test]
fn mcp_prompt_settings_default_for_older_files_and_round_trip_by_key() {
    let tmp = std::env::temp_dir().join(format!("kopipe-cfg-prompts-{}.toml", ulid::Ulid::new()));
    fs::write(&tmp, "[mcp]\ndefault_read_only = true\n").unwrap();
    let mut cfg = KopipeConfig::load_from(&tmp).unwrap();
    assert!(cfg.mcp.default_read_only);
    assert_eq!(cfg.get_key("mcp.expose_prompts").unwrap(), "true");
    assert_eq!(cfg.get_key("mcp.prompt_folders").unwrap(), "");

    cfg.set_key("mcp.expose_prompts", "off").unwrap();
    cfg.set_key("mcp.prompt_folders", "Prompts, レビュー").unwrap();
    assert!(cfg.set_key("mcp.expose_prompts", "maybe").is_err());
    cfg.save_to(&tmp).unwrap();
    let mut loaded = KopipeConfig::load_from(&tmp).unwrap();
    assert!(!loaded.mcp.expose_prompts);
    assert_eq!(loaded.mcp.prompt_folders, ["Prompts", "レビュー"]);
    assert_eq!(loaded.get_key("mcp.prompt_folders").unwrap(), "Prompts, レビュー");
    loaded.set_key("mcp.prompt_folders", "").unwrap();
    assert!(loaded.mcp.prompt_folders.is_empty());
    let _ = fs::remove_file(&tmp);
}

#[test]
fn previous_default_tabs_move_to_two_rows_but_custom_lists_are_preserved() {
    let mut cfg = KopipeConfig::default();
    let previous = [
        "all", "pinned", "snippets", "prompts", "later", "timeline", "text", "images",
        "links", "files", "shell", "colors", "secrets", "trash",
    ];
    for with_later in [true, false] {
        cfg.ui.tabs = previous.into_iter().filter(|&t| with_later || t != "later").map(String::from).collect();
        cfg.migrate_legacy_tabs();
        assert_eq!(cfg.ui.tabs, ALL_TAB_IDS);
    }
    cfg.ui.tabs = ALL_TAB_IDS.into_iter().filter(|&t| t != "later").map(String::from).collect();
    let custom = cfg.ui.tabs.clone();
    cfg.migrate_legacy_tabs();
    assert_eq!(cfg.ui.tabs, custom);
    cfg.ui.tabs = vec!["all".into(), "snippets".into()];
    cfg.migrate_legacy_tabs();
    assert_eq!(cfg.ui.tabs, ["all", "snippets"]);
}

#[test]
fn migrates_legacy_default_tab_list_to_include_trash() {
    let tmp = std::env::temp_dir().join(format!("kopipe-cfg-mig-{}.toml", ulid::Ulid::new()));
    fs::write(
        &tmp,
        r#"[ui]
tabs = ["all", "pinned", "snippets", "prompts", "text", "images", "links", "files", "shell", "colors", "secrets"]
"#,
    )
    .unwrap();
    let loaded = KopipeConfig::load_from(&tmp).unwrap();
    assert!(loaded.ui.tabs.iter().any(|t| t == "trash"));
    let _ = fs::remove_file(&tmp);
}

#[test]
fn auto_language_uses_supported_native_preferences_without_locale_env() {
    let lang =
        UiLanguage::detect_with(|_| None, || ["fr-FR", "ja-JP", "en-US"].map(String::from));
    assert_eq!(lang, UiLanguage::Ja);
}

#[test]
fn auto_language_matches_the_whole_native_language_subtag() {
    let lang = UiLanguage::detect_with(|_| None, || ["kok-IN", "zh-Hant-TW"].map(String::from));
    assert_eq!(lang, UiLanguage::Zh);
}

#[test]
fn auto_language_prefers_locale_env_and_skips_native_lookup() {
    let lang = UiLanguage::detect_with(
        |var| match var {
            "LC_MESSAGES" => Some("ko_KR.UTF-8".into()),
            "LANG" => Some("en_US.UTF-8".into()),
            _ => None,
        },
        || -> Vec<String> { panic!("unnecessary native locale lookup") },
    );
    assert_eq!(lang, UiLanguage::Ko);
}

#[test]
fn auto_language_defaults_to_english_without_a_supported_locale() {
    let lang = UiLanguage::detect_with(|_| None, || ["fr-FR".to_string()]);
    assert_eq!(lang, UiLanguage::En);
}

#[test]
fn resolves_ui_language_codes() {
    assert_eq!(UiLanguage::resolve("en"), UiLanguage::En);
    assert_eq!(UiLanguage::resolve("ja"), UiLanguage::Ja);
    assert_eq!(UiLanguage::resolve("ja_JP.UTF-8"), UiLanguage::Ja);
    assert_eq!(UiLanguage::resolve("zh"), UiLanguage::Zh);
    assert_eq!(UiLanguage::resolve("zh_CN"), UiLanguage::Zh);
    assert_eq!(UiLanguage::resolve("ko"), UiLanguage::Ko);
    assert_eq!(UiLanguage::resolve("ko_KR.UTF-8"), UiLanguage::Ko);
}

#[test]
fn onboarding_pending_marker_lifecycle_is_idempotent() {
    let dir = std::env::temp_dir().join(format!("kopipe-onboarding-marker-{}", ulid::Ulid::new()));
    assert!(!is_onboarding_pending_in(&dir));
    // Clearing before marking is a no-op.
    clear_onboarding_pending_in(&dir).unwrap();
    mark_onboarding_pending_in(&dir).unwrap();
    assert!(is_onboarding_pending_in(&dir));
    // Marking twice stays valid.
    mark_onboarding_pending_in(&dir).unwrap();
    assert!(is_onboarding_pending_in(&dir));
    clear_onboarding_pending_in(&dir).unwrap();
    assert!(!is_onboarding_pending_in(&dir));
    clear_onboarding_pending_in(&dir).unwrap();
    #[cfg(unix)]
    {
        let victim = dir.join("victim.txt");
        fs::write(&victim, "keep-me").unwrap();
        std::os::unix::fs::symlink(&victim, onboarding_pending_path_in(&dir)).unwrap();
        assert!(mark_onboarding_pending_in(&dir).is_err());
        assert_eq!(fs::read_to_string(&victim).unwrap(), "keep-me");
    }
    let _ = fs::remove_dir_all(&dir);
}
