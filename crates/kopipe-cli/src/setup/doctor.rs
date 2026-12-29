use anyhow::Result;
use kopipe_core::{KopipeConfig, Shortcut, ShortcutSlotStatus, ShortcutsConfig, UiLanguage};
use kopipe_ipc::{
    IpcRequest, IpcResponse, RecorderError, UiCommand, UiResponse, default_socket_path,
    default_ui_socket_path, send_request, send_ui_command,
};
use std::fs;
use std::path::Path;

pub(super) fn has_cmd(bin: &str) -> bool {
    let Some(path_var) = std::env::var_os("PATH") else {
        return false;
    };
    #[cfg(windows)]
    let exts: Vec<String> = std::env::var("PATHEXT")
        .unwrap_or_else(|_| ".EXE;.CMD;.BAT;.COM".to_string())
        .split(';')
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .collect();

    for dir in std::env::split_paths(&path_var) {
        let direct = dir.join(bin);
        if direct.is_file() {
            return true;
        }
        #[cfg(windows)]
        {
            for ext in &exts {
                let with_ext = dir.join(format!("{bin}{ext}"));
                if with_ext.is_file() {
                    return true;
                }
            }
        }
    }
    false
}

#[cfg(target_os = "linux")]
pub(super) fn check_linux_clipboard(show_ready: bool) {
    if !kopipe_platform::is_gui_session_available() {
        println!(
            "[WARN] WAYLAND_DISPLAY is unset. Run Kopipe in a Wayland session with clipboard data control."
        );
    } else if show_ready {
        println!(
            "[ OK ] Wayland display: {}",
            std::env::var("WAYLAND_DISPLAY").unwrap_or_default()
        );
    }
    if !has_cmd("wl-copy") {
        println!("[MISS] wl-copy is missing. Install wl-clipboard to paste from history.");
    } else if show_ready {
        println!("[ OK ] wl-copy      (Wayland clipboard write)");
    }
}

pub fn recorder_hint(error: RecorderError) -> &'static str {
    match error {
        RecorderError::MissingDataControl => {
            "This Wayland session lacks clipboard data control. Use a compositor with ext-data-control-v1 or zwlr-data-control-v1 and restart the kopipe daemon."
        }
        RecorderError::Stopped => {
            "The clipboard watcher stopped. Check your desktop session and restart the kopipe daemon."
        }
    }
}

/// Images are searchable only in the languages whose data is installed.
fn print_ocr_status(language: UiLanguage) {
    let installed = kopipe_platform::ocr_languages(language).unwrap_or_default();
    let has = |name| installed.split('+').any(|other| other == name);
    // The data to install next, and why if the image text is searchable without it.
    let (wanted, optional) = match language {
        UiLanguage::En if !has("eng") => ("eng", None),
        UiLanguage::En if installed == "eng" => {
            ("jpn", Some("jpn, chi_sim, chi_tra or kor for Japanese, Chinese or Korean text in images"))
        }
        UiLanguage::Ja if !has("jpn") => ("jpn", None),
        UiLanguage::Ko if !has("kor") => ("kor", None),
        UiLanguage::Zh if !has("chi_sim") && !has("chi_tra") => ("chi_sim", None),
        UiLanguage::Zh if !has("chi_tra") => ("chi_tra", Some("chi_tra for traditional Chinese")),
        UiLanguage::Zh if !has("chi_sim") => ("chi_sim", Some("chi_sim for simplified Chinese")),
        _ => {
            println!("[ OK ] OCR languages: {installed}");
            return;
        }
    };
    if let Some(optional) = optional {
        println!("[ OK ] OCR languages: {installed} (optional: {optional})");
    } else {
        println!("[WARN] OCR: no {wanted} data for tesseract. Image text in this language can't be searched.");
    }
    if cfg!(target_os = "macos") {
        println!("       brew install tesseract tesseract-lang");
    } else if cfg!(target_os = "windows") {
        println!("       Run the Tesseract installer and select {wanted} under \"Additional language data\".");
    } else {
        println!("       Arch:   sudo pacman -S tesseract-data-{wanted}");
        println!("       Debian: sudo apt install tesseract-ocr-{}", wanted.replace('_', "-"));
        println!("       Fedora: sudo dnf install tesseract-langpack-{wanted}");
    }
    println!("       After that, kopipe reads the saved images again by itself.");
}

