use anyhow::{Context, Result, bail};
use kopipe_core::{TailscalePeer, TailscaleStatus};
use serde_json::Value;
use std::ffi::OsStr;
use std::io::Read;
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::thread;
use std::time::{Duration, Instant};

/// Maximum time to wait for `tailscale status --json` before killing the subprocess.
pub const TAILSCALE_CLI_TIMEOUT: Duration = Duration::from_secs(4);
const MAX_CLI_OUTPUT_BYTES: u64 = 4 * 1024 * 1024;

#[derive(Debug)]
enum CommandTimeoutError {
    Spawn(std::io::Error),
    Wait(std::io::Error),
    TimedOut(Duration),
}

/// Locate the `tailscale` CLI across Linux, macOS, and Windows: checks `PATH` first,
/// then falls back to each OS's standard installation paths (e.g. macOS App bundle,
/// Windows `%ProgramFiles%\Tailscale\tailscale.exe`, Linux system dirs).
pub fn find_tailscale_cli() -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH");
    let path_ext = std::env::var("PATHEXT").ok();
    let fallbacks = standard_tailscale_paths_for(std::env::consts::OS, |key| std::env::var(key).ok());
    resolve_tailscale_binary_in(
        path_var.as_deref(),
        path_ext.as_deref(),
        &fallbacks,
        cfg!(windows),
        is_executable_file,
    )
}

fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

fn standard_tailscale_paths_for(
    os: &str,
    env: impl Fn(&str) -> Option<String>,
) -> Vec<PathBuf> {
    let mut out = Vec::new();
    match os {
        "macos" => {
            out.push(PathBuf::from(
                "/Applications/Tailscale.app/Contents/MacOS/Tailscale",
            ));
            if let Some(home) = env("HOME").filter(|s| !s.trim().is_empty()) {
                out.push(
                    PathBuf::from(home)
                        .join("Applications/Tailscale.app/Contents/MacOS/Tailscale"),
                );
            }
            out.push(PathBuf::from("/opt/homebrew/bin/tailscale"));
            out.push(PathBuf::from("/usr/local/bin/tailscale"));
        }
        "windows" => {
            for var in ["ProgramFiles", "ProgramW6432", "ProgramFiles(x86)"] {
                if let Some(base) = env(var).filter(|s| !s.trim().is_empty()) {
                    let cand = PathBuf::from(base).join("Tailscale").join("tailscale.exe");
                    if !out.contains(&cand) {
                        out.push(cand);
                    }
                }
            }
            if let Some(local) = env("LOCALAPPDATA").filter(|s| !s.trim().is_empty()) {
                out.push(PathBuf::from(local).join("Tailscale").join("tailscale.exe"));
            }
            let default_pf = PathBuf::from(r"C:\Program Files\Tailscale\tailscale.exe");
            if !out.contains(&default_pf) {
                out.push(default_pf);
            }
        }
        _ => {
            out.push(PathBuf::from("/usr/bin/tailscale"));
            out.push(PathBuf::from("/usr/local/bin/tailscale"));
            out.push(PathBuf::from("/snap/bin/tailscale"));
            out.push(PathBuf::from("/run/current-system/sw/bin/tailscale"));
        }
    }
    out
}

fn resolve_tailscale_binary_in(
    path_var: Option<&OsStr>,
    path_ext: Option<&str>,
    fallbacks: &[PathBuf],
    is_windows: bool,
    is_exec: impl Fn(&Path) -> bool,
) -> Option<PathBuf> {
    if let Some(paths) = path_var {
        let exts: Vec<String> = if is_windows {
            path_ext
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(".EXE;.CMD;.BAT;.COM")
                .split(';')
                .filter(|s| !s.trim().is_empty())
                .map(|s| s.trim().to_string())
                .collect()
        } else {
            Vec::new()
        };

        for dir in std::env::split_paths(paths) {
            if is_windows {
                for ext in &exts {
                    let candidate = dir.join(format!("tailscale{ext}"));
                    if is_exec(&candidate) {
                        return Some(candidate);
                    }
                    let lower = dir.join(format!("tailscale{}", ext.to_ascii_lowercase()));
                    if lower != candidate && is_exec(&lower) {
                        return Some(lower);
                    }
                }
            }
            let direct = dir.join("tailscale");
            if is_exec(&direct) {
                return Some(direct);
            }
        }
    }

    for candidate in fallbacks {
        if is_exec(candidate) {
            return Some(candidate.clone());
        }
    }
    None
}

