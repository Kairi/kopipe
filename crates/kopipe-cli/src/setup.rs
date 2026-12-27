use anyhow::{Context, Result};
use kopipe_core::{KopipeConfig, UiLanguage};
use kopipe_ipc::{
    IpcRequest, IpcResponse, RecorderError, UiCommand, UiResponse, default_socket_path, default_ui_socket_path,
    send_request, send_ui_command,
};
use std::fs;
use std::path::Path;
use std::process::Command;

fn has_cmd(bin: &str) -> bool {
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
fn check_linux_clipboard(show_ready: bool) {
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

    print_ocr_status(UiLanguage::resolve(&effective_cfg.ui.language));

    // 3. Data dir & DB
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
    for line in format_tailscale_sync_diagnostics(
        &effective_cfg,
        &ts_status,
        ts_cli.as_deref(),
        pending_events,
        total_events,
    ) {
        println!("{line}");
    }

    Ok(())
}

fn format_tailscale_sync_diagnostics(
    cfg: &KopipeConfig,
    ts: &kopipe_core::TailscaleStatus,
    cli_path: Option<&Path>,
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
                    "[ OK ] Sync: enabled (role=client, hub={}, port={}, interval={}s, retention={retention}, secrets=excluded)",
                    cfg.sync.hub, cfg.sync.port, cfg.sync.interval_secs
                ));
            }
            kopipe_core::SyncRole::Hub => {
                lines.push(format!(
                    "[ OK ] Sync: enabled (role=hub, bind={}:{}, retention={retention}, secrets=excluded)",
                    cfg.sync.bind, cfg.sync.port
                ));
            }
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

mod launcher;

pub fn run_setup(install_mcp: bool, no_service: bool, no_bindings: bool) -> Result<()> {
    let exe = std::env::current_exe().context("resolve current kopipe binary path")?;
    let home = kopipe_core::user_home_dir().unwrap_or_else(std::env::temp_dir);

    // 1. Ensure config.toml exists
    let cfg_path = kopipe_core::default_config_path();
    if !cfg_path.exists() {
        KopipeConfig::default().save()?;
        println!("==> Created default config at {}", cfg_path.display());
    } else {
        println!("==> Keeping existing config at {}", cfg_path.display());
    }

    // 2. Install shell completions
    install_completions(&exe, &home);

    // 3. Background service (systemd on Linux, LaunchAgent on macOS, Registry Run on Windows)
    if !no_service {
        #[cfg(target_os = "linux")]
        install_linux_systemd_service(&exe, &home)?;

        #[cfg(target_os = "macos")]
        install_macos_launch_agent(&exe, &home)?;

        #[cfg(target_os = "windows")]
        install_windows_autostart(&exe)?;
    }

    // 4. Hyprland keybindings (Linux)
    #[cfg(target_os = "linux")]
    if !no_bindings {
        hyprland::install_hyprland_bindings(&home, &exe)?;
    }
    #[cfg(not(target_os = "linux"))]
    let _ = no_bindings;

    // 5. Optional MCP auto-registration
    if install_mcp {
        let options = crate::mcp::McpOptions::default().with_defaults()?;
        crate::mcp::install_mcp_config("all", options)?;
    }

    #[cfg(target_os = "linux")]
    check_linux_clipboard(false);
    match launcher::install(&exe, &home) {
        Ok(()) => println!("==> Open Kopipe from your application menu or Spotlight."),
        Err(err) => println!("[WARN] {err:#}. Run \"{}\" toggle instead.", exe.display()),
    }
    let mut status = send_request(&default_socket_path(), &IpcRequest::Status);
    if !no_service {
        for _ in 0..8 {
            if status.is_ok() { break; }
            std::thread::sleep(std::time::Duration::from_millis(100));
            status = send_request(&default_socket_path(), &IpcRequest::Status);
        }
    }
    match status {
        Ok(IpcResponse::Status { recorder_error: Some(err), .. }) => println!("[WARN] {}", recorder_hint(err)),
        Ok(IpcResponse::Status { paused: true, .. }) => println!("Recording paused. Run kopipe resume when ready."),
        Ok(IpcResponse::Status { .. }) => println!("==> Recording is on."),
        _ => println!("[WARN] Recorder offline. Start kopipe daemon in a terminal. Run kopipe doctor for details."),
    }
    println!("==> Try your first paste");
    println!("    1. Copy two different lines, one at a time.");
    println!("    2. Open Kopipe and search for a word from the first line.");
    println!("    3. Press Shift+Enter to copy it, then paste in your editor.");
    println!("    With a shortcut bound to kopipe toggle, press Enter to paste directly.");
    Ok(())
}