fn print_shortcuts_status(keys: &ShortcutsConfig) {
    let shortcuts = kopipe_platform::inspect_global_shortcuts(keys);
    let describe = |key: &Shortcut, slot: &ShortcutSlotStatus| {
        if key.is_off() {
            "off".to_owned()
        } else if let Some(owner) = &slot.conflict {
            format!("{key} (conflict with {owner})")
        } else if slot.bound {
            format!("{key} (bound)")
        } else if shortcuts.manages_shortcuts {
            format!("{key} (unbound)")
        } else {
            format!("{key} (manual)")
        }
    };
    let warning = shortcuts.toggle.conflict.is_some()
        || shortcuts.toggle_details.conflict.is_some()
        || shortcuts.note.is_some();
    println!(
        "[{}] Global shortcuts ({})  toggle={}  details={}{}",
        if warning { "WARN" } else { "INFO" },
        shortcuts.desktop.display_name(),
        describe(&keys.toggle, &shortcuts.toggle),
        describe(&keys.toggle_details, &shortcuts.toggle_details),
        shortcuts.note.as_ref().map(|note| format!("  {note}")).unwrap_or_default()
    );
}

pub fn run_doctor() -> Result<()> {
    println!("kopipe doctor (v{})", env!("CARGO_PKG_VERSION"));
    println!("----------------------------------------");

    // 1. OS & GUI session
    #[cfg(target_os = "linux")]
    {
        check_linux_clipboard(true);
        for (bin, role) in [
            ("hyprctl", "Hyprland active window & auto-paste fallback"),
            ("hyprpicker", "Screen color picker"),
            ("wtype", "Fallback Wayland key synthesis"),
        ] {
            if has_cmd(bin) {
                println!("[ OK ] {bin:<12} ({role})");
            } else {
                println!("[WARN] {bin:<12} ({role}) — optional");
            }
        }
    }

    #[cfg(target_os = "macos")]
    {
        println!("[ OK ] Platform: macOS");
        for (bin, role) in [
            ("pbcopy", "macOS clipboard write"),
            (
                "osascript",
                "Active window & auto-paste (requires Accessibility permission)",
            ),
        ] {
            if has_cmd(bin) {
                println!("[ OK ] {bin:<12} ({role})");
            } else {
                println!("[MISS] {bin:<12} ({role})");
            }
        }
    }

    #[cfg(target_os = "windows")]
    {
        println!("[ OK ] Platform: Windows (native Win32 clipboard, SendInput, and theme sync)");
        for (bin, role) in [
            ("tesseract", "OCR text extraction (`kopipe ocr`)"),
            ("curl", "URL title/description preview metadata"),
        ] {
            if has_cmd(bin) {
                println!("[ OK ] {bin:<12} ({role})");
            } else {
                println!("[WARN] {bin:<12} ({role}) — optional");
            }
        }
    }

    // 2. Config file
    let cfg_path = kopipe_core::default_config_path();
    let effective_cfg = match KopipeConfig::load() {
        Ok(cfg) => {
            let status = if cfg_path.exists() {
                "loaded"
            } else {
                "using defaults (not yet written)"
            };
            println!(
                "[ OK ] Config: {} ({status}, tabs={}, secret_policy={})",
                cfg_path.display(),
                cfg.normalized_tabs().len(),
                cfg.mcp.secret_access_policy.as_str()
            );
            cfg
        }
        Err(err) => {
            println!("[FAIL] Config: {} ({err:#})", cfg_path.display());
            KopipeConfig::default()
        }
    };

    print_shortcuts_status(&effective_cfg.shortcuts);
    print_ocr_status(UiLanguage::resolve(&effective_cfg.ui.language));

    // 3. Data dir, DB & Vault encryption key
    let data_dir = kopipe_core::default_data_dir();
    let db_path = data_dir.join("kopipe.db");
    if db_path.exists() {
        println!("[ OK ] Store: {}", db_path.display());
    } else {
        println!(
            "[WARN] Store: {} (will be created on first run)",
            db_path.display()
        );
    }
    let vault_key_path = kopipe_store::KeyPurpose::Vault.default_file_path();
    let vault_key_backend = kopipe_store::OsKeyring::for_path(&vault_key_path);
    let vault_key_status = kopipe_store::key_store::inspect_key_status(
        kopipe_store::KeyPurpose::Vault,
        effective_cfg.privacy.vault_key_storage,
        &vault_key_path,
        &vault_key_backend,
    );
    for line in format_vault_key_diagnostics(&vault_key_status) {
        println!("{line}");
    }

    // 4. Daemon & Resident UI
    let sock = default_socket_path();
    match send_request(&sock, &IpcRequest::Status) {
        Ok(IpcResponse::Status {
            paused,
            recorder_error,
            history_count,
            pinned_count,
            ..
        }) => {
            println!(
                "[ OK ] Daemon: running (paused={paused}, items={history_count}, pinned={pinned_count})"
            );
            if let Some(error) = recorder_error {
                println!("[FAIL] Recording: {}", recorder_hint(error));
            } else if paused {
                println!("[INFO] Recording paused. Run `kopipe resume` to record new copies.");
            }
        }
        _ => {
            println!("[WARN] Daemon: not running (run `kopipe setup` or `kopipe daemon`)");
        }
    }

    let ui_sock = default_ui_socket_path();
    match send_ui_command(&ui_sock, &UiCommand::Ping) {
        Ok(UiResponse::Pong) => println!("[ OK ] UI server: resident & warm"),
        _ => println!("[WARN] UI server: not warm yet (opens automatically on `kopipe toggle`)"),
    }

    // 5. MCP client registrations
    let home = kopipe_core::user_home_dir().unwrap_or_else(std::env::temp_dir);
    let mut found_mcp = Vec::new();
    for (name, rel) in [
        ("Claude Code", ".claude.json"),
        ("Antigravity", ".gemini/antigravity/mcp_config.json"),
        ("Cursor", ".cursor/mcp.json"),
        ("Codex", ".codex/config.toml"),
    ] {
        let p = home.join(rel);
        if let Ok(raw) = fs::read_to_string(&p)
            && raw.contains("\"kopipe\"")
        {
            found_mcp.push(name);
        } else if let Ok(raw) = fs::read_to_string(&p)
            && raw.contains("mcp_servers.kopipe")
        {
            found_mcp.push(name);
        }
    }
    if found_mcp.is_empty() {
        println!("[INFO] MCP is optional. No registration found.");
    } else {
        println!("[ OK ] MCP registered in: {}", found_mcp.join(", "));
    }
    println!("For shared bundles only, run `kopipe mcp --bundle-only install --target all`.");

    // 6. Tailscale, Sync, and Tailscale HTTP MCP
    let ts_cli = kopipe_platform::find_tailscale_cli();
    let ts_status = kopipe_platform::query_tailscale_status();
    let (pending_events, total_events) = if db_path.exists() {
        kopipe_store::Store::open_default()
            .ok()
            .and_then(|s| Some((s.sync_pending_count().ok()?, s.sync_total_count().ok()?)))
            .map(|(p, t)| (Some(p), Some(t)))
            .unwrap_or((None, None))
    } else {
        (None, None)
    };
    let sync_key_path = crate::sync::default_sync_key_path();
    let sync_key_status = kopipe_store::sync_crypto::sync_key_status(
        effective_cfg.privacy.vault_key_storage,
        &sync_key_path,
    );
    for line in format_tailscale_sync_diagnostics(
        &effective_cfg,
        &ts_status,
        ts_cli.as_deref(),
        &sync_key_status,
        pending_events,
        total_events,
    ) {
        println!("{line}");
    }

    Ok(())
}

