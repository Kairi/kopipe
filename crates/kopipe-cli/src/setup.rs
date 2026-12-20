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

pub fn run_doctor() -> Result<()> {
    println!("kopipe doctor (v{})", env!("CARGO_PKG_VERSION"));
    println!("----------------------------------------");

    // 1. OS & GUI session
    #[cfg(target_os = "linux")]
    {
        let wayland = std::env::var("WAYLAND_DISPLAY").unwrap_or_default();
        if wayland.is_empty() {
            println!("[WARN] Wayland session: WAYLAND_DISPLAY is not set");
        } else {
            println!("[ OK ] Wayland session: {wayland}");
        }
        for (bin, role, required) in [
            ("wl-copy", "Wayland clipboard write", true),
            ("hyprctl", "Hyprland active window & auto-paste", false),
            ("hyprpicker", "Screen color picker", false),
            ("wtype", "Fallback Wayland key synthesis", false),
        ] {
            if has_cmd(bin) {
                println!("[ OK ] {bin:<12} ({role})");
            } else if required {
                println!("[MISS] {bin:<12} ({role}) — install wl-clipboard");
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
            ("pbpaste", "macOS clipboard watch"),
            ("osascript", "Active window & auto-paste (requires Accessibility permission)"),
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
        println!("[WARN] MCP: not registered yet (run `kopipe mcp install --target all`)");
    } else {
        println!("[ OK ] MCP registered in: {}", found_mcp.join(", "));
    }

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
        let cfg = KopipeConfig::load_or_default();
        crate::mcp::install_mcp_config("all", cfg.mcp.default_read_only)?;
    } else {
        println!("==> Tip: Register kopipe with your AI agents using:");
        println!("    kopipe mcp install --target all");
    }

    println!("==> Setup complete! Run `kopipe doctor` to verify your environment.");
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
        let _ = Command::new(exe)
            .arg("daemon")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .creation_flags(0x0800_0000)
            .spawn();
        println!("==> Started kopipe daemon in background");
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
    println!("==> Installed systemd user service: {}", unit_path.display());

    if has_cmd("systemctl") {
        let _ = Command::new("systemctl")
            .args(["--user", "daemon-reload"])
            .status();
        let _ = Command::new("systemctl")
            .args(["--user", "enable", "kopipe.service"])
            .status();
        let _ = Command::new("systemctl")
            .args(["--user", "restart", "kopipe.service"])
            .status();
        println!("==> Enabled & started kopipe.service");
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
fn install_hyprland_bindings(home: &Path) -> Result<()> {
    let hypr_dir = home.join(".config/hypr");
    if !hypr_dir.exists() {
        return Ok(());
    }
    let lua_bindings = hypr_dir.join("bindings.lua");
    let conf_bindings = hypr_dir.join("bindings.conf");

    if lua_bindings.exists() {
        let block = r#"o.rebind("SUPER + CTRL + V", "Clipboard manager (kopipe)", "kopipe toggle")
o.bind("SUPER + ALT + C", "Color picker (kopipe)", "kopipe pick-color --reopen-ui")
hl.layer_rule({ match = { namespace = "^kopipe$" }, blur = true, ignore_alpha = 0.3, no_anim = true, animation = "none" })"#;
        upsert_marked_block(&lua_bindings, "-- >>> kopipe >>>", "-- <<< kopipe <<<", block)?;
        println!("==> Updated Hyprland Lua bindings: {}", lua_bindings.display());
    } else {
        let block = r#"layerrule = blur on, match:namespace ^kopipe$
layerrule = ignore_alpha 0.3, match:namespace ^kopipe$
layerrule = no_anim on, match:namespace ^kopipe$
layerrule = animation none, match:namespace ^kopipe$
unbind = SUPER CTRL, V
bindd = SUPER CTRL, V, Clipboard manager (kopipe), exec, kopipe toggle
bindd = SUPER ALT, C, Color picker (kopipe), exec, kopipe pick-color --reopen-ui"#;
        upsert_marked_block(&conf_bindings, "# >>> kopipe >>>", "# <<< kopipe <<<", block)?;
        println!("==> Updated Hyprland bindings: {}", conf_bindings.display());
    }

    if has_cmd("hyprctl") {
        let _ = Command::new("hyprctl").arg("reload").status();
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn upsert_marked_block(path: &Path, start: &str, end: &str, content: &str) -> Result<()> {
    let existing = if path.exists() {
        fs::read_to_string(path)?
    } else {
        String::new()
    };
    let mut out_lines = Vec::new();
    let mut skipping = false;
    for line in existing.lines() {
        if line == start {
            skipping = true;
            continue;
        }
        if line == end {
            skipping = false;
            continue;
        }
        if !skipping {
            out_lines.push(line);
        }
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
    fs::write(path, result)?;
    Ok(())
}
