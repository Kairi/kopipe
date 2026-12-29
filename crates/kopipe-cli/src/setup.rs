mod doctor;
pub use doctor::{recorder_hint, run_doctor};
#[cfg(target_os = "linux")]
use doctor::{check_linux_clipboard, has_cmd};

use anyhow::{Context, Result};
use kopipe_core::KopipeConfig;
use kopipe_ipc::{IpcRequest, IpcResponse, default_socket_path, send_request};
use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};

mod launcher;

pub fn run_setup(install_mcp: bool, no_service: bool, no_bindings: bool, no_ui: bool) -> Result<()> {
    let exe = std::env::current_exe().context("resolve current kopipe binary path")?;
    let home = kopipe_core::user_home_dir().unwrap_or_else(std::env::temp_dir);

    // 1. Ensure config.toml exists
    let cfg_path = kopipe_core::default_config_path();
    let fresh_install =
        !cfg_path.exists() && !kopipe_core::default_data_dir().join("kopipe.db").exists();
    if !cfg_path.exists() {
        KopipeConfig::default().save()?;
        println!("==> Created default config at {}", cfg_path.display());
    } else {
        println!("==> Keeping existing config at {}", cfg_path.display());
    }
    if fresh_install {
        kopipe_core::mark_onboarding_pending()?;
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

    // 4. Global shortcuts (Linux)
    #[cfg(target_os = "linux")]
    if !no_bindings {
        kopipe_platform::install_shortcuts(&home, &exe, &KopipeConfig::load()?.shortcuts)?;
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
    if fresh_install {
        if !no_ui && can_launch_welcome_ui() && launch_welcome_ui(&exe) {
            println!("==> Opening the Kopipe welcome window.");
        } else {
            println!("==> Open the walkthrough later with `kopipe ui --welcome`.");
        }
    }
    println!("==> Try your first paste");
    println!("    1. Copy two different lines, one at a time.");
    println!("    2. Open Kopipe and search for a word from the first line.");
    println!("    3. Press Shift+Enter to copy it, then paste in your editor.");
    println!("    With a shortcut bound to kopipe toggle, press Enter to paste directly.");
    Ok(())
}

fn can_launch_welcome_ui() -> bool {
    if std::env::var_os("CI").is_some_and(|v| !v.is_empty())
        || !kopipe_platform::is_gui_session_available()
    {
        return false;
    }
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::FileTypeExt;

        let runtime = std::env::var_os("XDG_RUNTIME_DIR").unwrap_or_default();
        let display = std::env::var_os("WAYLAND_DISPLAY").unwrap_or_default();
        let socket = Path::new(&runtime).join(display);
        socket.is_absolute() && fs::metadata(socket).is_ok_and(|m| m.file_type().is_socket())
    }
    #[cfg(not(target_os = "linux"))]
    true
}

fn launch_welcome_ui(exe: &Path) -> bool {
    let mut command = Command::new(exe);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    command
        .args(["ui", "--welcome"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .is_ok()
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
