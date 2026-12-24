//! 内置可选局域网副屏 HTTP/SSE 服务（基于 Axum 0.8 + rust-embed）。
//!
//! 设计要点：
//! - 使用 `rust-embed` 将 `../dist` 内嵌进便携单文件可执行程序，局域网设备访问无需额外静态目录；
//! - 所有 `POST /api/*` 严格校验 `Origin` 必须与 `http://{Host}`（或 `https://{Host}`）一致，防止跨站操控本机；
//! - `GET /img?u=` 复用 `MonitorEngine::fetch_protocol_image`，强制 6 大图床域名白名单与强缓存；
//! - `GET /api/events` 提供 SSE 实时推送与 25 秒 `: ping` 保活，完整覆盖 M1 与 M2（AI 日报 + 我的评论）。

use std::collections::BTreeSet;
use std::convert::Infallible;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, ToSocketAddrs, UdpSocket};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Body;
use axum::extract::{Path, Query, Request, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::middleware::{self, Next};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures_util::stream::{self, Stream};
use futures_util::StreamExt;
use rust_embed::RustEmbed;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tokio_stream::wrappers::BroadcastStream;

use crate::desktop::protocol::{ProtocolImageError, IMAGE_CACHE_CONTROL};
use crate::engine::my_sync::{MyRepliesQueryReq, MySyncReq};
use crate::engine::summary::{GenerateSummaryReq, SaveAiSettingsReq, TestAiReq};
use crate::engine::{EngineEvent, MonitorEngine};
use crate::error::AppError;
use crate::models::{ControlReq, ManageConfigReq, SearchReq, UserSource};

/// 默认局域网服务端口。
pub const DEFAULT_LAN_PORT: u16 = 17777;
/// SSE 心跳保活间隔（秒），与 `server.py` 对齐。
pub const SSE_KEEPALIVE_SECONDS: u64 = 25;

/// 将前端 Vite 构建产物内嵌到可执行文件，保证便携单文件可直接提供局域网页面。
#[derive(RustEmbed)]
#[folder = "../dist"]
struct EmbeddedWebDist;

/// 局域网服务当前状态（与 `docs/desktop-design.md` §6.1 `toggle_lan_server` 返回结构一致）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LanServerStatus {
    pub running: bool,
    pub port: u16,
    pub urls: Vec<String>,
}

#[derive(Clone)]
struct LanRouterState {
    engine: MonitorEngine,
    version: String,
    port: u16,
}

struct RunningServer {
    port: u16,
    urls: Vec<String>,
    shutdown_tx: Option<oneshot::Sender<()>>,
    handle: JoinHandle<()>,
}

/// 运行时动态启停的局域网 HTTP/SSE 服务管理器。
#[derive(Clone)]
pub struct LanServerManager {
    inner: Arc<Mutex<Option<RunningServer>>>,
    last_port: Arc<Mutex<u16>>,
}

impl Default for LanServerManager {
    fn default() -> Self {
        Self::new(DEFAULT_LAN_PORT)
    }
}

impl LanServerManager {
    pub fn new(default_port: u16) -> Self {
        let port = if default_port == 0 {
            DEFAULT_LAN_PORT
        } else {
            default_port
        };
        Self {
            inner: Arc::new(Mutex::new(None)),
            last_port: Arc::new(Mutex::new(port)),
        }
    }

    /// 返回当前局域网服务的运行状态、端口与可访问 URL 列表。
    pub fn status(&self) -> LanServerStatus {
        let guard = self.inner.lock().expect("lan_server 锁中毒");
        if let Some(ref running) = *guard {
            if !running.handle.is_finished() {
                return LanServerStatus {
                    running: true,
                    port: running.port,
                    urls: running.urls.clone(),
                };
            }
        }
        let port = *self.last_port.lock().expect("last_port 锁中毒");
        LanServerStatus {
            running: false,
            port,
            urls: Vec::new(),
        }
    }