fn format_vault_key_diagnostics(status: &kopipe_store::KeyStatus) -> Vec<String> {
    let mut lines = Vec::new();
    let fp = status
        .fingerprint
        .as_deref()
        .map(|f| format!(", fingerprint={f}"))
        .unwrap_or_default();
    if status.conflict {
        lines.push(format!(
            "[FAIL] Vault key: conflict — both OS Keyring and {} hold different keys (keep both copies, verify with `kopipe secret key-status`, and import the active key)",
            status.file_path.display()
        ));
        return lines;
    }
    if status.policy == kopipe_core::VaultKeyStorage::File
        && !status.usable
        && status.keyring_has_key
    {
        lines.push(
            "[WARN] Vault key: policy=file, but a key exists only in OS Keyring (run `kopipe secret migrate-key file` or switch privacy.vault_key_storage to 'auto'/'keyring')"
                .to_string(),
        );
        return lines;
    }
    match (status.policy, status.location, status.keyring_available) {
        (kopipe_core::VaultKeyStorage::Keyring, _, false) => {
            lines.push(
                "[FAIL] Vault key: policy=keyring but OS keyring is unavailable (install/unlock Secret Service or switch privacy.vault_key_storage to 'auto' or 'file')"
                    .to_string(),
            );
        }
        (_, kopipe_store::KeyLocation::OsKeyring, _) => {
            lines.push(format!(
                "[ OK ] Vault key: OS Keyring (policy={}{fp})",
                status.policy.as_str()
            ));
        }
        (_, kopipe_store::KeyLocation::File, false) => {
            lines.push(format!(
                "[ OK ] Vault key: 0600 file fallback ({}, policy={}, OS keyring unavailable{fp})",
                status.file_path.display(),
                status.policy.as_str()
            ));
        }
        (_, kopipe_store::KeyLocation::File, true) => {
            let note = if status.policy == kopipe_core::VaultKeyStorage::Auto {
                " — will auto-migrate to OS Keyring on next Vault access"
            } else {
                ""
            };
            lines.push(format!(
                "[ OK ] Vault key: 0600 file ({}, policy={}{fp}){note}",
                status.file_path.display(),
                status.policy.as_str()
            ));
        }
        (_, kopipe_store::KeyLocation::NotInitialized, kr) => {
            lines.push(format!(
                "[INFO] Vault key: not initialized yet (policy={}, OS keyring={})",
                status.policy.as_str(),
                if kr { "available" } else { "unavailable" }
            ));
        }
    }
    lines
}