fn run_command_with_timeout(
    cmd: &mut Command,
    timeout: Duration,
) -> std::result::Result<Output, CommandTimeoutError> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }

    let mut child = cmd.spawn().map_err(CommandTimeoutError::Spawn)?;
    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();

    let stdout_reader = thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(pipe) = stdout_pipe {
            let _ = pipe.take(MAX_CLI_OUTPUT_BYTES).read_to_end(&mut buf);
        }
        buf
    });
    let stderr_reader = thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(pipe) = stderr_pipe {
            let _ = pipe.take(MAX_CLI_OUTPUT_BYTES).read_to_end(&mut buf);
        }
        buf
    });

    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    // Detach reader threads on timeout: a wrapper/grandchild may still hold
                    // inherited stdout/stderr pipe descriptors open after the child is killed.
                    drop(stdout_reader);
                    drop(stderr_reader);
                    return Err(CommandTimeoutError::TimedOut(timeout));
                }
                thread::sleep(Duration::from_millis(10));
            }
            Err(err) => {
                let _ = child.kill();
                let _ = child.wait();
                drop(stdout_reader);
                drop(stderr_reader);
                return Err(CommandTimeoutError::Wait(err));
            }
        }
    };

    let stdout = stdout_reader.join().unwrap_or_default();
    let stderr = stderr_reader.join().unwrap_or_default();
    Ok(Output {
        status,
        stdout,
        stderr,
    })
}

fn query_tailscale_status_with_command(cmd: &mut Command, timeout: Duration) -> TailscaleStatus {
    let output = match run_command_with_timeout(cmd, timeout) {
        Ok(out) => out,
        Err(CommandTimeoutError::TimedOut(dur)) => {
            return TailscaleStatus::unavailable(format!(
                "tailscale status timed out after {}ms",
                dur.as_millis()
            ));
        }
        Err(CommandTimeoutError::Spawn(err)) => {
            return TailscaleStatus::unavailable(format!("tailscale CLI unavailable: {err}"));
        }
        Err(CommandTimeoutError::Wait(err)) => {
            return TailscaleStatus::unavailable(format!("tailscale status wait error: {err}"));
        }
    };

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let reason = if stderr.is_empty() {
            format!("tailscale status exited with {}", output.status)
        } else {
            stderr
        };
        return TailscaleStatus::unavailable(reason);
    }

    match parse_tailscale_status_json(&output.stdout) {
        Ok(status) => status,
        Err(err) => TailscaleStatus::unavailable(format!("invalid tailscale status JSON: {err}")),
    }
}

/// Query the local Tailscale daemon via `tailscale status --json`.
/// Always returns cleanly when Tailscale is missing, stopped, hanging, or offline so
/// local kopipe operations are never impacted.
pub fn query_tailscale_status() -> TailscaleStatus {
    let Some(cli) = find_tailscale_cli() else {
        return TailscaleStatus::unavailable("tailscale CLI not found");
    };
    let mut cmd = Command::new(cli);
    cmd.args(["status", "--json"]);
    query_tailscale_status_with_command(&mut cmd, TAILSCALE_CLI_TIMEOUT)
}

pub fn parse_tailscale_status_json(bytes: &[u8]) -> Result<TailscaleStatus> {
    let doc: Value = serde_json::from_slice(bytes).context("parse tailscale status JSON")?;
    let backend_state = doc
        .get("BackendState")
        .and_then(Value::as_str)
        .unwrap_or("Unknown")
        .to_string();
    let self_node = doc.get("Self").and_then(|v| parse_peer(v, true));
    let mut peers = Vec::new();
    if let Some(peer_map) = doc.get("Peer").and_then(Value::as_object) {
        for value in peer_map.values() {
            if let Some(peer) = parse_peer(value, false) {
                peers.push(peer);
            }
        }
    }
    peers.sort_by(|a, b| {
        b.online
            .cmp(&a.online)
            .then_with(|| a.host_name.to_ascii_lowercase().cmp(&b.host_name.to_ascii_lowercase()))
    });

    let self_online = self_node.as_ref().is_some_and(|n| n.online || !n.tailscale_ips.is_empty());
    let online = backend_state.eq_ignore_ascii_case("Running") && self_online;

    Ok(TailscaleStatus {
        available: true,
        online,
        backend_state,
        self_node,
        peers,
    })
}