    /// 绑定 `0.0.0.0:<port>` 并启动局域网 HTTP/SSE 服务。
    ///
    /// 先完成端口绑定确认可用，再切换内部运行状态；若已在同端口运行则直接返回当前状态；
    /// 若端口变更则先平滑停掉旧实例再绑定新端口。
    pub async fn start(
        &self,
        port: u16,
        engine: MonitorEngine,
        version: impl Into<String>,
    ) -> Result<LanServerStatus, String> {
        let target_port = if port == 0 { DEFAULT_LAN_PORT } else { port };

        // 检查是否已在目标端口运行
        {
            let guard = self.inner.lock().expect("lan_server 锁中毒");
            if let Some(ref running) = *guard {
                if !running.handle.is_finished() && running.port == target_port {
                    return Ok(LanServerStatus {
                        running: true,
                        port: running.port,
                        urls: running.urls.clone(),
                    });
                }
            }
        }

        // 若旧实例在其他端口运行，先平滑停止
        self.stop().await;

        let addr = SocketAddr::from(([0, 0, 0, 0], target_port));
        let listener = TcpListener::bind(addr).await.map_err(|e| {
            format!(
                "启动局域网服务失败，端口 {} 绑定出错（可能已被占用）：{}",
                target_port, e
            )
        })?;

        let actual_port = listener
            .local_addr()
            .map(|a| a.port())
            .unwrap_or(target_port);
        let urls = build_lan_urls(actual_port);

        let router = build_router(LanRouterState {
            engine,
            version: version.into(),
            port: actual_port,
        });

        let (tx, rx) = oneshot::channel::<()>();
        let handle = tokio::spawn(async move {
            let server = axum::serve(listener, router).with_graceful_shutdown(async move {
                let _ = rx.await;
            });
            if let Err(e) = server.await {
                tracing::warn!("局域网服务异常退出：{}", e);
            }
        });

        {
            let mut last = self.last_port.lock().expect("last_port 锁中毒");
            *last = actual_port;
            let mut guard = self.inner.lock().expect("lan_server 锁中毒");
            *guard = Some(RunningServer {
                port: actual_port,
                urls: urls.clone(),
                shutdown_tx: Some(tx),
                handle,
            });
        }

        tracing::info!("局域网副屏服务已启动，端口 {}，地址：{:?}", actual_port, urls);
        Ok(LanServerStatus {
            running: true,
            port: actual_port,
            urls,
        })
    }

    /// 平滑关闭局域网服务（通过 `oneshot` 触发 Axum graceful shutdown）。
    pub async fn stop(&self) -> LanServerStatus {
        let taken = {
            let mut guard = self.inner.lock().expect("lan_server 锁中毒");
            guard.take()
        };

        if let Some(mut running) = taken {
            if let Some(tx) = running.shutdown_tx.take() {
                let _ = tx.send(());
            }
            let _ = tokio::time::timeout(Duration::from_secs(2), &mut running.handle).await;
            if !running.handle.is_finished() {
                running.handle.abort();
            }
            tracing::info!("局域网副屏服务已停止（端口 {}）", running.port);
        }

        self.status()
    }

    /// 同步关闭通知（供应用退出 `shutdown` 等非异步上下文调用）。
    pub fn stop_nonblocking(&self) {
        let taken = {
            let mut guard = self.inner.lock().expect("lan_server 锁中毒");
            guard.take()
        };
        if let Some(mut running) = taken {
            if let Some(tx) = running.shutdown_tx.take() {
                let _ = tx.send(());
            }
            running.handle.abort();
        }
    }
}

// ---------- 安全防线与局域网 IP 探测 ----------

/// 严格校验 `POST /api/*` 请求的 `Origin` 头，防止外部网页跨站调用本机端口。
///
/// 规则与 `server.py` 对齐：`Origin` 与 `Host` 均须非空，且 `Origin` 必须严格等于
/// `http://{Host}` 或 `https://{Host}`（忽略大小写与首尾空白）。
pub fn check_origin(host: Option<&str>, origin: Option<&str>) -> bool {
    let Some(host) = host.map(str::trim).filter(|s| !s.is_empty()) else {
        return false;
    };
    let Some(origin) = origin.map(str::trim).filter(|s| !s.is_empty()) else {
        return false;
    };
    let origin_lc = origin.to_ascii_lowercase();
    let host_lc = host.to_ascii_lowercase();
    origin_lc == format!("http://{host_lc}") || origin_lc == format!("https://{host_lc}")
}

