//! Pi-style browser remote access (`/remote` and `/collab`) for Zeno (OVRIN Codex).
//!
//! Spawns a lightweight, token-authenticated local HTTP + SSE server embedded directly inside
//! `codex-tui`, renders a scannable Unicode QR code and clickable URL into the terminal, and
//! mirrors live session activity to a mobile-friendly OVRIN dark web UI. Authorized control
//! clients can send prompts and interrupt turns directly on the running desktop session.

pub mod network;
pub mod qr;

use std::collections::VecDeque;
use std::convert::Infallible;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;
use std::time::Duration;

use axum::Router;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::http::StatusCode;
use axum::http::Uri;
use axum::http::header;
use axum::response::Html;
use axum::response::IntoResponse;
use axum::response::Response;
use axum::response::sse::Event;
use axum::response::sse::KeepAlive;
use axum::response::sse::Sse;
use axum::routing::get;
use axum::routing::post;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use futures::stream::Stream;
use rand::RngCore;
use ratatui::style::Stylize;
use ratatui::text::Line;
use serde::Deserialize;
use serde::Serialize;
use tokio::net::TcpListener;
use tokio::sync::broadcast;
use tokio::sync::mpsc::UnboundedSender;
use tokio_stream::StreamExt;
use tokio_stream::wrappers::BroadcastStream;
use tokio_util::sync::CancellationToken;

use crate::app_event::AppEvent;
use crate::history_cell::HistoryCell;
use crate::style::accent_color;

const WEB_UI_HTML: &str = include_str!("web_ui.html");
const MAX_HISTORY_MESSAGES: usize = 200;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RemoteAccessMode {
    Control,
    ViewOnly,
}

impl RemoteAccessMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Control => "control",
            Self::ViewOnly => "view",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Control => "Full Control",
            Self::ViewOnly => "View-Only",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OvrinRemoteCommand {
    Start {
        mode: RemoteAccessMode,
        force_lan: bool,
    },
    Status,
    Stop,
}

