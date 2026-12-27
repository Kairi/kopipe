use anyhow::{Context, Result, bail};
use kopipe_core::{TailscalePeer, TailscaleStatus};
use serde_json::Value;
use std::net::{IpAddr, SocketAddr};
use std::process::Command;

/// Query the local Tailscale daemon via `tailscale status --json`.
/// Always returns cleanly when Tailscale is missing, stopped, or offline so
/// local kopipe operations are never impacted.
pub fn query_tailscale_status() -> TailscaleStatus {
    let output = match Command::new("tailscale")
        .args(["status", "--json"])
        .output()
    {
        Ok(out) => out,
        Err(err) => return TailscaleStatus::unavailable(format!("tailscale CLI unavailable: {err}")),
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
}