/// 私网 IPv4 排序优先级（与 `server.py` 的 `lan_ips()` 一致）：
/// - `192.168.0.0/16` 排最前（家用/办公局域网路由器最常见）
/// - `10.0.0.0/8` 次之
/// - `172.16.0.0/12` 排最后（常见于 WSL / Hyper-V / Docker 虚拟网卡）
/// - 其余（回环 `127.x`、链路本地 `169.254.x`、Clash/TUN `198.18.x`、公网 IP）全部过滤。
pub fn private_ipv4_rank(ip: Ipv4Addr) -> Option<u8> {
    let [a, b, _, _] = ip.octets();
    if a == 192 && b == 168 {
        Some(0)
    } else if a == 10 {
        Some(1)
    } else if a == 172 && (16..=31).contains(&b) {
        Some(2)
    } else {
        None
    }
}

/// 探测本机可用的局域网私网 IPv4 列表（过滤 loopback 与明显虚拟 TUN 网段）。
pub fn detect_lan_ips() -> Vec<String> {
    let mut found = BTreeSet::<Ipv4Addr>::new();

    // 1. 通过本机主机名解析网卡 IPv4（与 Python socket.getaddrinfo(gethostname(), ...) 等价）
    let host_candidates = [
        std::env::var("COMPUTERNAME").ok(),
        std::env::var("HOSTNAME").ok(),
    ];
    for host in host_candidates.into_iter().flatten() {
        let trimmed = host.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Ok(addrs) = (trimmed, 0u16).to_socket_addrs() {
            for addr in addrs {
                if let IpAddr::V4(v4) = addr.ip() {
                    if private_ipv4_rank(v4).is_some() {
                        found.insert(v4);
                    }
                }
            }
        }
    }

    // 2. 补充 UDP connect 探测默认出口 IP（过滤 198.18.x 等代理 TUN 虚拟网卡，仅收私网段）
    for target in ["223.5.5.5:80", "8.8.8.8:80"] {
        if let Ok(sock) = UdpSocket::bind("0.0.0.0:0") {
            if sock.connect(target).is_ok() {
                if let Ok(local) = sock.local_addr() {
                    if let IpAddr::V4(v4) = local.ip() {
                        if private_ipv4_rank(v4).is_some() {
                            found.insert(v4);
                        }
                    }
                }
            }
        }
    }

    let mut sorted: Vec<Ipv4Addr> = found.into_iter().collect();
    sorted.sort_by_key(|ip| (private_ipv4_rank(*ip).unwrap_or(u8::MAX), ip.octets()));
    sorted.into_iter().map(|ip| ip.to_string()).collect()
}

/// 拼装可访问的局域网 URL 列表；未探测到私网网卡时回退本机回环地址。
pub fn build_lan_urls(port: u16) -> Vec<String> {
    let ips = detect_lan_ips();
    if ips.is_empty() {
        vec![format!("http://127.0.0.1:{port}")]
    } else {
        ips.into_iter()
            .map(|ip| format!("http://{ip}:{port}"))
            .collect()
    }
}

// ---------- Axum 路由与中间件 ----------

fn build_router(state: LanRouterState) -> Router {
    let post_api = Router::new()
        .route("/api/control", post(api_control))
        .route("/api/users/manage", post(api_users_manage))
        .route("/api/ai/settings", post(api_ai_settings_post))
        .route("/api/ai/test", post(api_ai_test))
        .route("/api/ai/summary", post(api_ai_summary_post))
        .route("/api/my/sync", post(api_my_sync))
        .route_layer(middleware::from_fn(origin_guard));

    let get_api = Router::new()
        .route("/api/snapshot", get(api_snapshot))
        .route("/api/items", get(api_items))
        .route("/api/items/{key}", get(api_item_by_key))
        .route("/api/search", get(api_search))
        .route("/api/probe_user", get(api_probe_user))
        .route("/api/info", get(api_info))
        .route("/api/desktop/settings", get(api_desktop_settings))
        .route("/api/ai/settings", get(api_ai_settings_get))
        .route("/api/ai/summary", get(api_ai_summary_get))
        .route("/api/my/replies", get(api_my_replies))
        .route("/api/events", get(api_events))
        .route("/img", get(api_image));

    Router::new()
        .merge(get_api)
        .merge(post_api)
        .fallback(get(serve_embedded_static))
        .with_state(state)
}

