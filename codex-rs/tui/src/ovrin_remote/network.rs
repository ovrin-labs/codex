//! Outbound-only mobile transport discovery for OVRIN Remote Access.
//!
//! Designed around the WhatsApp Web / outbound-relay mobility model:
//! - Works over cellular (5G/LTE) or any Wi-Fi anywhere — never requires same Wi-Fi,
//!   router port forwarding, or third-party VPN/mesh apps on your phone.
//! - Priority order:
//!   1. `OVRIN_REMOTE_PUBLIC_URL` / `CODEX_REMOTE_PUBLIC_URL` (first-party domain / relay)
//!   2. Built-in outbound HTTPS reverse tunnel (`cloudflared` if installed, or system `ssh`
//!      outbound TLS tunnel via `OVRIN_REMOTE_SSH_TARGET` / `localhost.run`)
//!   3. Explicit `/remote lan` for offline same-Wi-Fi sessions

use std::net::IpAddr;
use std::net::SocketAddr;
use std::net::UdpSocket;
use std::process::Stdio;
use std::time::Duration;

use tokio::io::AsyncBufReadExt;
use tokio::io::BufReader;
use tokio::process::Child;
use tokio::process::Command;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TransportKind {
    FirstPartyUrl,
    OutboundHttpsTunnel,
    Lan,
    Loopback,
}

impl TransportKind {
    pub fn label(&self) -> &'static str {
        match self {
            Self::FirstPartyUrl => "First-party HTTPS relay (anywhere / cellular)",
            Self::OutboundHttpsTunnel => "Outbound HTTPS tunnel (works on 5G / any Wi-Fi)",
            Self::Lan => "Local Wi-Fi / LAN only",
            Self::Loopback => "Localhost only",
        }
    }
}

pub struct OutboundTunnel {
    child: Child,
}

impl OutboundTunnel {
    pub fn stop(&mut self) {
        let _ = self.child.start_kill();
    }
}

impl Drop for OutboundTunnel {
    fn drop(&mut self) {
        self.stop();
    }
}

pub struct ResolvedEndpoint {
    pub base_url: String,
    pub transport: TransportKind,
    pub tunnel: Option<OutboundTunnel>,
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

/// Resolve the reachable endpoint for a running local listener on `actual_port`.
pub async fn resolve_reachable_endpoint(
    actual_port: u16,
    force_lan: bool,
) -> Result<ResolvedEndpoint, String> {
    if force_lan {
        if let Some(ip) = detect_lan_ipv4() {
            return Ok(ResolvedEndpoint {
                base_url: format!("http://{ip}:{actual_port}"),
                transport: TransportKind::Lan,
                tunnel: None,
            });
        }
        return Ok(ResolvedEndpoint {
            base_url: format!("http://127.0.0.1:{actual_port}"),
            transport: TransportKind::Loopback,
            tunnel: None,
        });
    }

    if let Some(public_url) = ["OVRIN_REMOTE_PUBLIC_URL", "CODEX_REMOTE_PUBLIC_URL"]
        .into_iter()
        .filter_map(|key| std::env::var(key).ok())
        .map(|val| val.trim().trim_end_matches('/').to_string())
        .find(|val| !val.is_empty())
    {
        return Ok(ResolvedEndpoint {
            base_url: public_url,
            transport: TransportKind::FirstPartyUrl,
            tunnel: None,
        });
    }

    // Primary mobile path: outbound-only HTTPS reverse tunnel (works on 5G/LTE anywhere,
    // zero router port-forwarding, zero third-party phone app).
    if let Ok(resolved) = start_cloudflared_tunnel(actual_port).await {
        return Ok(resolved);
    }

    match start_ssh_https_tunnel(actual_port).await {
        Ok(resolved) => Ok(resolved),
        Err(tunnel_err) => {
            if let Some(ip) = detect_lan_ipv4() {
                tracing::warn!(error = %tunnel_err, "outbound HTTPS tunnel unavailable; falling back to LAN");
                Ok(ResolvedEndpoint {
                    base_url: format!("http://{ip}:{actual_port}"),
                    transport: TransportKind::Lan,
                    tunnel: None,
                })
            } else {
                Err(format!(
                    "Could not establish outbound HTTPS remote bridge ({tunnel_err}). Try `/remote lan` on local Wi-Fi or set OVRIN_REMOTE_PUBLIC_URL."
                ))
            }
        }
    }
}

/// Optional `cloudflared` quick tunnel if `cloudflared` is installed on PATH.
async fn start_cloudflared_tunnel(local_port: u16) -> Result<ResolvedEndpoint, String> {
    let mut cmd = Command::new("cloudflared");
    cmd.args([
        "tunnel",
        "--no-autoupdate",
        "--url",
        &format!("http://127.0.0.1:{local_port}"),
    ])
    .stdin(Stdio::null())
    .stdout(Stdio::null())
    .stderr(Stdio::piped())
    .kill_on_drop(true);

    let mut child = cmd
        .spawn()
        .map_err(|err| format!("cloudflared unavailable: {err}"))?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| "cloudflared stderr pipe missing".to_string())?;
    let mut reader = BufReader::new(stderr).lines();