fn parse_peer(val: &Value, is_self: bool) -> Option<TailscalePeer> {
    let host_name = val.get("HostName").and_then(Value::as_str)?.to_string();
    let dns_name = val
        .get("DNSName")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let tailscale_ips = val
        .get("TailscaleIPs")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(ToString::to_string)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let os = val
        .get("OS")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let online = val.get("Online").and_then(Value::as_bool).unwrap_or(false);
    let active = val.get("Active").and_then(Value::as_bool).unwrap_or(false);
    Some(TailscalePeer {
        host_name,
        dns_name,
        tailscale_ips,
        os,
        online,
        active,
        is_self,
    })
}

/// Resolve a bind setting (`"tailscale"`, `"127.0.0.1"`, or explicit IP) and port to a `SocketAddr`.
pub fn resolve_bind_addr(bind: &str, port: u16, status: &TailscaleStatus) -> Result<SocketAddr> {
    let trimmed = bind.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("tailscale") {
        if !status.online {
            bail!(
                "Tailscale is offline ({})",
                status.backend_state
            );
        }
        let ip_str = status
            .self_ipv4()
            .context("Tailscale is online but no Tailscale IP was found")?;
        let ip: IpAddr = ip_str
            .parse()
            .with_context(|| format!("invalid Tailscale IP '{ip_str}'"))?;
        return Ok(SocketAddr::new(ip, port));
    }
    let ip: IpAddr = trimmed
        .parse()
        .with_context(|| format!("invalid bind IP address '{trimmed}'"))?;
    Ok(SocketAddr::new(ip, port))
}

/// Resolve a configured hub target (e.g. `"omarchy"`, `"omarchy:7384"`, `"100.64.0.1"`,
/// `"http://100.64.0.1:7384"`) to a normalized `(host_or_ip, port)` pair using Tailscale
/// peer discovery when available.
pub fn resolve_hub_endpoint(
    hub: &str,
    default_port: u16,
    status: &TailscaleStatus,
) -> Result<(String, u16)> {
    let raw = hub.trim();
    if raw.is_empty() {
        bail!("sync.hub is not configured");
    }
    let stripped = raw
        .strip_prefix("http://")
        .or_else(|| raw.strip_prefix("https://"))
        .unwrap_or(raw)
        .trim_end_matches('/');

    let (host_part, port) = split_host_port(stripped, default_port)?;

    if let Some(ip) = status.resolve_peer_ip(&host_part) {
        return Ok((ip, port));
    }

    // If the user gave a direct IP or resolvable host (e.g. 127.0.0.1 for local testing), allow it.
    if host_part.parse::<IpAddr>().is_ok() || host_part.eq_ignore_ascii_case("localhost") {
        return Ok((host_part, port));
    }

    if !status.online {
        bail!(
            "cannot resolve Tailscale hub '{host_part}': Tailscale is offline ({})",
            status.backend_state
        );
    }

    // Fall back to MagicDNS hostname if Tailscale is running.
    Ok((host_part, port))
}