fn format_tailscale_sync_diagnostics(
    cfg: &KopipeConfig,
    ts: &kopipe_core::TailscaleStatus,
    cli_path: Option<&Path>,
    sync_key: &kopipe_store::KeyStatus,
    pending_events: Option<u64>,
    total_events: Option<u64>,
) -> Vec<String> {
    let mut lines = Vec::new();
    let needs_ts = cfg.sync.enabled || cfg.mcp.tailscale_enabled;
    let cli_label = cli_path
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| "not found".to_string());

    if ts.online {
        let online_peers = ts.peers.iter().filter(|p| p.online).count();
        let ip = ts.self_ipv4().unwrap_or("unknown");
        lines.push(format!(
            "[ OK ] Tailscale: online ({}, ip={ip}, peers={online_peers}/{}, cli={cli_label})",
            ts.backend_state,
            ts.peers.len()
        ));
    } else if ts.available {
        let level = if needs_ts { "WARN" } else { "INFO" };
        let tail = if needs_ts {
            " — sync / remote MCP will wait until Tailscale is online"
        } else {
            " — optional"
        };
        lines.push(format!(
            "[{level}] Tailscale: offline ({}, cli={cli_label}){tail}",
            ts.backend_state
        ));
    } else if needs_ts {
        lines.push(format!(
            "[WARN] Tailscale: unavailable ({}) — install Tailscale or bind to an explicit IP",
            ts.backend_state
        ));
    } else {
        lines.push(
            "[INFO] Tailscale: not installed (optional for multi-machine sync & remote MCP)"
                .to_string(),
        );
    }

    if !cfg.sync.enabled {
        lines.push(
            "[INFO] Sync: disabled (run `kopipe sync init --hub` or `--client <host>` to enable)"
                .to_string(),
        );
    } else {
        let retention = match (cfg.sync.event_retention_days, cfg.sync.max_sync_events) {
            (0, 0) => "unlimited".to_string(),
            (d, 0) => format!("{d}d"),
            (0, m) => format!("max {m} events"),
            (d, m) => format!("{d}d / max {m} events"),
        };
        match cfg.sync.role {
            kopipe_core::SyncRole::Client if cfg.sync.hub.trim().is_empty() => {
                lines.push(
                    "[WARN] Sync: enabled (role=client) but sync.hub is empty — set sync.hub or run `kopipe sync init --client <host>`"
                        .to_string(),
                );
            }
            kopipe_core::SyncRole::Client => {
                lines.push(format!(
                    "[ OK ] Sync: enabled (protocol={}, role=client, hub={}, port={}, interval={}s, retention={retention}, secrets=excluded)",
                    kopipe_core::SYNC_PROTOCOL_VERSION,
                    cfg.sync.hub,
                    cfg.sync.port,
                    cfg.sync.interval_secs
                ));
            }
            kopipe_core::SyncRole::Hub => {
                let mode = if cfg.sync.relay_only {
                    ", mode=relay-only (encrypted relay; contents & images unreadable)"
                } else {
                    ""
                };
                lines.push(format!(
                    "[ OK ] Sync: enabled (protocol={}, role=hub{mode}, bind={}:{}, retention={retention}, secrets=excluded)",
                    kopipe_core::SYNC_PROTOCOL_VERSION,
                    cfg.sync.bind,
                    cfg.sync.port
                ));
            }
        }
        if cfg.sync.role == kopipe_core::SyncRole::Hub && cfg.sync.relay_only {
            lines.push(
                "[ OK ] Sync E2EE key: not required on encrypted relay-only Hub".to_string(),
            );
        } else if sync_key.conflict {
            lines.push(format!(
                "[FAIL] Sync E2EE key: conflict — OS Keyring and {} hold different keys (do not regenerate; verify key_id on another peer and run `kopipe sync key import --stdin`)",
                sync_key.file_path.display()
            ));
        } else if sync_key.policy == kopipe_core::VaultKeyStorage::File
            && !sync_key.usable
            && sync_key.keyring_has_key
        {
            lines.push(
                "[WARN] Sync E2EE key: policy=file, but a key exists only in OS Keyring (switch policy to 'auto'/'keyring' or export/import into file)"
                    .to_string(),
            );
        } else if sync_key.usable
            && let Some(key_id) = sync_key.fingerprint.as_deref()
        {
            lines.push(format!(
                "[ OK ] Sync E2EE key: configured (key_id={key_id}, location={})",
                sync_key.location.as_str()
            ));
        } else {
            lines.push(
                "[WARN] Sync E2EE key: missing — run `kopipe sync init` or `kopipe sync key import --stdin`"
                    .to_string(),
            );
        }
        if let (Some(pending), Some(total)) = (pending_events, total_events) {
            lines.push(format!(
                "       Sync log: pending={pending}, total={total}"
            ));
        }
        if cfg.sync.auth_token.trim().is_empty() {
            lines.push(
                "[INFO] Sync auth_token: empty (relying on tailnet ACLs; set sync.auth_token for Bearer auth)"
                    .to_string(),
            );
        }
    }

    if !cfg.mcp.tailscale_enabled {
        lines.push(
            "[INFO] Tailscale MCP: disabled (enable with `kopipe config set mcp.tailscale_enabled true`)"
                .to_string(),
        );
    } else {
        let mode = if cfg.mcp.tailscale_bundle_only {
            "bundle_only"
        } else if cfg.mcp.tailscale_read_only || cfg.mcp.default_read_only {
            "read_only"
        } else {
            "read_write"
        };
        let auth = if cfg.mcp.tailscale_auth_token.trim().is_empty() {
            "none"
        } else {
            "bearer"
        };
        lines.push(format!(
            "[ OK ] Tailscale MCP: enabled (bind={}:{}, mode={mode}, auth={auth}, secrets=disabled)",
            cfg.mcp.tailscale_bind, cfg.mcp.tailscale_port
        ));
        if cfg.mcp.tailscale_auth_token.trim().is_empty() {
            lines.push(
                "[WARN] Tailscale MCP: mcp.tailscale_auth_token is empty — set a Bearer token for remote access"
                    .to_string(),
            );
        }
    }

    lines
}