    let url = tokio::time::timeout(Duration::from_secs(12), async {
        while let Ok(Some(line)) = reader.next_line().await {
            if let Some(url) = extract_https_url(&line, ".trycloudflare.com") {
                return Some(url);
            }
        }
        None
    })
    .await
    .map_err(|_| "timed out waiting for cloudflared tunnel URL".to_string())?
    .ok_or_else(|| "cloudflared exited without publishing a tunnel URL".to_string())?;

    // Drain stderr in background so the child never blocks on a full pipe buffer.
    tokio::spawn(async move {
        while let Ok(Some(_)) = reader.next_line().await {}
    });

    Ok(ResolvedEndpoint {
        base_url: url,
        transport: TransportKind::OutboundHttpsTunnel,
        tunnel: Some(OutboundTunnel { child }),
    })
}

/// Zero-install outbound HTTPS reverse tunnel using built-in OpenSSH (`ssh`).
///
/// Connects outbound over SSH to `OVRIN_REMOTE_SSH_TARGET` (default `nokey@localhost.run`),
/// receiving an ephemeral TLS-terminated `https://...` URL that works from any phone browser
/// over cellular 5G/LTE with zero extra apps or router ports.
async fn start_ssh_https_tunnel(local_port: u16) -> Result<ResolvedEndpoint, String> {
    let target = std::env::var("OVRIN_REMOTE_SSH_TARGET")
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "nokey@localhost.run".to_string());

    let mut cmd = Command::new("ssh");
    cmd.args([
        "-T",
        "-o",
        "StrictHostKeyChecking=accept-new",
        "-o",
        "BatchMode=yes",
        "-o",
        "ConnectTimeout=6",
        "-o",
        "ServerAliveInterval=15",
        "-o",
        "ServerAliveCountMax=3",
        "-o",
        "ExitOnForwardFailure=yes",
        "-R",
        &format!("80:127.0.0.1:{local_port}"),
        &target,
        "--",
        "--output",
        "json",
    ])
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::null())
    .kill_on_drop(true);

    let mut child = cmd
        .spawn()
        .map_err(|err| format!("failed to launch ssh outbound tunnel: {err}"))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "ssh stdout pipe missing".to_string())?;
    let mut reader = BufReader::new(stdout).lines();

    let url = tokio::time::timeout(Duration::from_secs(12), async {
        while let Ok(Some(line)) = reader.next_line().await {
            if let Some(url) = parse_localhost_run_json_url(&line) {
                return Some(url);
            }
            if let Some(url) = extract_https_url(&line, ".lhr.life") {
                return Some(url);
            }
        }
        None
    })
    .await
    .map_err(|_| "timed out waiting for outbound HTTPS tunnel".to_string())?
    .ok_or_else(|| "outbound SSH tunnel closed before publishing a URL".to_string())?;

    // Keep draining stdout in the background so the SSH session stays healthy indefinitely.
    tokio::spawn(async move {
        while let Ok(Some(_)) = reader.next_line().await {}
    });

    Ok(ResolvedEndpoint {
        base_url: url,
        transport: TransportKind::OutboundHttpsTunnel,
        tunnel: Some(OutboundTunnel { child }),
    })
}

fn parse_localhost_run_json_url(line: &str) -> Option<String> {
    let trimmed = line.trim();
    if !trimmed.starts_with('{') {
        return None;
    }
    let parsed: serde_json::Value = serde_json::from_str(trimmed).ok()?;
    let addr = parsed
        .get("data")
        .and_then(|d| d.get("address"))
        .and_then(|v| v.as_str())
        .or_else(|| parsed.get("subject").and_then(|v| v.as_str()))?
        .trim();
    if addr.is_empty() || !addr.contains('.') {
        return None;
    }
    if addr.starts_with("https://") || addr.starts_with("http://") {
        Some(addr.trim_end_matches('/').to_string())
    } else {
        Some(format!("https://{addr}"))
    }
}

fn extract_https_url(line: &str, required_host_suffix: &str) -> Option<String> {
    for token in line.split_whitespace() {
        let cleaned = token.trim_matches(|c: char| {
            matches!(c, '"' | '\'' | ',' | ';' | ')' | '(' | '[' | ']' | '|')
        });
        if cleaned.starts_with("https://") && cleaned.contains(required_host_suffix) {
            return Some(cleaned.trim_end_matches('/').to_string());
        }
    }
    None
}

/// Determine the host's primary local LAN IPv4 via kernel routing table lookup (no packets sent).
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
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn parses_localhost_run_json_registration() {
        let line = r#"{"specversion":"1.0","type":"run.localhost.tunnel.registered","subject":"abc123.app.lhr.life","data":{"address":"abc123.app.lhr.life"}}"#;
        assert_eq!(
            parse_localhost_run_json_url(line).as_deref(),
            Some("https://abc123.app.lhr.life")
        );
    }

    #[test]
    fn extracts_trycloudflare_url_from_log_line() {
        let line = "2026-12-13 INF |  https://amber-crescent-ovrin.trycloudflare.com  |";
        assert_eq!(
            extract_https_url(line, ".trycloudflare.com").as_deref(),
            Some("https://amber-crescent-ovrin.trycloudflare.com")
        );
    }

    #[test]
    fn transport_labels_are_non_empty() {
        assert!(!TransportKind::FirstPartyUrl.label().is_empty());
        assert!(!TransportKind::OutboundHttpsTunnel.label().is_empty());
        assert!(!TransportKind::Lan.label().is_empty());
        assert!(!TransportKind::Loopback.label().is_empty());
    }
}