async fn origin_guard(headers: HeaderMap, req: Request, next: Next) -> Response {
    let host = headers.get(header::HOST).and_then(|v| v.to_str().ok());
    let origin = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok());
    if !check_origin(host, origin) {
        return err_json(
            StatusCode::FORBIDDEN,
            "禁止跨站请求（Origin 与 Host 不匹配）",
        );
    }
    next.run(req).await
}

fn ok_json<T: Serialize>(payload: &T) -> Response {
    let mut val = serde_json::to_value(payload).unwrap_or_else(|_| json!({}));
    if let Value::Object(ref mut map) = val {
        map.entry("ok".to_string()).or_insert(Value::Bool(true));
    }
    no_store_json(StatusCode::OK, val)
}

fn ok_value(mut val: Value) -> Response {
    if let Value::Object(ref mut map) = val {
        map.entry("ok".to_string()).or_insert(Value::Bool(true));
    }
    no_store_json(StatusCode::OK, val)
}

fn err_json(status: StatusCode, msg: impl Into<String>) -> Response {
    no_store_json(status, json!({ "ok": false, "error": msg.into() }))
}

fn app_err_response(err: AppError) -> Response {
    let status = match err {
        AppError::InvalidInput(_) | AppError::Config(_) => StatusCode::BAD_REQUEST,
        AppError::NotFound(_) => StatusCode::NOT_FOUND,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    };
    err_json(status, err.to_string())
}

fn no_store_json(status: StatusCode, val: Value) -> Response {
    let mut resp = (status, Json(val)).into_response();
    resp.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("no-store"),
    );
    resp
}

// ---------- M1 REST 处理器 ----------

#[derive(Debug, Deserialize)]
struct SnapshotQuery {
    limit: Option<usize>,
}

async fn api_snapshot(
    State(st): State<LanRouterState>,
    Query(q): Query<SnapshotQuery>,
) -> Response {
    let mut snap = st.engine.snapshot(q.limit.unwrap_or(300));
    snap.desktop = snap.desktop.redacted_for_lan();
    ok_json(&snap)
}

#[derive(Debug, Deserialize)]
struct ItemsQuery {
    before: Option<String>,
    before_key: Option<String>,
    limit: Option<usize>,
}

async fn api_items(State(st): State<LanRouterState>, Query(q): Query<ItemsQuery>) -> Response {
    let before = q.before.unwrap_or_default();
    if before.trim().is_empty() {
        return err_json(StatusCode::BAD_REQUEST, "缺少 before 游标参数");
    }
    match st
        .engine
        .load_older(&before, q.before_key.as_deref(), q.limit.unwrap_or(200))
    {
        Ok(resp) => ok_json(&resp),
        Err(e) => app_err_response(e),
    }
}

async fn api_item_by_key(
    State(st): State<LanRouterState>,
    Path(key): Path<String>,
) -> Response {
    match st.engine.get_item_by_key(&key) {
        Ok(item) => ok_value(json!({ "item": item })),
        Err(e) => app_err_response(e),
    }
}

#[derive(Debug, Deserialize)]
struct SearchQuery {
    q: Option<String>,
    query: Option<String>,
    limit: Option<usize>,
    user: Option<String>,
    from: Option<String>,
    to: Option<String>,
    date_from: Option<String>,
    date_to: Option<String>,
}

async fn api_search(State(st): State<LanRouterState>, Query(q): Query<SearchQuery>) -> Response {
    let keyword = q.q.or(q.query).unwrap_or_default();
    if keyword.trim().is_empty() {
        return err_json(StatusCode::BAD_REQUEST, "缺少搜索关键词 q");
    }
    let req = SearchReq {
        query: keyword,
        limit: q.limit,
        user: q.user.filter(|s| !s.trim().is_empty()),
        date_from: q.from.or(q.date_from).filter(|s| !s.trim().is_empty()),
        date_to: q.to.or(q.date_to).filter(|s| !s.trim().is_empty()),
    };
    match st.engine.search_messages(req) {
        Ok(resp) => ok_json(&resp),
        Err(e) => app_err_response(e),
    }
}

#[derive(Debug, Deserialize)]
struct ProbeQuery {
    uid: Option<String>,
    source: Option<UserSource>,
}

