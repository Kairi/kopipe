mod doctor;
pub use doctor::{recorder_hint, run_doctor};
#[cfg(target_os = "linux")]
use doctor::{check_linux_clipboard, has_cmd};

use anyhow::{Context, Result};
use kopipe_core::KopipeConfig;
use kopipe_ipc::{IpcRequest, IpcResponse, default_socket_path, send_request};
use std::fs;
use std::path::Path;
use std::process::Command;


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