fn install_completions(exe: &Path, home: &Path) {
    #[cfg(target_os = "windows")]
    {
        let dest = kopipe_core::default_data_dir()
            .join("completions")
            .join("kopipe.ps1");
        if let Some(parent) = dest.parent()
            && fs::create_dir_all(parent).is_ok()
            && let Ok(out) = Command::new(exe)
                .args(["completion", "powershell"])
                .output()
            && out.status.success()
        {
            let _ = fs::write(&dest, out.stdout);
            println!(
                "==> Installed PowerShell completion script: {} (dot-source in $PROFILE)",
                dest.display()
            );
        }
        let _ = home;
    }

    #[cfg(not(target_os = "windows"))]
    {
        let data_dir = std::env::var("XDG_DATA_HOME")
            .ok()
            .filter(|s| !s.is_empty())
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| home.join(".local/share"));

        let targets = [
            ("bash", data_dir.join("bash-completion/completions/kopipe")),
            ("zsh", data_dir.join("zsh/site-functions/_kopipe")),
            (
                "fish",
                data_dir.join("fish/vendor_completions.d/kopipe.fish"),
            ),
        ];

        for (shell, dest) in targets {
            if let Some(parent) = dest.parent()
                && fs::create_dir_all(parent).is_ok()
                && let Ok(out) = Command::new(exe).args(["completion", shell]).output()
                && out.status.success()
            {
                let _ = fs::write(&dest, out.stdout);
            }
        }
        println!("==> Installed shell completions (bash, zsh, fish)");
    }
}