async fn api_probe_user(State(st): State<LanRouterState>, Query(q): Query<ProbeQuery>) -> Response {
    let uid = q.uid.unwrap_or_default();
    if uid.trim().is_empty() {
        return err_json(StatusCode::BAD_REQUEST, "缺少 uid 参数");
    }
    match st
        .engine
        .probe_user(uid.trim(), q.source.unwrap_or(UserSource::Guba))
        .await
    {
        Ok(resp) => ok_json(&resp),
        Err(e) => err_json(StatusCode::BAD_REQUEST, e.to_string()),
    }
}

async fn api_info(State(st): State<LanRouterState>) -> Response {
    let mut info = st.engine.app_info(&st.version);
    info.lan_urls = build_lan_urls(st.port);
    ok_json(&info)
}

async fn api_desktop_settings(State(st): State<LanRouterState>) -> Response {
    let settings = st.engine.desktop_settings().redacted_for_lan();
    ok_json(&settings)
}

async fn api_control(
    State(st): State<LanRouterState>,
    Json(req): Json<ControlReq>,
) -> Response {
    match req.action.as_str() {
        "start" => match st.engine.start() {
            Ok(()) => ok_value(json!({ "ok": true })),
            Err(e) => err_json(StatusCode::BAD_REQUEST, e.to_string()),
        },
        "stop" => {
            st.engine.stop();
            ok_value(json!({ "ok": true }))
        }
        "clear" => {
            st.engine.clear();
            ok_value(json!({ "ok": true }))
        }
        "test_toast" => {
            st.engine.test_toast();
            ok_value(json!({ "ok": true }))
        }
        "test_tts" => match st
            .engine
            .test_tts(
                req.text,
                req.rate,
                req.volume,
                req.voice,
                req.provider,
                req.api_key,
            )
            .await
        {
            Ok(()) => ok_value(json!({ "ok": true })),
            Err(e) => err_json(StatusCode::BAD_REQUEST, e),
        },
        "stop_tts" => {
            st.engine.stop_tts();
            ok_value(json!({ "ok": true }))
        }
        "quit" => err_json(StatusCode::FORBIDDEN, "局域网端不允许关闭桌面端主程序"),
        other => err_json(StatusCode::BAD_REQUEST, format!("不支持的控制动作：{other}")),
    }
}

async fn api_users_manage(
    State(st): State<LanRouterState>,
    Json(req): Json<ManageConfigReq>,
) -> Response {
    match st.engine.manage_config(req) {
        Ok(resp) => ok_json(&resp),
        Err(e) => err_json(StatusCode::BAD_REQUEST, e.to_string()),
    }
}

// ---------- M2 REST 处理器（AI 日报 + 我的评论）----------

async fn api_ai_settings_get(State(st): State<LanRouterState>) -> Response {
    match st.engine.get_ai_settings() {
        Ok(resp) => ok_json(&resp),
        Err(e) => app_err_response(e),
    }
}

async fn api_ai_settings_post(
    State(st): State<LanRouterState>,
    Json(req): Json<SaveAiSettingsReq>,
) -> Response {
    match st.engine.save_ai_settings(req) {
        Ok(resp) => ok_json(&resp),
        Err(e) => app_err_response(e),
    }
}

async fn api_ai_test(State(st): State<LanRouterState>, Json(req): Json<TestAiReq>) -> Response {
    match st.engine.test_ai_connection(req).await {
        Ok(resp) => ok_json(&resp),
        Err(e) => err_json(StatusCode::BAD_REQUEST, e.to_string()),
    }
}

#[derive(Debug, Deserialize)]
struct SummaryQuery {
    name: Option<String>,
    date: Option<String>,
}

async fn api_ai_summary_get(
    State(st): State<LanRouterState>,
    Query(q): Query<SummaryQuery>,
) -> Response {
    let name = q.name.unwrap_or_default().trim().to_string();
    let date = q.date.unwrap_or_default().trim().to_string();
    if name.is_empty() || date.is_empty() {
        return err_json(StatusCode::BAD_REQUEST, "缺少 name 或 date 参数");
    }
    match st.engine.get_ai_summary(&name, &date) {
        Ok(resp) => ok_json(&resp),
        Err(e) => app_err_response(e),
    }
}

