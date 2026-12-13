//! Network endpoint discovery for OVRIN Remote Access.
//!
//! Priority order:
//! 1. `OVRIN_REMOTE_PUBLIC_URL` / `CODEX_REMOTE_PUBLIC_URL` (for reverse proxies / tunnels)
//! 2. Active Tailscale MagicDNS hostname or Tailscale IPv4 (`tailscale status --json`)
//! 3. Primary local LAN IPv4 address
//! 4. `127.0.0.1` loopback fallback

use std::net::IpAddr;
use std::net::SocketAddr;
use std::net::UdpSocket;
use std::process::Stdio;
use std::time::Duration;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TransportKind {
    CustomPublic,
    Tailscale,
    Lan,
    Loopback,
}

impl TransportKind {
    pub fn label(&self) -> &'static str {
        match self {
            Self::CustomPublic => "Custom URL / Tunnel",
            Self::Tailscale => "Tailscale (private encrypted tailnet)",
            Self::Lan => "Local LAN (same Wi-Fi / subnet)",
            Self::Loopback => "Localhost only",
        }
    }
}

#[derive(Clone, Debug)]
pub struct ResolvedEndpoint {
    pub base_url: String,
    pub transport: TransportKind,
    pub tailscale_detected: bool,
}

/// Choose the TCP port to bind (`0` = OS ephemeral unless `OVRIN_REMOTE_PORT` / `CODEX_REMOTE_PORT` is set).
pub fn preferred_bind_port() -> u16 {
    ["OVRIN_REMOTE_PORT", "CODEX_REMOTE_PORT"]
        .into_iter()
        .filter_map(|key| std::env::var(key).ok())
        .filter_map(|val| val.trim().parse::<u16>().ok())
        .next()
        .unwrap_or(0)
}

/// Resolve the reachable base URL for a running listener bound on `actual_port`.
pub async fn resolve_reachable_endpoint(actual_port: u16, force_lan: bool) -> ResolvedEndpoint {
    if !force_lan
        && let Some(public_url) = ["OVRIN_REMOTE_PUBLIC_URL", "CODEX_REMOTE_PUBLIC_URL"]
            .into_iter()
            .filter_map(|key| std::env::var(key).ok())
            .map(|val| val.trim().trim_end_matches('/').to_string())
            .find(|val| !val.is_empty())
    {
        return ResolvedEndpoint {
            base_url: public_url,
            transport: TransportKind::CustomPublic,
            tailscale_detected: false,
        };
    }

    let tailscale_host = detect_tailscale_host().await;
    if !force_lan
        && let Some(host) = tailscale_host.as_ref()
    {
        return ResolvedEndpoint {
            base_url: format!("http://{host}:{actual_port}"),
            transport: TransportKind::Tailscale,
            tailscale_detected: true,
        };
    }

    if let Some(ip) = detect_lan_ipv4() {
        return ResolvedEndpoint {
            base_url: format!("http://{ip}:{actual_port}"),
            transport: TransportKind::Lan,
            tailscale_detected: tailscale_host.is_some(),
        };
    }

    ResolvedEndpoint {
        base_url: format!("http://127.0.0.1:{actual_port}"),
        transport: TransportKind::Loopback,
        tailscale_detected: tailscale_host.is_some(),
    }
}

/// Inspect active Tailscale state without making any network calls or persisting state.
async fn detect_tailscale_host() -> Option<String> {
    let mut cmd = tokio::process::Command::new("tailscale");
    cmd.args(["status", "--json"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());

    let output = tokio::time::timeout(Duration::from_millis(900), cmd.output())
        .await
        .ok()?
        .ok()?;
    if !output.status.success() {
        return None;
    }

    let json: serde_json::Value = serde_json::from_slice(&output.stdout).ok()?;
    if json.get("BackendState").and_then(|v| v.as_str()) != Some("Running") {
        return None;
    }

    let self_node = json.get("Self")?;
    if let Some(dns_name) = self_node
        .get("DNSName")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().trim_end_matches('.'))
        .filter(|s| !s.is_empty())
    {
        return Some(dns_name.to_string());
    }

    self_node
        .get("TailscaleIPs")
        .and_then(|v| v.as_array())
        .and_then(|ips| {
            ips.iter()
                .filter_map(|v| v.as_str())
                .find(|ip| ip.parse::<std::net::Ipv4Addr>().is_ok())
        })
        .map(ToString::to_string)
}

/// Determine the host's primary outbound LAN IPv4 via kernel routing table lookup (no packets sent).
fn detect_lan_ipv4() -> Option<IpAddr> {
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect(SocketAddr::from(([1, 1, 1, 1], 80))).ok()?;
    let addr = socket.local_addr().ok()?.ip();
    if addr.is_loopback() || addr.is_unspecified() {
        None
    } else {
        Some(addr)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transport_labels_are_non_empty() {
        assert!(!TransportKind::Tailscale.label().is_empty());
        assert!(!TransportKind::Lan.label().is_empty());
        assert!(!TransportKind::Loopback.label().is_empty());
        assert!(!TransportKind::CustomPublic.label().is_empty());
    }
}