#[cfg(target_os = "windows")]
fn install_windows_autostart(exe: &Path) -> Result<()> {
    use std::os::windows::process::CommandExt;

    let cmd_value = format!("\"{}\" daemon", exe.display());
    let status = Command::new("reg")
        .args([
            "add",
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
            "/v",
            "kopipe",
            "/t",
            "REG_SZ",
            "/d",
            &cmd_value,
            "/f",
        ])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .creation_flags(0x0800_0000)
        .status()
        .context("register kopipe in Windows startup registry")?;
    if status.success() {
        println!("==> Registered Windows login auto-start (HKCU\\...\\Run\\kopipe)");
    } else {
        println!("==> Warning: could not update Windows startup registry key");
    }

    // Start the background daemon immediately if not already running.
    if send_request(&default_socket_path(), &IpcRequest::Ping).is_err() {
        let started = Command::new(exe)
            .arg("daemon")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .creation_flags(0x0800_0000)
            .spawn();
        match started {
            Ok(_) => println!("==> Started kopipe daemon in background"),
            Err(err) => println!("[WARN] Could not start kopipe daemon: {err}"),
        }
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn install_linux_systemd_service(exe: &Path, home: &Path) -> Result<()> {
    let systemd_dir = home.join(".config/systemd/user");
    fs::create_dir_all(&systemd_dir)?;
    let unit_path = systemd_dir.join("kopipe.service");
    let unit = format!(
        r#"[Unit]
Description=kopipe Agentic Clipboard Manager Daemon
PartOf=graphical-session.target
After=graphical-session.target

[Service]
Type=simple
ExecStart={} daemon
Restart=on-failure
RestartSec=2

[Install]
WantedBy=graphical-session.target
"#,
        exe.display()
    );
    fs::write(&unit_path, unit)?;
    println!("==> Wrote systemd service file: {}", unit_path.display());

    if has_cmd("systemctl") {
        let reload = Command::new("systemctl")
            .args(["--user", "daemon-reload"])
            .status();
        let enable = Command::new("systemctl")
            .args(["--user", "enable", "kopipe.service"])
            .status();
        let restart = Command::new("systemctl")
            .args(["--user", "restart", "kopipe.service"])
            .status();
        if [reload, enable, restart]
            .into_iter()
            .all(|result| result.is_ok_and(|s| s.success()))
        {
            println!("==> Enabled & started kopipe.service");
        } else {
            println!(
                "[WARN] Service setup incomplete. Check `systemctl --user status kopipe.service`."
            );
        }
    } else {
        println!("[WARN] systemctl is unavailable. Start the daemon manually.");
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn install_macos_launch_agent(exe: &Path, home: &Path) -> Result<()> {
    let agents_dir = home.join("Library/LaunchAgents");
    fs::create_dir_all(&agents_dir)?;
    let plist_path = agents_dir.join("dev.kopipe.daemon.plist");
    let plist = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>dev.kopipe.daemon</string>
  <key>ProgramArguments</key>
  <array>
    <string>{}</string>
    <string>daemon</string>
  </array>
  <key>RunAtLoad</key>
  <true/>
  <key>KeepAlive</key>
  <true/>
</dict>
</plist>
"#,
        exe.display()
    );
    fs::write(&plist_path, plist)?;
    println!("==> Installed macOS LaunchAgent: {}", plist_path.display());

    let _ = Command::new("launchctl")
        .args(["unload", &plist_path.to_string_lossy()])
        .status();
    let _ = Command::new("launchctl")
        .args(["load", "-w", &plist_path.to_string_lossy()])
        .status();
    Ok(())
}

#[cfg(target_os = "linux")]
struct FileBackup {
    target: std::path::PathBuf,
    backup_path: Option<std::path::PathBuf>,
}

#[cfg(target_os = "linux")]
impl FileBackup {
    fn restore(&self) -> Result<()> {
        if let Some(bak) = &self.backup_path {
            fs::rename(bak, &self.target).with_context(|| {
                format!(
                    "restore {} from backup {}",
                    self.target.display(),
                    bak.display()
                )
            })?;
        } else {
            fs::remove_file(&self.target)?;
        }
        Ok(())
    }

    fn commit(self) {
        if let Some(bak) = self.backup_path {
            let _ = fs::remove_file(bak);
        }
    }
}

#[cfg(target_os = "linux")]
mod hyprland;

#[cfg(target_os = "linux")]
fn validate_hyprland_reload(
    reload_ok: bool,
    reload_msg: &str,
    configerrors_ok: bool,
    configerrors_stdout: &str,
) -> Result<()> {
    if !reload_ok {
        anyhow::bail!("hyprctl reload failed: {reload_msg}");
    }
    if !configerrors_ok {
        anyhow::bail!("hyprctl configerrors exited with non-zero status");
    }
    let trimmed = configerrors_stdout.trim();
    if !trimmed.is_empty() {
        anyhow::bail!("hyprctl configerrors reported errors:\n{trimmed}");
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn render_marked_block(existing: &str, start: &str, end: &str, content: &str) -> Result<String> {
    let mut out_lines = Vec::new();
    let mut skipping = false;
    for line in existing.lines() {
        if line == start {
            if skipping {
                anyhow::bail!(
                    "malformed marker block: nested or duplicate start marker '{start}' without closing '{end}'"
                );
            }
            skipping = true;
            continue;
        }
        if line == end {
            if !skipping {
                anyhow::bail!(
                    "malformed marker block: closing marker '{end}' without matching '{start}'"
                );
            }
            skipping = false;
            continue;
        }
        if !skipping {
            out_lines.push(line);
        }
    }
    if skipping {
        anyhow::bail!(
            "malformed marker block: start marker '{start}' is missing closing marker '{end}'"
        );
    }
    while out_lines.last().is_some_and(|l| l.trim().is_empty()) {
        out_lines.pop();
    }
    let mut result = out_lines.join("\n");
    if !result.is_empty() {
        result.push_str("\n\n");
    }
    result.push_str(start);
    result.push('\n');
    result.push_str(content);
    result.push('\n');
    result.push_str(end);
    result.push('\n');
    Ok(result)
}

#[cfg(target_os = "linux")]
fn upsert_marked_block_with_backup(
    path: &Path,
    start: &str,
    end: &str,
    content: &str,
) -> Result<FileBackup> {
    let existed = path.exists();
    let existing = if existed {
        fs::read_to_string(path)
            .with_context(|| format!("read existing config {}", path.display()))?
    } else {
        String::new()
    };

    // Validate markers and build output before touching disk.
    let result = render_marked_block(&existing, start, end, content)
        .with_context(|| format!("refusing to update {}", path.display()))?;

    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }

    use std::io::Write;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

    let id = ulid::Ulid::new();
    let tmp = path.with_extension(format!("kopipe.{id}.tmp"));
    let backup_path = existed.then(|| path.with_extension(format!("kopipe.{id}.bak")));
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&tmp)
        .with_context(|| format!("create temporary config {}", tmp.display()))?;
    let replace = (|| -> Result<()> {
        file.write_all(result.as_bytes())?;
        if let Some(bak) = &backup_path {
            let mode = fs::metadata(path)?.permissions().mode() & 0o777;
            file.set_permissions(fs::Permissions::from_mode(mode))?;
            fs::copy(path, bak)
                .with_context(|| format!("create backup {} before editing", bak.display()))?;
        }
        fs::rename(&tmp, path)?;
        Ok(())
    })();
    let backup = FileBackup {
        target: path.to_owned(),
        backup_path,
    };
    if let Err(err) = replace {
        let _ = fs::remove_file(&tmp);
        backup.commit();
        return Err(err).with_context(|| format!("replace {}", path.display()));
    }
    Ok(backup)
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn upsert_marked_block_is_idempotent_and_preserves_surrounding_lines() {
        let dir = std::env::temp_dir().join(format!("kopipe-setup-test-{}", ulid::Ulid::new()));
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("bindings.conf");
        fs::write(&file, "bind = SUPER, Q, killactive\n\n# custom note\n").unwrap();

        let bak1 = upsert_marked_block_with_backup(
            &file,
            "# >>> kopipe >>>",
            "# <<< kopipe <<<",
            "bindd = SUPER CTRL, V, kopipe, exec, kopipe toggle",
        )
        .expect("first upsert");
        bak1.commit();

        let after1 = fs::read_to_string(&file).unwrap();
        assert!(after1.contains("bind = SUPER, Q, killactive"));
        assert!(after1.contains("# custom note"));
        assert!(after1.contains("kopipe toggle"));

        // Second upsert replaces the existing block cleanly without duplicating it.
        let bak2 = upsert_marked_block_with_backup(
            &file,
            "# >>> kopipe >>>",
            "# <<< kopipe <<<",
            "bindd = SUPER CTRL, V, kopipe, exec, kopipe toggle",
        )
        .expect("second upsert");
        bak2.commit();
        let after2 = fs::read_to_string(&file).unwrap();
        assert_eq!(after1, after2);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rejects_unclosed_or_malformed_markers_without_modifying_file() {
        let dir = std::env::temp_dir().join(format!("kopipe-setup-bad-{}", ulid::Ulid::new()));
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("bindings.conf");
        let original = "bind = SUPER, A, foo\n# >>> kopipe >>>\nbind = SUPER, B, keep-me\n";
        fs::write(&file, original).unwrap();

        let err = upsert_marked_block_with_backup(
            &file,
            "# >>> kopipe >>>",
            "# <<< kopipe <<<",
            "new content",
        )
        .err()
        .expect("missing end marker must fail");
        assert!(err.to_string().contains("refusing to update"));
        // File must remain completely untouched.
        assert_eq!(fs::read_to_string(&file).unwrap(), original);

        // Stray end marker must also fail.
        assert!(
            render_marked_block(
                "# <<< kopipe <<<\n",
                "# >>> kopipe >>>",
                "# <<< kopipe <<<",
                "x"
            )
            .is_err()
        );
        // Nested start marker must also fail.
        assert!(
            render_marked_block(
                "# >>> kopipe >>>\n# >>> kopipe >>>\n# <<< kopipe <<<\n",
                "# >>> kopipe >>>",
                "# <<< kopipe <<<",
                "x"
            )
            .is_err()
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn backup_restores_existing_file_and_removes_new_file_on_rollback() {
        let dir = std::env::temp_dir().join(format!("kopipe-setup-bak-{}", ulid::Ulid::new()));
        fs::create_dir_all(&dir).unwrap();

        // Case 1: existing file is restored byte-for-byte.
        let existing = dir.join("bindings.lua");
        let original = "o.bind(\"SUPER + Return\", \"Terminal\", \"ghostty\")\n";
        fs::write(&existing, original).unwrap();

        let bak = upsert_marked_block_with_backup(
            &existing,
            "-- >>> kopipe >>>",
            "-- <<< kopipe <<<",
            "bad lua syntax(((",
        )
        .unwrap();
        assert!(
            fs::read_to_string(&existing)
                .unwrap()
                .contains("bad lua syntax")
        );
        bak.restore().unwrap();
        assert_eq!(fs::read_to_string(&existing).unwrap(), original);

        // Case 2: newly created file is removed on rollback.
        let created = dir.join("bindings.conf");
        assert!(!created.exists());
        let bak_new = upsert_marked_block_with_backup(
            &created,
            "# >>> kopipe >>>",
            "# <<< kopipe <<<",
            "bad conf line",
        )
        .unwrap();
        assert!(created.exists());
        bak_new.restore().unwrap();
        assert!(!created.exists());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn validates_hyprland_reload_and_configerrors() {
        assert!(validate_hyprland_reload(true, "ok", true, "").is_ok());
        assert!(validate_hyprland_reload(true, "ok", true, "   \n").is_ok());
        assert!(validate_hyprland_reload(false, "ipc error", true, "").is_err());
        assert!(validate_hyprland_reload(true, "ok", false, "").is_err());
        let err = validate_hyprland_reload(
            true,
            "ok",
            true,
            "Config error in file bindings.conf at line 12: Invalid dispatcher",
        )
        .unwrap_err();
        assert!(err.to_string().contains("Invalid dispatcher"));
    }
}

#[cfg(test)]
mod doctor_tests {
    use super::*;
    use kopipe_core::{SyncRole, TailscalePeer, TailscaleStatus};

    #[test]
    fn doctor_diagnostics_cover_disabled_offline_and_online_sync_and_mcp_states() {
        // 1. Default disabled config without Tailscale emits INFO lines (no WARN/FAIL).
        let cfg = KopipeConfig::default();
        let missing = TailscaleStatus::unavailable("tailscale CLI not found");
        let lines = format_tailscale_sync_diagnostics(&cfg, &missing, None, None, None);
        assert!(lines.iter().any(|l| l.starts_with("[INFO] Tailscale:")));
        assert!(lines.iter().any(|l| l.starts_with("[INFO] Sync: disabled")));
        assert!(lines.iter().any(|l| l.starts_with("[INFO] Tailscale MCP: disabled")));
        assert!(!lines.iter().any(|l| l.starts_with("[WARN]")));

        // 2. Enabled client without hub + enabled MCP without token + offline Tailscale emits WARNs.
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
            Some(3),
            Some(12),
        );
        assert!(warn_lines.iter().any(|l| l.starts_with("[WARN] Tailscale: offline")));
        assert!(warn_lines.iter().any(|l| l.contains("sync.hub is empty")));
        assert!(warn_lines.iter().any(|l| l.contains("pending=3, total=12")));
        assert!(warn_lines.iter().any(|l| l.contains("mode=read_only") && l.contains("secrets=disabled")));
        assert!(warn_lines.iter().any(|l| l.starts_with("[WARN] Tailscale MCP: mcp.tailscale_auth_token is empty")));

        // 3. Fully configured online Hub + bundle-only MCP with Bearer token reports OK.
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
            Some(0),
            Some(42),
        );
        assert!(ok_lines.iter().any(|l| l.starts_with("[ OK ] Tailscale: online") && l.contains("ip=100.64.0.1") && l.contains("peers=1/1")));
        assert!(ok_lines.iter().any(|l| l.starts_with("[ OK ] Sync: enabled (role=hub")));
        assert!(ok_lines.iter().any(|l| l.starts_with("[ OK ] Tailscale MCP: enabled") && l.contains("mode=bundle_only") && l.contains("auth=bearer")));
        assert!(!ok_lines.iter().any(|l| l.starts_with("[WARN]")));
    }
}