async fn api_ai_summary_post(
    State(st): State<LanRouterState>,
    Json(req): Json<GenerateSummaryReq>,
) -> Response {
    match st.engine.generate_ai_summary(req).await {
        Ok(resp) => ok_json(&resp),
        Err(e) => app_err_response(e),
    }
}

#[derive(Debug, Deserialize)]
struct MyRepliesQuery {
    q: Option<String>,
    to: Option<String>,
    before: Option<String>,
    before_key: Option<String>,
    limit: Option<usize>,
}

async fn api_my_replies(
    State(st): State<LanRouterState>,
    Query(q): Query<MyRepliesQuery>,
) -> Response {
    let req = MyRepliesQueryReq {
        q: q.q,
        to: q.to,
        before: q.before,
        before_key: q.before_key,
        limit: q.limit,
    };
    match st.engine.query_my_replies(req) {
        Ok(resp) => ok_json(&resp),
        Err(e) => app_err_response(e),
    }
}

async fn api_my_sync(State(st): State<LanRouterState>, Json(req): Json<MySyncReq>) -> Response {
    match st.engine.sync_my_replies(req) {
        Ok(resp) => ok_json(&resp),
        Err(e) => app_err_response(e),
    }
}

// ---------- 图片代理与白名单 ----------

#[derive(Debug, Deserialize)]
struct ImageQuery {
    u: Option<String>,
}

async fn api_image(State(st): State<LanRouterState>, Query(q): Query<ImageQuery>) -> Response {
    let url = q.u.unwrap_or_default();
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return err_json(StatusCode::BAD_REQUEST, "缺少图片地址参数 u");
    }

    match st.engine.fetch_protocol_image(trimmed).await {
        Ok(data) => {
            let ct = if data.content_type.trim().is_empty() {
                "application/octet-stream"
            } else {
                data.content_type.as_str()
            };
            Response::builder()
                .status(StatusCode::OK)
                .header(header::CONTENT_TYPE, ct)
                .header(header::CACHE_CONTROL, IMAGE_CACHE_CONTROL)
                .body(Body::from(data.bytes))
                .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
        }
        Err(ProtocolImageError::Forbidden(m)) => err_json(StatusCode::FORBIDDEN, m),
        Err(ProtocolImageError::NotFound(m)) => err_json(StatusCode::NOT_FOUND, m),
        Err(ProtocolImageError::Upstream(m)) => err_json(StatusCode::BAD_GATEWAY, m),
    }
}

// ---------- SSE 实时事件流 ----------

async fn api_events(
    State(st): State<LanRouterState>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let snap = st.engine.snapshot(1);
    let mut initial_events: Vec<Result<Event, Infallible>> = Vec::with_capacity(2);
    if let Ok(data) = serde_json::to_string(&snap.status) {
        initial_events.push(Ok(Event::default().event("status").data(data)));
    }
    if let Some(ref market) = snap.market {
        if let Ok(data) = serde_json::to_string(market) {
            initial_events.push(Ok(Event::default().event("market").data(data)));
        }
    }

    let live_stream = BroadcastStream::new(st.engine.subscribe()).filter_map(|item| async move {
        let Ok(ev) = item else {
            return None;
        };
        let mapped = match &ev {
            EngineEvent::History(items) => {
                serde_json::to_string(items).ok().map(|d| ("history", d))
            }
            EngineEvent::New(items) => serde_json::to_string(items).ok().map(|d| ("new", d)),
            EngineEvent::Status(status) => {
                serde_json::to_string(status).ok().map(|d| ("status", d))
            }
            EngineEvent::Market(market) => {
                serde_json::to_string(market).ok().map(|d| ("market", d))
            }
            EngineEvent::Config(cfg) => serde_json::to_string(cfg).ok().map(|d| ("config", d)),
            EngineEvent::Cleared => Some(("cleared", "{}".to_string())),
            EngineEvent::MySync(sync) => serde_json::to_string(sync).ok().map(|d| ("my_sync", d)),
            EngineEvent::DesktopChanged(_) | EngineEvent::Toast { .. } => None,
        };

        mapped.map(|(name, data)| Ok(Event::default().event(name).data(data)))
    });

    let combined = stream::iter(initial_events).chain(live_stream);
    Sse::new(combined).keep_alive(
        KeepAlive::new()
            .interval(Duration::from_secs(SSE_KEEPALIVE_SECONDS))
            .text("ping"),
    )
}

