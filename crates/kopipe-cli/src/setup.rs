use anyhow::{Context, Result};
use kopipe_core::KopipeConfig;
use kopipe_ipc::{
    IpcRequest, IpcResponse, UiCommand, UiResponse, default_socket_path, default_ui_socket_path,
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
    match KopipeConfig::load() {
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
        }
        Err(err) => {
            println!("[FAIL] Config: {} ({err:#})", cfg_path.display());
        }
    }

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
            history_count,
            pinned_count,
            ..
        }) => {
            println!(
                "[ OK ] Daemon: running (paused={paused}, items={history_count}, pinned={pinned_count})"
            );
            if paused {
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

    Ok(())
}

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
        install_hyprland_bindings(&home)?;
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
    println!("==> Check the daemon with `kopipe doctor`.");
    println!("    If it isn't running, keep `kopipe daemon` open in another terminal.");
    println!("==> Try your first paste");
    println!("    1. Copy two different lines, one at a time.");
    println!("    2. Focus your editor and use a shortcut bound to `kopipe toggle`.");
    println!("    3. Type a word from the first line and press Enter to paste it.");
    println!("    No shortcut? Run `kopipe toggle` in a terminal, search, then press");
    println!("    Shift+Enter to copy the result and paste it manually in your editor.");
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
        return;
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
            ("fish", data_dir.join("fish/vendor_completions.d/kopipe.fish")),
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
    existed: bool,
}

#[cfg(target_os = "linux")]
impl FileBackup {
    fn restore(&self) -> Result<()> {
        if self.existed {
            if let Some(ref bak) = self.backup_path
                && bak.exists()
            {
                fs::copy(bak, &self.target).with_context(|| {
                    format!(
                        "restore {} from backup {}",
                        self.target.display(),
                        bak.display()
                    )
                })?;
                let _ = fs::remove_file(bak);
            }
        } else {
            let _ = fs::remove_file(&self.target);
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
fn install_hyprland_bindings(home: &Path) -> Result<()> {
    let hypr_dir = home.join(".config/hypr");
    if !hypr_dir.exists() {
        return Ok(());
    }
    let lua_bindings = hypr_dir.join("bindings.lua");
    let conf_bindings = hypr_dir.join("bindings.conf");

    let (target_path, backup, label) = if lua_bindings.exists() {
        let block = r#"o.rebind("SUPER + CTRL + V", "Clipboard manager (kopipe)", "kopipe toggle")
o.bind("SUPER + ALT + C", "Color picker (kopipe)", "kopipe pick-color --reopen-ui")
hl.layer_rule({ match = { namespace = "^kopipe$" }, blur = true, ignore_alpha = 0.3, no_anim = true, animation = "none" })"#;
        let backup = upsert_marked_block_with_backup(
            &lua_bindings,
            "-- >>> kopipe >>>",
            "-- <<< kopipe <<<",
            block,
        )?;
        (lua_bindings, backup, "Hyprland Lua bindings")
    } else {
        let block = r#"layerrule = blur on, match:namespace ^kopipe$
layerrule = ignore_alpha 0.3, match:namespace ^kopipe$
layerrule = no_anim on, match:namespace ^kopipe$
layerrule = animation none, match:namespace ^kopipe$
unbind = SUPER CTRL, V
bindd = SUPER CTRL, V, Clipboard manager (kopipe), exec, kopipe toggle
bindd = SUPER ALT, C, Color picker (kopipe), exec, kopipe pick-color --reopen-ui"#;
        let backup = upsert_marked_block_with_backup(
            &conf_bindings,
            "# >>> kopipe >>>",
            "# <<< kopipe <<<",
            block,
        )?;
        (conf_bindings, backup, "Hyprland bindings")
    };

    let hyprland_active = has_cmd("hyprctl")
        && std::env::var("HYPRLAND_INSTANCE_SIGNATURE").is_ok_and(|s| !s.trim().is_empty());

    if hyprland_active {
        let reload_out = Command::new("hyprctl")
            .arg("reload")
            .output()
            .context("run hyprctl reload")?;
        let reload_stderr = String::from_utf8_lossy(&reload_out.stderr);
        let reload_stdout = String::from_utf8_lossy(&reload_out.stdout);
        let reload_msg = if !reload_stderr.trim().is_empty() {
            reload_stderr.trim()
        } else {
            reload_stdout.trim()
        };

        let errors_out = Command::new("hyprctl")
            .arg("configerrors")
            .output()
            .context("run hyprctl configerrors")?;
        let errors_stdout = String::from_utf8_lossy(&errors_out.stdout);

        if let Err(validation_err) = validate_hyprland_reload(
            reload_out.status.success(),
            reload_msg,
            errors_out.status.success(),
            &errors_stdout,
        ) {
            if let Err(restore_err) = backup.restore() {
                anyhow::bail!(
                    "{validation_err}; additionally failed to restore {}: {restore_err:#}",
                    target_path.display()
                );
            }
            let _ = Command::new("hyprctl").arg("reload").output();
            anyhow::bail!(
                "{validation_err}; restored {} to previous state",
                target_path.display()
            );
        }
    }

    backup.commit();
    println!("==> Updated {label}: {}", target_path.display());
    println!("    This file binds Super+Ctrl+V to `kopipe toggle`.");
    Ok(())
}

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

    let backup_path = if existed {
        let bak_name = format!(
            "{}.kopipe.bak",
            path.file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("bindings")
        );
        let bak = path.with_file_name(bak_name);
        fs::copy(path, &bak)
            .with_context(|| format!("create backup {} before editing", bak.display()))?;
        Some(bak)
    } else {
        None
    };

    let tmp_name = format!(
        ".{}.tmp.{}",
        path.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("bindings"),
        ulid::Ulid::new()
    );
    let tmp_path = path.with_file_name(tmp_name);
    fs::write(&tmp_path, result)
        .with_context(|| format!("write temporary config {}", tmp_path.display()))?;
    if let Err(err) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(err).with_context(|| format!("replace {}", path.display()));
    }

    Ok(FileBackup {
        target: path.to_path_buf(),
        backup_path,
        existed,
    })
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
            render_marked_block("# <<< kopipe <<<\n", "# >>> kopipe >>>", "# <<< kopipe <<<", "x")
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
        assert!(fs::read_to_string(&existing).unwrap().contains("bad lua syntax"));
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