impl OvrinRemoteCommand {
    pub fn parse_args(args: &str) -> Result<Self, String> {
        let trimmed = args.trim().to_ascii_lowercase();
        match trimmed.as_str() {
            "" | "start" | "control" => Ok(Self::Start {
                mode: RemoteAccessMode::Control,
                force_lan: false,
            }),
            "view" | "readonly" | "read-only" => Ok(Self::Start {
                mode: RemoteAccessMode::ViewOnly,
                force_lan: false,
            }),
            "lan" => Ok(Self::Start {
                mode: RemoteAccessMode::Control,
                force_lan: true,
            }),
            "lan view" | "view lan" => Ok(Self::Start {
                mode: RemoteAccessMode::ViewOnly,
                force_lan: true,
            }),
            "status" => Ok(Self::Status),
            "stop" | "off" | "close" => Ok(Self::Stop),
            other => Err(format!(
                "Unknown /remote option `{other}`. Usage: /remote [view|lan|status|stop]"
            )),
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct RemoteMessage {
    pub role: String,
    pub text: String,
}

#[derive(Clone, Debug, Serialize)]
struct RemoteWireEvent {
    kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    busy: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cwd: Option<String>,
}

#[derive(Debug, Default)]
struct HubInner {
    model: String,
    cwd: String,
    busy: bool,
    streaming_text: String,
    messages: VecDeque<RemoteMessage>,
}

/// Shared live transcript mirror updated by `ChatWidget` and read by the embedded remote server.
#[derive(Debug)]
pub struct OvrinRemoteHub {
    active: AtomicBool,
    inner: Mutex<HubInner>,
    tx: broadcast::Sender<RemoteWireEvent>,
}

impl Default for OvrinRemoteHub {
    fn default() -> Self {
        Self::new()
    }
}

impl OvrinRemoteHub {
    pub fn new() -> Self {
        let (tx, _) = broadcast::channel(512);
        Self {
            active: AtomicBool::new(false),
            inner: Mutex::new(HubInner::default()),
            tx,
        }
    }

    pub fn set_active(&self, active: bool) {
        self.active.store(active, Ordering::Relaxed);
    }

    pub fn set_session_meta(&self, model: &str, cwd: &str) {
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let changed = inner.model != model || inner.cwd != cwd;
        inner.model = model.to_string();
        inner.cwd = cwd.to_string();
        drop(inner);
        if changed && self.active.load(Ordering::Relaxed) {
            let _ = self.tx.send(RemoteWireEvent {
                kind: "meta",
                text: None,
                busy: None,
                model: Some(model.to_string()),
                cwd: Some(cwd.to_string()),
            });
        }
    }

    pub fn set_busy(&self, busy: bool) {
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if inner.busy == busy {
            return;
        }
        inner.busy = busy;
        drop(inner);
        if self.active.load(Ordering::Relaxed) {
            let _ = self.tx.send(RemoteWireEvent {
                kind: "busy",
                text: None,
                busy: Some(busy),
                model: None,
                cwd: None,
            });
        }
    }

    pub fn record_user_message(&self, text: &str) {
        if text.trim().is_empty() {
            return;
        }
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        inner.streaming_text.clear();
        push_bounded(&mut inner.messages, "user", text);
        drop(inner);
        if self.active.load(Ordering::Relaxed) {
            let _ = self.tx.send(RemoteWireEvent {
                kind: "user_message",
                text: Some(text.to_string()),
                busy: None,
                model: None,
                cwd: None,
            });
        }
    }

    pub fn record_assistant_delta(&self, delta: &str) {
        if delta.is_empty() {
            return;
        }
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        inner.streaming_text.push_str(delta);
        drop(inner);
        if self.active.load(Ordering::Relaxed) {
            let _ = self.tx.send(RemoteWireEvent {
                kind: "assistant_delta",
                text: Some(delta.to_string()),
                busy: None,
                model: None,
                cwd: None,
            });
        }
    }

    pub fn record_assistant_message(&self, final_text: Option<&str>) {
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let streamed = std::mem::take(&mut inner.streaming_text);
        let text = match final_text {
            Some(t) if !t.trim().is_empty() => t.to_string(),
            _ => streamed,
        };
        if text.trim().is_empty() {
            return;
        }
        push_bounded(&mut inner.messages, "assistant", &text);
        drop(inner);
        if self.active.load(Ordering::Relaxed) {
            let _ = self.tx.send(RemoteWireEvent {
                kind: "assistant_done",
                text: Some(text),
                busy: None,
                model: None,
                cwd: None,
            });
        }
    }

    pub fn record_tool_event(&self, summary: &str) {
        if summary.trim().is_empty() {
            return;
        }
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        push_bounded(&mut inner.messages, "tool", summary);
        drop(inner);
        if self.active.load(Ordering::Relaxed) {
            let _ = self.tx.send(RemoteWireEvent {
                kind: "tool",
                text: Some(summary.to_string()),
                busy: None,
                model: None,
                cwd: None,
            });
        }
    }

    pub fn record_error(&self, message: &str) {
        if message.trim().is_empty() {
            return;
        }
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        push_bounded(&mut inner.messages, "error", message);
        drop(inner);
        if self.active.load(Ordering::Relaxed) {
            let _ = self.tx.send(RemoteWireEvent {
                kind: "error",
                text: Some(message.to_string()),
                busy: None,
                model: None,
                cwd: None,
            });
        }
    }

    fn snapshot(&self, mode: RemoteAccessMode, clients: usize) -> StateResponse {
        let inner = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        StateResponse {
            mode: mode.as_str().to_string(),
            model: inner.model.clone(),
            cwd: inner.cwd.clone(),
            busy: inner.busy,
            clients,
            streaming_text: inner.streaming_text.clone(),
            messages: inner.messages.iter().cloned().collect(),
        }
    }
}

fn push_bounded(messages: &mut VecDeque<RemoteMessage>, role: &str, text: &str) {
    if messages.len() >= MAX_HISTORY_MESSAGES {
        messages.pop_front();
    }
    messages.push_back(RemoteMessage {
        role: role.to_string(),
        text: text.to_string(),
    });
}

#[derive(Clone)]
struct ServerState {
    hub: Arc<OvrinRemoteHub>,
    app_tx: UnboundedSender<AppEvent>,
    control_token: Arc<String>,
    view_token: Arc<String>,
    clients: Arc<AtomicUsize>,
    qr_viewer: Arc<Mutex<Option<std::process::Child>>>,
}

#[derive(Serialize)]
struct StateResponse {
    mode: String,
    model: String,
    cwd: String,
    busy: bool,
    clients: usize,
    streaming_text: String,
    messages: Vec<RemoteMessage>,
}

#[derive(Deserialize)]
struct PromptRequest {
    text: String,
}

fn query_token_from_uri(uri: &Uri) -> Option<String> {
    let query = uri.query()?;
    url::form_urlencoded::parse(query.as_bytes())
        .find_map(|(k, v)| (k == "token").then(|| v.into_owned()))
}

#[derive(Clone, Debug)]
pub struct RemoteSessionInfo {
    pub bind_addr: SocketAddr,
    pub control_url: String,
    pub view_url: String,
    pub transport: network::TransportKind,
    pub preferred_mode: RemoteAccessMode,
}

impl RemoteSessionInfo {
    pub fn primary_url(&self, mode: RemoteAccessMode) -> &str {
        match mode {
            RemoteAccessMode::Control => &self.control_url,
            RemoteAccessMode::ViewOnly => &self.view_url,
        }
    }
}

pub struct OvrinRemoteServer {
    pub info: RemoteSessionInfo,
    clients: Arc<AtomicUsize>,
    shutdown: CancellationToken,
    hub: Arc<OvrinRemoteHub>,
    tunnel: Option<network::OutboundTunnel>,
    qr_viewer: Arc<Mutex<Option<std::process::Child>>>,
}

fn spawn_qr_popup(url: &str) -> Option<std::process::Child> {
    let qr_path = "/tmp/ovrin-remote-qr.png";
    let status = std::process::Command::new("qrencode")
        .args(["-t", "PNG", "-l", "M", "-s", "16", "-m", "4", "-o", qr_path, url])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .ok()?;
    if !status.success() {
        return None;
    }
    let viewer = if std::path::Path::new("/usr/bin/imv-wayland").exists() {
        "/usr/bin/imv-wayland"
    } else {
        "imv"
    };
    std::process::Command::new(viewer)
        .args(["-w", "OVRIN Remote QR", qr_path])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()
}

fn close_qr_popup(viewer: &Mutex<Option<std::process::Child>>) {
    if let Ok(mut guard) = viewer.lock()
        && let Some(mut child) = guard.take()
    {
        let _ = child.kill();
        let _ = child.wait();
    }
}

impl OvrinRemoteServer {
    pub(crate) async fn start(
        hub: Arc<OvrinRemoteHub>,
        app_tx: UnboundedSender<AppEvent>,
        mode: RemoteAccessMode,
        force_lan: bool,
    ) -> Result<Self, String> {
        let port = network::preferred_bind_port();
        let bind_host = if force_lan { "0.0.0.0" } else { "127.0.0.1" };
        let listener = TcpListener::bind((bind_host, port))
            .await
            .map_err(|err| format!("Failed to bind OVRIN remote server on {bind_host}:{port}: {err}"))?;
        let bind_addr = listener
            .local_addr()
            .map_err(|err| format!("Failed to inspect bound address: {err}"))?;

        let resolved = network::resolve_reachable_endpoint(bind_addr.port(), force_lan).await?;
        let control_token = generate_token();
        let view_token = generate_token();
        let control_url = format!("{}/#token={control_token}", resolved.base_url);
        let view_url = format!("{}/#token={view_token}", resolved.base_url);

        let primary_url = match mode {
            RemoteAccessMode::Control => control_url.clone(),
            RemoteAccessMode::ViewOnly => view_url.clone(),
        };
        let _ = std::fs::write("/tmp/ovrin-remote-url", format!("{primary_url}\n"));
        let qr_viewer = Arc::new(Mutex::new(spawn_qr_popup(&primary_url)));

        let clients = Arc::new(AtomicUsize::new(0));
        let shutdown = CancellationToken::new();
        let state = ServerState {
            hub: Arc::clone(&hub),
            app_tx,
            control_token: Arc::new(control_token),
            view_token: Arc::new(view_token),
            clients: Arc::clone(&clients),
            qr_viewer: Arc::clone(&qr_viewer),
        };

        let router = build_router(state);
        let shutdown_signal = shutdown.clone();
        hub.set_active(true);

        tokio::spawn(async move {
            let server = axum::serve(listener, router).with_graceful_shutdown(async move {
                shutdown_signal.cancelled().await;
            });
            if let Err(err) = server.await {
                tracing::warn!(error = %err, "ovrin remote access server stopped with error");
            }
        });

        Ok(Self {
            info: RemoteSessionInfo {
                bind_addr,
                control_url,
                view_url,
                transport: resolved.transport,
                preferred_mode: mode,
            },
            clients,
            shutdown,
            hub,
            tunnel: resolved.tunnel,
            qr_viewer,
        })
    }

    pub fn connected_clients(&self) -> usize {
        self.clients.load(Ordering::Relaxed)
    }

    pub fn stop(mut self) {
        self.hub.set_active(false);
        self.shutdown.cancel();
        close_qr_popup(&self.qr_viewer);
        if let Some(mut tunnel) = self.tunnel.take() {
            tunnel.stop();
        }
    }
}

impl Drop for OvrinRemoteServer {
    fn drop(&mut self) {
        self.hub.set_active(false);
        self.shutdown.cancel();
        close_qr_popup(&self.qr_viewer);
        if let Some(mut tunnel) = self.tunnel.take() {
            tunnel.stop();
        }
    }
}

fn build_router(state: ServerState) -> Router {
    Router::new()
        .route("/", get(handle_index))
        .route("/manifest.json", get(handle_manifest))
        .route("/api/state", get(handle_state))
        .route("/api/events", get(handle_events))
        .route("/api/prompt", post(handle_prompt))
        .route("/api/interrupt", post(handle_interrupt))
        .with_state(state)
}

fn generate_token() -> String {
    let mut bytes = [0u8; 24];
    rand::rng().fill_bytes(&mut bytes);
    URL_SAFE_NO_PAD.encode(bytes)
}

fn constant_time_eq(a: &str, b: &str) -> bool {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    if ab.len() != bb.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in ab.iter().zip(bb.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn authenticate(
    state: &ServerState,
    headers: &HeaderMap,
    query_token: Option<&str>,
) -> Option<RemoteAccessMode> {
    let header_token = headers
        .get("x-ovrin-token")
        .and_then(|v| v.to_str().ok())
        .or_else(|| {
            headers
                .get("authorization")
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.strip_prefix("Bearer "))
        });
    let candidate = header_token.or(query_token)?.trim();
    if candidate.is_empty() {
        return None;
    }
    if constant_time_eq(candidate, &state.control_token) {
        Some(RemoteAccessMode::Control)
    } else if constant_time_eq(candidate, &state.view_token) {
        Some(RemoteAccessMode::ViewOnly)
    } else {
        None
    }
}

async fn handle_index() -> Html<&'static str> {
    Html(WEB_UI_HTML)
}

async fn handle_manifest() -> Response {
    const MANIFEST: &str = r##"{"name":"Zeno Remote","short_name":"Zeno","start_url":"/","display":"standalone","background_color":"#0b0d12","theme_color":"#0b0d12","icons":[{"src":"data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 100 100'%3E%3Cdefs%3E%3CclipPath id='c'%3E%3Ccircle cx='50' cy='50' r='44'/%3E%3C/clipPath%3E%3C/defs%3E%3Ccircle cx='50' cy='50' r='44' fill='%23000000'/%3E%3Cpolygon points='-5,82 95,5 105,18 5,95' fill='%23F6CD52' clip-path='url(%23c)'/%3E%3C/svg%3E","sizes":"any","type":"image/svg+xml"}]}"##;
    ([(header::CONTENT_TYPE, "application/manifest+json")], MANIFEST).into_response()
}

async fn handle_state(
    State(state): State<ServerState>,
    headers: HeaderMap,
    uri: Uri,
) -> Response {
    let query_token = query_token_from_uri(&uri);
    let Some(mode) = authenticate(&state, &headers, query_token.as_deref()) else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    let clients = state.clients.load(Ordering::Relaxed);
    match serde_json::to_string(&state.hub.snapshot(mode, clients)) {
        Ok(body) => ([(header::CONTENT_TYPE, "application/json")], body).into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

struct ClientGuard {
    clients: Arc<AtomicUsize>,
}

impl Drop for ClientGuard {
    fn drop(&mut self) {
        self.clients.fetch_sub(1, Ordering::Relaxed);
    }
}

async fn handle_events(
    State(state): State<ServerState>,
    headers: HeaderMap,
    uri: Uri,
) -> Result<impl IntoResponse, StatusCode> {
    let query_token = query_token_from_uri(&uri);
    if authenticate(&state, &headers, query_token.as_deref()).is_none() {
        return Err(StatusCode::UNAUTHORIZED);
    }
    state.clients.fetch_add(1, Ordering::Relaxed);
    close_qr_popup(&state.qr_viewer);
    let guard = Arc::new(ClientGuard {
        clients: Arc::clone(&state.clients),
    });
    let rx = state.hub.tx.subscribe();
    let initial = tokio_stream::once(Ok::<Event, Infallible>(Event::default().comment("connected")));
    let updates = BroadcastStream::new(rx).filter_map(move |item| {
        let _keep_alive = &guard;
        match item {
            Ok(event) => serde_json::to_string(&event)
                .ok()
                .map(|json| Ok(Event::default().data(json))),
            Err(_) => None,
        }
    });
    let stream = initial.chain(updates);
    let sse = Sse::new(stream).keep_alive(KeepAlive::new().interval(Duration::from_secs(10)));
    Ok((
        [
            (header::CACHE_CONTROL, "no-cache, no-transform"),
            (header::HeaderName::from_static("x-accel-buffering"), "no"),
        ],
        sse,
    ))
}

async fn handle_prompt(
    State(state): State<ServerState>,
    headers: HeaderMap,
    body: Bytes,
) -> StatusCode {
    match authenticate(&state, &headers, None) {
        Some(RemoteAccessMode::Control) => {}
        Some(RemoteAccessMode::ViewOnly) => return StatusCode::FORBIDDEN,
        None => return StatusCode::UNAUTHORIZED,
    }
    let Ok(payload) = serde_json::from_slice::<PromptRequest>(&body) else {
        return StatusCode::BAD_REQUEST;
    };
    let text = payload.text.trim().to_string();
    if text.is_empty() {
        return StatusCode::BAD_REQUEST;
    }
    if state
        .app_tx
        .send(AppEvent::OvrinRemotePrompt(text))
        .is_err()
    {
        return StatusCode::SERVICE_UNAVAILABLE;
    }
    StatusCode::ACCEPTED
}

async fn handle_interrupt(State(state): State<ServerState>, headers: HeaderMap) -> StatusCode {
    match authenticate(&state, &headers, None) {
        Some(RemoteAccessMode::Control) => {}
        Some(RemoteAccessMode::ViewOnly) => return StatusCode::FORBIDDEN,
        None => return StatusCode::UNAUTHORIZED,
    }
    if state.app_tx.send(AppEvent::OvrinRemoteInterrupt).is_err() {
        return StatusCode::SERVICE_UNAVAILABLE;
    }
    StatusCode::ACCEPTED
}

/// History cell that renders the live QR code, transport details, and clickable remote link.
#[derive(Debug)]
pub struct RemoteAccessHistoryCell {
    info: RemoteSessionInfo,
    mode: RemoteAccessMode,
    clients: usize,
}

impl RemoteAccessHistoryCell {
    pub fn new(info: RemoteSessionInfo, mode: RemoteAccessMode, clients: usize) -> Self {
        Self {
            info,
            mode,
            clients,
        }
    }
}

impl HistoryCell for RemoteAccessHistoryCell {
    fn display_lines(&self, _width: u16) -> Vec<Line<'static>> {
        let url = self.info.primary_url(self.mode);
        let mut lines = vec![
            Line::default(),
            Line::from(vec![
                "  ☾ ".fg(accent_color()).bold(),
                "OVRIN Remote Access".bold(),
                format!("  ·  {}", self.mode.label()).fg(accent_color()),
                format!("  ·  {} connected", self.clients).dim(),
            ]),
            Line::from(vec![
                "    transport: ".dim(),
                self.info.transport.label().to_string().into(),
                format!("  (listening on :{})", self.info.bind_addr.port()).dim(),
            ]),
            Line::from(vec![
                "    open url : ".dim(),
                url.to_string().fg(accent_color()).underlined(),
            ]),
        ];

        if self.mode == RemoteAccessMode::Control {
            lines.push(Line::from(vec![
                "    view-only: ".dim(),
                self.info.view_url.clone().dim(),
            ]));
        }

        lines.push(Line::default());
        match qr::QrMatrix::encode(url) {
            Ok(matrix) => {
                lines.extend(matrix.to_ratatui_lines("    "));
            }
            Err(err) => {
                lines.push(Line::from(vec![
                    "    (QR unavailable: ".dim(),
                    err.dim(),
                    ")".dim(),
                ]));
            }
        }

        lines.push(Line::default());
        lines.push(Line::from(vec![
            "    Scan with your phone camera (no app needed). ".dim(),
            "/remote view".fg(accent_color()),
            " · ".dim(),
            "/remote lan".fg(accent_color()),
            " · ".dim(),
            "/remote status".fg(accent_color()),
            " · ".dim(),
            "/remote stop".fg(accent_color()),
        ]));
        lines.push(Line::default());
        lines
    }

    fn raw_lines(&self) -> Vec<Line<'static>> {
        vec![
            Line::from(format!(
                "OVRIN Remote Access ({}) — {}",
                self.mode.label(),
                self.info.primary_url(self.mode)
            )),
            Line::from(format!("transport: {}", self.info.transport.label())),
        ]
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use tokio::sync::mpsc::unbounded_channel;

    #[test]
    fn parses_remote_subcommands() {
        assert_eq!(
            OvrinRemoteCommand::parse_args("").unwrap(),
            OvrinRemoteCommand::Start {
                mode: RemoteAccessMode::Control,
                force_lan: false
            }
        );
        assert_eq!(
            OvrinRemoteCommand::parse_args("view").unwrap(),
            OvrinRemoteCommand::Start {
                mode: RemoteAccessMode::ViewOnly,
                force_lan: false
            }
        );
        assert_eq!(
            OvrinRemoteCommand::parse_args("lan").unwrap(),
            OvrinRemoteCommand::Start {
                mode: RemoteAccessMode::Control,
                force_lan: true
            }
        );
        assert_eq!(
            OvrinRemoteCommand::parse_args("status").unwrap(),
            OvrinRemoteCommand::Status
        );
        assert_eq!(
            OvrinRemoteCommand::parse_args("stop").unwrap(),
            OvrinRemoteCommand::Stop
        );
        assert!(OvrinRemoteCommand::parse_args("bogus").is_err());
    }

    async fn raw_http_request(port: u16, request: &str) -> (u16, String) {
        use tokio::io::AsyncReadExt;
        use tokio::io::AsyncWriteExt;
        let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .expect("connect to local remote server");
        stream
            .write_all(request.as_bytes())
            .await
            .expect("write request");
        let mut resp = String::new();
        stream
            .read_to_string(&mut resp)
            .await
            .expect("read response");
        let status = resp
            .lines()
            .next()
            .and_then(|line| line.split_whitespace().nth(1))
            .and_then(|code| code.parse::<u16>().ok())
            .unwrap_or(0);
        let body = resp
            .split_once("\r\n\r\n")
            .map(|(_, b)| b.to_string())
            .unwrap_or_default();
        (status, body)
    }

    #[tokio::test]
    async fn server_enforces_control_vs_view_only_tokens() {
        let hub = Arc::new(OvrinRemoteHub::new());
        hub.set_session_meta("qwen4-35b-a3b-obliterated", "/workspace");
        hub.record_user_message("hello from desktop");

        let (tx, mut rx) = unbounded_channel();
        let server = OvrinRemoteServer::start(
            Arc::clone(&hub),
            tx,
            RemoteAccessMode::Control,
            /*force_lan*/ true,
        )
        .await
        .expect("remote server starts");

        let port = server.info.bind_addr.port();
        let control_token = server
            .info
            .control_url
            .split("#token=")
            .nth(1)
            .unwrap()
            .to_string();
        let view_token = server
            .info
            .view_url
            .split("#token=")
            .nth(1)
            .unwrap()
            .to_string();

        // Unauthorized state rejected
        let (status, _) = raw_http_request(
            port,
            "GET /api/state HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
        )
        .await;
        assert_eq!(status, 401);

        // View token reads state but cannot submit prompts
        let (status, body) = raw_http_request(
            port,
            &format!(
                "GET /api/state HTTP/1.1\r\nHost: localhost\r\nX-Ovrin-Token: {view_token}\r\nConnection: close\r\n\r\n"
            ),
        )
        .await;
        assert_eq!(status, 200);
        let parsed: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(parsed["mode"], "view");
        assert_eq!(parsed["model"], "qwen4-35b-a3b-obliterated");

        let payload = r#"{"text":"blocked"}"#;
        let (status, _) = raw_http_request(
            port,
            &format!(
                "POST /api/prompt HTTP/1.1\r\nHost: localhost\r\nX-Ovrin-Token: {view_token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
                payload.len()
            ),
        )
        .await;
        assert_eq!(status, 403);

        // Control token submits prompt directly into AppEvent channel
        let payload = r#"{"text":"run cargo test"}"#;
        let (status, _) = raw_http_request(
            port,
            &format!(
                "POST /api/prompt HTTP/1.1\r\nHost: localhost\r\nX-Ovrin-Token: {control_token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
                payload.len()
            ),
        )
        .await;
        assert_eq!(status, 202);
        match rx.recv().await {
            Some(AppEvent::OvrinRemotePrompt(prompt)) => assert_eq!(prompt, "run cargo test"),
            other => panic!("unexpected event: {other:?}"),
        }

        server.stop();
    }
}