#[cfg(test)]
mod doctor_tests {
    use super::*;
    use kopipe_core::{SyncRole, TailscalePeer, TailscaleStatus, VaultKeyStorage};
    use kopipe_store::{KeyLocation, KeyStatus};
    use std::path::PathBuf;

    fn sample_key_status(
        policy: VaultKeyStorage,
        location: KeyLocation,
        keyring_available: bool,
        fingerprint: Option<&str>,
    ) -> KeyStatus {
        KeyStatus {
            policy,
            location,
            keyring_available,
            keyring_has_key: location == KeyLocation::OsKeyring,
            file_exists: location == KeyLocation::File,
            usable: location != KeyLocation::NotInitialized
                && (policy != VaultKeyStorage::Keyring || keyring_available),
            conflict: false,
            fingerprint: fingerprint.map(str::to_string),
            file_path: PathBuf::from("/tmp/kopipe-test.key"),
        }
    }

    #[test]
    fn vault_key_diagnostics_cover_keyring_file_conflict_and_fail_closed() {
        let ok_kr = format_vault_key_diagnostics(&sample_key_status(
            VaultKeyStorage::Auto,
            KeyLocation::OsKeyring,
            true,
            Some("0123456789abcdef"),
        ));
        assert!(ok_kr[0].starts_with("[ OK ] Vault key: OS Keyring"));

        let fail_kr = format_vault_key_diagnostics(&sample_key_status(
            VaultKeyStorage::Keyring,
            KeyLocation::NotInitialized,
            false,
            None,
        ));
        assert!(fail_kr[0].starts_with("[FAIL] Vault key: policy=keyring"));

        let fallback = format_vault_key_diagnostics(&sample_key_status(
            VaultKeyStorage::Auto,
            KeyLocation::File,
            false,
            Some("fedcba9876543210"),
        ));
        assert!(fallback[0].contains("0600 file fallback"));

        let mut conflict = sample_key_status(
            VaultKeyStorage::Auto,
            KeyLocation::OsKeyring,
            true,
            None,
        );
        conflict.conflict = true;
        conflict.usable = false;
        assert!(format_vault_key_diagnostics(&conflict)[0].starts_with("[FAIL] Vault key: conflict"));

        let file_policy_keyring_only = KeyStatus {
            policy: VaultKeyStorage::File,
            location: KeyLocation::NotInitialized,
            keyring_available: true,
            keyring_has_key: true,
            file_exists: false,
            usable: false,
            conflict: false,
            fingerprint: None,
            file_path: PathBuf::from("/tmp/kopipe-test.key"),
        };
        assert!(
            format_vault_key_diagnostics(&file_policy_keyring_only)[0]
                .starts_with("[WARN] Vault key: policy=file")
        );
    }