fn split_host_port(input: &str, default_port: u16) -> Result<(String, u16)> {
    if let Some(rest) = input.strip_prefix('[') {
        let Some((ipv6, after)) = rest.split_once(']') else {
            bail!("invalid bracketed IPv6 address '{input}'");
        };
        if let Some(port_str) = after.strip_prefix(':') {
            let port: u16 = port_str
                .parse()
                .with_context(|| format!("invalid port in '{input}'"))?;
            return Ok((ipv6.to_string(), port));
        }
        return Ok((ipv6.to_string(), default_port));
    }

    if input.matches(':').count() == 1
        && let Some((host, port_str)) = input.rsplit_once(':')
    {
        let port: u16 = port_str
            .parse()
            .with_context(|| format!("invalid port in '{input}'"))?;
        return Ok((host.to_string(), port));
    }

    Ok((input.to_string(), default_port))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_STATUS: &str = r#"{
        "BackendState": "Running",
        "Self": {
            "HostName": "omatop",
            "DNSName": "omatop.tail999.ts.net.",
            "TailscaleIPs": ["100.100.1.2", "fd7a:115c:a1e0::2"],
            "OS": "linux",
            "Online": true,
            "Active": true
        },
        "Peer": {
            "nodekey:abc": {
                "HostName": "omarchy",
                "DNSName": "omarchy.tail999.ts.net.",
                "TailscaleIPs": ["100.100.1.1"],
                "OS": "linux",
                "Online": true,
                "Active": true
            }
        }
    }"#;

    #[test]
    fn parses_tailscale_status_and_resolves_bind_and_hub() -> Result<()> {
        let status = parse_tailscale_status_json(SAMPLE_STATUS.as_bytes())?;
        assert!(status.available);
        assert!(status.online);
        assert_eq!(status.self_ipv4(), Some("100.100.1.2"));
        assert_eq!(status.peers.len(), 1);
        assert_eq!(status.peers[0].host_name, "omarchy");

        let bind = resolve_bind_addr("tailscale", 7384, &status)?;
        assert_eq!(bind, "100.100.1.2:7384".parse()?);

        let (host, port) = resolve_hub_endpoint("omarchy", 7384, &status)?;
        assert_eq!(host, "100.100.1.1");
        assert_eq!(port, 7384);

        let (host2, port2) = resolve_hub_endpoint("omarchy:9000", 7384, &status)?;
        assert_eq!(host2, "100.100.1.1");
        assert_eq!(port2, 9000);

        let (local, local_port) = resolve_hub_endpoint("127.0.0.1:7384", 7384, &TailscaleStatus::unavailable("offline"))?;
        assert_eq!(local, "127.0.0.1");
        assert_eq!(local_port, 7384);
        Ok(())
    }

    #[test]
    fn offline_tailscale_refuses_tailscale_bind_cleanly() {
        let offline = TailscaleStatus::unavailable("Stopped");
        assert!(resolve_bind_addr("tailscale", 7384, &offline).is_err());
        assert!(resolve_hub_endpoint("omarchy", 7384, &offline).is_err());
    }

    #[test]
    fn resolves_tailscale_from_path_before_standard_fallbacks() {
        let path_env = std::env::join_paths(["/custom/bin", "/usr/bin"]).unwrap();
        let fallbacks = vec![PathBuf::from(
            "/Applications/Tailscale.app/Contents/MacOS/Tailscale",
        )];

        let found = resolve_tailscale_binary_in(
            Some(path_env.as_os_str()),
            None,
            &fallbacks,
            false,
            |p| {
                p == Path::new("/custom/bin/tailscale")
                    || p == Path::new("/Applications/Tailscale.app/Contents/MacOS/Tailscale")
            },
        );
        assert_eq!(found, Some(PathBuf::from("/custom/bin/tailscale")));

        // Windows PATH lookup resolves tailscale.exe via PATHEXT.
        let win_path = std::env::join_paths(["/win/tools"]).unwrap();
        let expected_win = PathBuf::from("/win/tools").join("tailscale.EXE");
        let win_found = resolve_tailscale_binary_in(
            Some(win_path.as_os_str()),
            Some(".EXE;.CMD"),
            &[],
            true,
            |p| p == expected_win,
        );
        assert_eq!(win_found, Some(expected_win));
    }

    #[test]
    fn falls_back_to_os_standard_paths_across_macos_windows_and_linux() {
        // macOS app bundle fallback
        let mac_paths = standard_tailscale_paths_for("macos", |k| match k {
            "HOME" => Some("/Users/kairi".into()),
            _ => None,
        });
        assert!(mac_paths.contains(&PathBuf::from(
            "/Applications/Tailscale.app/Contents/MacOS/Tailscale"
        )));
        assert!(mac_paths.contains(&PathBuf::from(
            "/Users/kairi/Applications/Tailscale.app/Contents/MacOS/Tailscale"
        )));
        let found_mac = resolve_tailscale_binary_in(None, None, &mac_paths, false, |p| {
            p == Path::new("/Applications/Tailscale.app/Contents/MacOS/Tailscale")
        });
        assert_eq!(
            found_mac,
            Some(PathBuf::from(
                "/Applications/Tailscale.app/Contents/MacOS/Tailscale"
            ))
        );

        // Windows ProgramFiles fallback
        let win_paths = standard_tailscale_paths_for("windows", |k| match k {
            "ProgramFiles" => Some(r"C:\Program Files".into()),
            "LOCALAPPDATA" => Some(r"C:\Users\kairi\AppData\Local".into()),
            _ => None,
        });
        let expected_pf = PathBuf::from(r"C:\Program Files")
            .join("Tailscale")
            .join("tailscale.exe");
        assert!(win_paths.contains(&expected_pf));
        let found_win = resolve_tailscale_binary_in(None, Some(".EXE"), &win_paths, true, |p| {
            p == expected_pf
        });
        assert_eq!(found_win, Some(expected_pf));

        // Linux system fallback + missing returns None
        let linux_paths = standard_tailscale_paths_for("linux", |_| None);
        assert!(linux_paths.contains(&PathBuf::from("/usr/bin/tailscale")));
        assert_eq!(
            resolve_tailscale_binary_in(None, None, &linux_paths, false, |_| false),
            None
        );
    }

    #[test]
    fn timeout_kills_hanging_tailscale_command_and_returns_unavailable() {
        let mut cmd = if cfg!(windows) {
            let mut c = Command::new("cmd");
            c.args(["/C", "ping -n 6 127.0.0.1 >NUL"]);
            c
        } else {
            let mut c = Command::new("sh");
            c.args(["-c", "sleep 5 & wait"]);
            c
        };

        let start = Instant::now();
        let status = query_tailscale_status_with_command(&mut cmd, Duration::from_millis(120));
        let elapsed = start.elapsed();

        assert!(!status.available);
        assert!(!status.online);
        assert!(
            status.backend_state.contains("timed out"),
            "unexpected state: {}",
            status.backend_state
        );
        assert!(
            elapsed < Duration::from_secs(3),
            "hanging command was not terminated promptly ({elapsed:?})"
        );
    }

    #[test]
    fn query_with_command_parses_valid_json_and_handles_failure_exit() {
        let temp_path = std::env::temp_dir().join(format!(
            "kopipe-ts-status-{}-{}.json",
            std::process::id(),
            Instant::now().elapsed().as_nanos()
        ));
        std::fs::write(&temp_path, SAMPLE_STATUS).expect("write sample status");

        let mut ok_cmd = if cfg!(windows) {
            let mut c = Command::new("cmd");
            c.args(["/C", "type"]).arg(&temp_path);
            c
        } else {
            let mut c = Command::new("cat");
            c.arg(&temp_path);
            c
        };
        let status = query_tailscale_status_with_command(&mut ok_cmd, Duration::from_secs(2));
        let _ = std::fs::remove_file(&temp_path);
        assert!(
            status.available,
            "expected available status, got: {}",
            status.backend_state
        );
        assert!(status.online);
        assert!(status.self_ipv4().is_some());

        let mut fail_cmd = if cfg!(windows) {
            let mut c = Command::new("cmd");
            c.args(["/C", "echo daemon stopped 1>&2 & exit /b 1"]);
            c
        } else {
            let mut c = Command::new("sh");
            c.args(["-c", "echo 'daemon stopped' >&2; exit 1"]);
            c
        };
        let failed = query_tailscale_status_with_command(&mut fail_cmd, Duration::from_secs(2));
        assert!(!failed.available);
        assert!(!failed.online);
        assert!(
            failed.backend_state.contains("daemon stopped"),
            "unexpected state: {}",
            failed.backend_state
        );
    }
}