// ---------- 内嵌前端静态文件与 SPA 回退 ----------

/// 规范化静态资源相对路径；含目录穿越片段返回 `None`。
pub fn sanitize_static_path(uri_path: &str) -> Option<String> {
    let trimmed = uri_path.trim_start_matches('/');
    if trimmed.is_empty() {
        return Some("index.html".to_string());
    }
    if trimmed.contains('\\') {
        return None;
    }
    for seg in trimmed.split('/') {
        if seg == ".." {
            return None;
        }
    }
    Some(trimmed.to_string())
}

fn content_type_for(path: &str) -> String {
    let mime = mime_guess::from_path(path).first_or_octet_stream();
    let essence = mime.essence_str();
    match essence {
        "text/html" | "text/css" | "application/javascript" | "text/javascript"
        | "application/json" | "application/manifest+json" => {
            format!("{essence}; charset=utf-8")
        }
        _ => essence.to_string(),
    }
}

/// 根据请求路径查找内嵌前端资源；未知非 `/api/` 页面路由回退到 `index.html`。
pub fn resolve_embedded_asset(uri_path: &str) -> Option<(String, Vec<u8>, &'static str)> {
    let rel = sanitize_static_path(uri_path)?;

    if let Some(file) = EmbeddedWebDist::get(&rel) {
        let cache = if rel.starts_with("assets/") || rel.starts_with("fonts/") {
            "public, max-age=31536000, immutable"
        } else {
            "no-cache"
        };
        return Some((content_type_for(&rel), file.data.into_owned(), cache));
    }

    // 未命中的 API 路径或带扩展名的静态资产不回退 index.html
    if rel.starts_with("api/") || rel == "api" {
        return None;
    }
    let last_seg = rel.rsplit('/').next().unwrap_or("");
    if last_seg.contains('.') {
        return None;
    }

    EmbeddedWebDist::get("index.html").map(|file| {
        (
            "text/html; charset=utf-8".to_string(),
            file.data.into_owned(),
            "no-cache",
        )
    })
}