    #[test]
    fn doctor_diagnostics_cover_disabled_offline_and_online_sync_and_mcp_states() {
        let missing_key = sample_key_status(
            VaultKeyStorage::Auto,
            KeyLocation::NotInitialized,
            true,
            None,
        );
        let ready_key = sample_key_status(
            VaultKeyStorage::Auto,
            KeyLocation::OsKeyring,
            true,
            Some("a1b2c3d4e5f60708"),
        );

        // 1. Default disabled config without Tailscale emits INFO lines (no WARN/FAIL).
        let cfg = KopipeConfig::default();
        let missing = TailscaleStatus::unavailable("tailscale CLI not found");
        let lines = format_tailscale_sync_diagnostics(&cfg, &missing, None, &missing_key, None, None);
        assert!(lines.iter().any(|l| l.starts_with("[INFO] Tailscale:")));
        assert!(lines.iter().any(|l| l.starts_with("[INFO] Sync: disabled")));
        assert!(lines.iter().any(|l| l.starts_with("[INFO] Tailscale MCP: disabled")));
        assert!(!lines.iter().any(|l| l.starts_with("[WARN]")));

        // 2. Enabled client without hub/key + enabled MCP without token + offline Tailscale emits WARNs.
        let mut enabled_cfg = KopipeConfig::default();
        enabled_cfg.sync.enabled = true;
        enabled_cfg.sync.role = SyncRole::Client;
        enabled_cfg.mcp.tailscale_enabled = true;
        enabled_cfg.mcp.tailscale_read_only = true;
        let offline = TailscaleStatus {
            available: true,
            online: false,
            backend_state: "Stopped".into(),
            self_node: None,
            peers: Vec::new(),
        };
        let warn_lines = format_tailscale_sync_diagnostics(
            &enabled_cfg,
            &offline,
            Some(Path::new("/usr/bin/tailscale")),
            &missing_key,
            Some(3),
            Some(12),
        );
        assert!(warn_lines.iter().any(|l| l.starts_with("[WARN] Tailscale: offline")));
        assert!(warn_lines.iter().any(|l| l.contains("sync.hub is empty")));
        assert!(warn_lines.iter().any(|l| l.starts_with("[WARN] Sync E2EE key: missing")));
        assert!(warn_lines.iter().any(|l| l.contains("pending=3, total=12")));
        assert!(warn_lines.iter().any(|l| l.contains("mode=read_only") && l.contains("secrets=disabled")));
        assert!(warn_lines.iter().any(|l| l.starts_with("[WARN] Tailscale MCP: mcp.tailscale_auth_token is empty")));

        // 3. Fully configured online Hub + Sync Key + bundle-only MCP with Bearer token reports OK.
        let mut hub_cfg = KopipeConfig::default();
        hub_cfg.sync.enabled = true;
        hub_cfg.sync.role = SyncRole::Hub;
        hub_cfg.sync.auth_token = "tok".into();
        hub_cfg.mcp.tailscale_enabled = true;
        hub_cfg.mcp.tailscale_bundle_only = true;
        hub_cfg.mcp.tailscale_auth_token = "mcp-tok".into();
        let online = TailscaleStatus {
            available: true,
            online: true,
            backend_state: "Running".into(),
            self_node: Some(TailscalePeer {
                host_name: "omarchy".into(),
                dns_name: "omarchy.ts.net.".into(),
                tailscale_ips: vec!["100.64.0.1".into()],
                os: "linux".into(),
                online: true,
                active: true,
                is_self: true,
            }),
            peers: vec![TailscalePeer {
                host_name: "omatop".into(),
                dns_name: "omatop.ts.net.".into(),
                tailscale_ips: vec!["100.64.0.2".into()],
                os: "linux".into(),
                online: true,
                active: false,
                is_self: false,
            }],
        };
        let ok_lines = format_tailscale_sync_diagnostics(
            &hub_cfg,
            &online,
            Some(Path::new("/usr/bin/tailscale")),
            &ready_key,
            Some(0),
            Some(42),
        );
        assert!(ok_lines.iter().any(|l| l.starts_with("[ OK ] Tailscale: online") && l.contains("ip=100.64.0.1") && l.contains("peers=1/1")));
        assert!(ok_lines.iter().any(|l| l.starts_with("[ OK ] Sync: enabled (protocol=v2, role=hub")));
        assert!(ok_lines.iter().any(|l| l.starts_with("[ OK ] Sync E2EE key: configured (key_id=a1b2c3d4e5f60708")));
        assert!(ok_lines.iter().any(|l| l.starts_with("[ OK ] Tailscale MCP: enabled") && l.contains("mode=bundle_only") && l.contains("auth=bearer")));
        assert!(!ok_lines.iter().any(|l| l.starts_with("[WARN]")));

        // 4. Relay-only Hub without Sync Key reports encrypted relay OK with zero warnings.
        hub_cfg.sync.relay_only = true;
        let relay_lines = format_tailscale_sync_diagnostics(
            &hub_cfg,
            &online,
            Some(Path::new("/usr/bin/tailscale")),
            &missing_key,
            Some(0),
            Some(10),
        );
        assert!(relay_lines.iter().any(|l| l.contains("mode=relay-only (encrypted relay; contents & images unreadable)")));
        assert!(relay_lines.iter().any(|l| l.starts_with("[ OK ] Sync E2EE key: not required")));
        assert!(!relay_lines.iter().any(|l| l.starts_with("[WARN]")));
    }
}
