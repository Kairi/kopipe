//! Keep one test in this file, because it changes the environment of its process.
#![cfg(target_os = "linux")]

use kopipe_core::{KopipeConfig, PasteStrategy};
use std::fs;

#[test]
fn an_installed_terminal_pastes_with_ctrl_shift_v() {
    let root = std::env::temp_dir().join(format!("kopipe-apps-{}", ulid::Ulid::new()));
    let add = |path: &str, entry: &str| {
        let file = root.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, format!("[Desktop Entry]\nName=App\n{entry}\n")).unwrap();
    };
    add("system/applications/dev.example.Term.desktop", "Categories=System;TerminalEmulator;");
    add("system/applications/browser.desktop", "Comment=Not a TerminalEmulator\nCategories=Network;");
    add("system/outside.desktop", "Categories=TerminalEmulator;");
    // SAFETY: No other test runs in this process.
    unsafe {
        std::env::set_var("XDG_DATA_HOME", root.join("user"));
        std::env::set_var("XDG_DATA_DIRS", root.join("system"));
    }

    let mut config = KopipeConfig::default();
    let key = |config: &KopipeConfig, class: &str| config.effective_paste_strategy(Some(class));
    assert_eq!(key(&config, "dev.example.Term"), PasteStrategy::CtrlShiftV);
    for class in ["browser", "not-installed", "../outside"] {
        assert_eq!(key(&config, class), PasteStrategy::CtrlV, "{class}");
    }

    config.paste.app_paste_overrides.insert("dev.example.Term".into(), PasteStrategy::CtrlV);
    assert_eq!(key(&config, "dev.example.Term"), PasteStrategy::CtrlV, "the user's setting wins");
    config.paste.app_paste_overrides.clear();
    add("user/applications/dev.example.Term.desktop", "Categories=Utility;");
    assert_eq!(key(&config, "dev.example.Term"), PasteStrategy::CtrlV, "the user's own file wins");
    fs::remove_dir_all(&root).unwrap();
}