async fn serve_embedded_static(req: Request) -> Response {
    let path = req.uri().path();
    match resolve_embedded_asset(path) {
        Some((ctype, bytes, cache)) => Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, ctype)
            .header(header::CACHE_CONTROL, cache)
            .body(Body::from(bytes))
            .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response()),
        None => err_json(StatusCode::NOT_FOUND, "资源不存在"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::DataPaths;

    #[test]
    fn test_check_origin_strict_matching() {
        assert!(check_origin(
            Some("192.168.1.8:17777"),
            Some("http://192.168.1.8:17777")
        ));
        assert!(check_origin(
            Some("127.0.0.1:17777"),
            Some("HTTP://127.0.0.1:17777")
        ));
        assert!(check_origin(
            Some("diting.local:17777"),
            Some("https://diting.local:17777")
        ));

        // 缺 Origin、缺 Host 或跨站 Origin 必须一律拦截
        assert!(!check_origin(Some("127.0.0.1:17777"), None));
        assert!(!check_origin(Some("127.0.0.1:17777"), Some("")));
        assert!(!check_origin(None, Some("http://127.0.0.1:17777")));
        assert!(!check_origin(
            Some("127.0.0.1:17777"),
            Some("http://evil.example.com")
        ));
        assert!(!check_origin(
            Some("192.168.1.8:17777"),
            Some("http://192.168.1.8:17778")
        ));
    }

    #[test]
    fn test_private_ipv4_rank_and_detect_lan_ips() {
        assert_eq!(private_ipv4_rank(Ipv4Addr::new(192, 168, 1, 10)), Some(0));
        assert_eq!(private_ipv4_rank(Ipv4Addr::new(10, 0, 0, 5)), Some(1));
        assert_eq!(private_ipv4_rank(Ipv4Addr::new(172, 20, 10, 2)), Some(2));
        // 过滤回环、TUN 代理网段与公网地址
        assert_eq!(private_ipv4_rank(Ipv4Addr::new(127, 0, 0, 1)), None);
        assert_eq!(private_ipv4_rank(Ipv4Addr::new(198, 18, 0, 1)), None);
        assert_eq!(private_ipv4_rank(Ipv4Addr::new(169, 254, 1, 2)), None);
        assert_eq!(private_ipv4_rank(Ipv4Addr::new(8, 8, 8, 8)), None);

        // 实机探测不应返回回环地址
        for ip in detect_lan_ips() {
            let parsed: Ipv4Addr = ip.parse().expect("有效 IPv4");
            assert!(private_ipv4_rank(parsed).is_some());
        }
    }

    #[test]
    fn test_static_asset_and_spa_fallback() {
        let (ct, body, cache) = resolve_embedded_asset("/").expect("index.html 存在");
        assert!(ct.starts_with("text/html"));
        assert_eq!(cache, "no-cache");
        assert!(!body.is_empty());

        let (ct_spa, _, _) = resolve_embedded_asset("/summary").expect("SPA 路由回退 index.html");
        assert!(ct_spa.starts_with("text/html"));

        assert!(resolve_embedded_asset("/api/nonexistent").is_none());
        assert!(resolve_embedded_asset("/../../etc/passwd").is_none());
        assert!(resolve_embedded_asset("/assets/missing-file.js").is_none());
    }

    #[tokio::test]
    async fn test_lan_server_m1_and_m2_endpoints_and_guards() {
        let tmp = std::env::temp_dir().join(format!(
            "diting-lan-test-{}-{}",
            std::process::id(),
            rand::random::<u32>()
        ));
        let paths = DataPaths::from_root(&tmp, true);
        let engine = MonitorEngine::new(paths.clone(), true, 60).expect("初始化 mock 引擎");

        let mgr = LanServerManager::new(17777);
        assert!(!mgr.status().running);

        let probe = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = probe.local_addr().unwrap().port();
        drop(probe);

        let st = mgr
            .start(port, engine.clone(), "0.1.0")
            .await
            .expect("启动局域网服务");
        assert!(st.running);
        assert_eq!(st.port, port);
        assert!(!st.urls.is_empty());

        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let base = format!("http://127.0.0.1:{port}");
        let same_origin = format!("http://127.0.0.1:{port}");

        // 1. GET /api/snapshot 成功
        let snap = client
            .get(format!("{base}/api/snapshot?limit=5"))
            .send()
            .await
            .unwrap();
        assert_eq!(snap.status(), StatusCode::OK);
        let snap_json: Value = snap.json().await.unwrap();
        assert_eq!(snap_json["ok"], Value::Bool(true));

        // 2. POST 跨站 Origin 返回 403
        let bad_post = client
            .post(format!("{base}/api/control"))
            .header("Origin", "http://evil.example.com")
            .json(&json!({ "action": "stop" }))
            .send()
            .await
            .unwrap();
        assert_eq!(bad_post.status(), StatusCode::FORBIDDEN);

        // 3. POST 同源 Origin 放行
        let ok_post = client
            .post(format!("{base}/api/control"))
            .header("Origin", &same_origin)
            .json(&json!({ "action": "stop" }))
            .send()
            .await
            .unwrap();
        assert_eq!(ok_post.status(), StatusCode::OK);

        // 4. GET /img 非白名单域名返回 403
        let bad_img = client
            .get(format!("{base}/img?u=https%3A%2F%2Fevil.example.com%2Fa.png"))
            .send()
            .await
            .unwrap();
        assert_eq!(bad_img.status(), StatusCode::FORBIDDEN);

        // 5. M2 AI 设置接口联通（仅脱敏，不含明文 key）
        let ai_get = client
            .get(format!("{base}/api/ai/settings"))
            .send()
            .await
            .unwrap();
        assert_eq!(ai_get.status(), StatusCode::OK);
        let ai_json: Value = ai_get.json().await.unwrap();
        assert_eq!(ai_json["ok"], Value::Bool(true));
        assert!(ai_json["default_prompt"].as_str().is_some());

        // 6. M2 我的评论接口联通
        let my_get = client
            .get(format!("{base}/api/my/replies?limit=10"))
            .send()
            .await
            .unwrap();
        assert_eq!(my_get.status(), StatusCode::OK);
        let my_json: Value = my_get.json().await.unwrap();
        assert_eq!(my_json["ok"], Value::Bool(true));
        assert!(my_json["items"].is_array());

        // 7. 平滑停止
        let stopped = mgr.stop().await;
        assert!(!stopped.running);

        engine.shutdown();
    }
}
