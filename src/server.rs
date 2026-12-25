//! 本地 API 服务与调度循环。
//!
//! Lumen 的主界面是原生桌面窗口（`src/gui.rs`）；本模块只暴露仅供本机 CLI 与桌面界面使用的 REST API，
//! 不提供网页控制台，也不托管任何 HTML/JS 资源。HTTP 只监听 127.0.0.1。

use crate::core::{Core, ScheduleDraft};
use crate::guictl::GuiSignals;
use axum::extract::{Path as AxumPath, Request, State};
use axum::http::{Method, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::Local;
use serde_json::{Value, json};
use std::future::IntoFuture;
use std::net::{SocketAddr, TcpListener as StdTcpListener};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::sync::Notify;

#[derive(Clone)]
struct AppState {
    core: Arc<Mutex<Core>>,
    shutdown: Arc<Notify>,
    port: u16,
    /// 由图形界面进程启动后台服务时存在；无界面 `daemon` 模式下为 None。
    gui: Option<GuiSignals>,
}

fn lock_core(core: &Arc<Mutex<Core>>) -> MutexGuard<'_, Core> {
    core.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

struct ApiError {
    status: StatusCode,
    message: String,
}

impl ApiError {
    fn bad(message: impl Into<String>) -> Self {
        Self { status: StatusCode::BAD_REQUEST, message: message.into() }
    }

    fn conflict(message: impl Into<String>) -> Self {
        Self { status: StatusCode::CONFLICT, message: message.into() }
    }

    fn from_core(message: String) -> Self {
        let status = if message.contains("不存在") { StatusCode::NOT_FOUND } else { StatusCode::BAD_REQUEST };
        Self { status, message }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.status, Json(json!({"error": self.message}))).into_response()
    }
}

fn router(state: AppState) -> Router {
    Router::new()
        // 根路径只返回 JSON 说明；Lumen 没有网页控制台。
        .route("/", get(root))
        .route("/api/health", get(health))
        .route("/api/status", get(status))
        .route("/api/power", post(power))
        .route("/api/toggle", post(toggle))
        .route("/api/auto", post(auto_mode))
        .route("/api/brightness", post(brightness))
        .route("/api/color", post(color))
        .route("/api/refresh", post(refresh))
        .route("/api/reload", post(reload))
        .route("/api/gui/show", post(gui_show))
        .route("/api/schedules", post(add_schedule))
        .route("/api/schedules/{index}", axum::routing::patch(patch_schedule).put(update_schedule).delete(delete_schedule))
        .route("/api/shutdown", post(shutdown))
        .with_state(state)
}

async fn root() -> Json<Value> {
    Json(json!({
        "service": "lumen",
        "ok": true,
        "interface": "native-desktop",
        "message": "Lumen 使用原生桌面窗口与系统托盘，不提供网页控制台；此端口仅供本机命令行 API 使用。"
    }))
}

async fn health() -> Json<Value> {
    Json(json!({
        "ok": true,
        "service": "lumen",
        "version": env!("CARGO_PKG_VERSION"),
        "pid": std::process::id(),
    }))
}

async fn status(State(state): State<AppState>) -> Json<Value> {
    let core = lock_core(&state.core);
    Json(core.status_json(Local::now()))
}

async fn power(State(state): State<AppState>, Json(body): Json<Value>) -> Result<Json<Value>, ApiError> {
    let on = body.get("on").and_then(Value::as_bool).ok_or_else(|| ApiError::bad("缺少布尔字段 on"))?;
    let mut core = lock_core(&state.core);
    let now = Local::now();
    core.set_power_at(on, now);
    Ok(Json(core.status_json(Local::now())))
}

async fn toggle(State(state): State<AppState>) -> Json<Value> {
    let mut core = lock_core(&state.core);
    core.toggle_at(Local::now());
    Json(core.status_json(Local::now()))
}

async fn auto_mode(State(state): State<AppState>) -> Json<Value> {
    let mut core = lock_core(&state.core);
    core.clear_override_at(Local::now());
    Json(core.status_json(Local::now()))
}

async fn brightness(State(state): State<AppState>, Json(body): Json<Value>) -> Result<Json<Value>, ApiError> {
    let value = body.get("value").and_then(Value::as_i64).ok_or_else(|| ApiError::bad("缺少整数字段 value"))?;
    if !(1..=100).contains(&value) {
        return Err(ApiError::bad("亮度必须在 1 到 100 之间"));
    }
    let mut core = lock_core(&state.core);
    core.set_brightness_at(value as u8, Local::now()).map_err(ApiError::from_core)?;
    Ok(Json(core.status_json(Local::now())))
}

async fn color(State(state): State<AppState>, Json(body): Json<Value>) -> Result<Json<Value>, ApiError> {
    let value = body.get("value").and_then(Value::as_str).ok_or_else(|| ApiError::bad("缺少字符串字段 value"))?;
    let mut core = lock_core(&state.core);
    core.set_color_at(value, Local::now()).map_err(ApiError::from_core)?;
    Ok(Json(core.status_json(Local::now())))
}

async fn refresh(State(state): State<AppState>) -> Result<Json<Value>, ApiError> {
    let mut core = lock_core(&state.core);
    core.refresh_now().map_err(ApiError::from_core)?;
    Ok(Json(core.status_json(Local::now())))
}

async fn reload(State(state): State<AppState>) -> Json<Value> {
    let mut core = lock_core(&state.core);
    core.reload_now();
    Json(core.status_json(Local::now()))
}

async fn gui_show(State(state): State<AppState>) -> Result<Json<Value>, ApiError> {
    let Some(gui) = state.gui.as_ref() else {
        return Err(ApiError::conflict(
            "当前运行的是无界面后台进程，没有可显示的桌面窗口；请先执行 `lumen stop`，再用 `lumen` 启动桌面界面。",
        ));
    };
    gui.request_show();
    Ok(Json(json!({"ok": true, "message": "已请求显示 Lumen 桌面窗口"})))
}

async fn add_schedule(State(state): State<AppState>, Json(body): Json<Value>) -> Result<Json<Value>, ApiError> {
    let draft: ScheduleDraft = serde_json::from_value(body)
        .map_err(|e| ApiError::bad(format!("定时规则参数无效：{e}")))?;
    let mut core = lock_core(&state.core);
    core.add_schedule_at(draft, Local::now()).map_err(ApiError::from_core)?;
    Ok(Json(core.status_json(Local::now())))
}

async fn patch_schedule(
    State(state): State<AppState>,
    AxumPath(index): AxumPath<usize>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let enabled = body.get("enabled").and_then(Value::as_bool).ok_or_else(|| ApiError::bad("缺少布尔字段 enabled"))?;
    let mut core = lock_core(&state.core);
    core.set_schedule_enabled_at(index, enabled, Local::now()).map_err(ApiError::from_core)?;
    Ok(Json(core.status_json(Local::now())))
}

async fn update_schedule(
    State(state): State<AppState>,
    AxumPath(index): AxumPath<usize>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let draft: ScheduleDraft = serde_json::from_value(body)
        .map_err(|e| ApiError::bad(format!("定时规则参数无效：{e}")))?;
    let mut core = lock_core(&state.core);
    core.update_schedule_at(index, draft, Local::now()).map_err(ApiError::from_core)?;
    Ok(Json(core.status_json(Local::now())))
}

async fn delete_schedule(State(state): State<AppState>, AxumPath(index): AxumPath<usize>) -> Result<Json<Value>, ApiError> {
    let mut core = lock_core(&state.core);
    core.remove_schedule_at(index, Local::now()).map_err(ApiError::from_core)?;
    Ok(Json(core.status_json(Local::now())))
}

async fn shutdown(State(state): State<AppState>) -> Json<Value> {
    // 不用阻塞等 Core 锁：即使调度线程正卡在后端 I/O 上，退出信号也要立刻发出。
    if let Ok(mut core) = state.core.try_lock() {
        if state.gui.is_some() {
            core.log("收到退出指令，Lumen 正在关闭桌面界面与后台服务");
        } else {
            core.log_shutdown_requested();
        }
    }
    if let Some(gui) = state.gui.as_ref() {
        gui.request_quit();
    }
    state.shutdown.notify_one();
    Json(json!({"ok": true, "message": "Lumen 正在停止"}))
}

async fn wait_for_shutdown(shutdown: Arc<Notify>, gui: Option<GuiSignals>) {
    match gui {
        Some(gui) => loop {
            tokio::select! {
                _ = shutdown.notified() => break,
                _ = tokio::time::sleep(Duration::from_millis(120)) => {
                    if gui.quit_requested() {
                        break;
                    }
                }
            }
        },
        None => shutdown.notified().await,
    }
}

async fn serve_on(listener: TcpListener, core: Arc<Mutex<Core>>, gui: Option<GuiSignals>) -> Result<(), String> {
    let port = listener.local_addr().map(|a| a.port()).unwrap_or(0);
    let state = AppState { core: core.clone(), shutdown: Arc::new(Notify::new()), port, gui: gui.clone() };
    // 本地 API 防护：拒绝非回环 Host 与跨站写请求。虽然没有网页控制台，仍防止其它网页借浏览器操作灯光。
    let app = router(state.clone()).layer(middleware::from_fn_with_state(state.clone(), request_guard));
    let shutdown_signal = state.shutdown.clone();
    let shutdown_future = wait_for_shutdown(shutdown_signal, gui.clone());
    let server = axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_future)
        .into_future();
    tokio::pin!(server);

    let scheduler_core = core.clone();
    let scheduler = tokio::spawn(async move {
        let mut ticker = tokio::time::interval(Duration::from_millis(300));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            ticker.tick().await;
            {
                let mut guard = lock_core(&scheduler_core);
                guard.tick();
            }
        }
    });

    let result: Result<(), String> = tokio::select! {
        res = &mut server => res.map_err(|e| format!("HTTP 服务异常退出：{e}")),
        _ = tokio::signal::ctrl_c() => {
            {
                let mut guard = lock_core(&core);
                guard.log_console_stop();
            }
            if let Some(gui) = gui.as_ref() {
                gui.request_quit();
            }
            state.shutdown.notify_one();
            tokio::time::sleep(Duration::from_millis(180)).await;
            Ok(())
        }
    };
    scheduler.abort();
    result
}

/// 无界面守护进程模式：绑定端口并运行 API + 调度循环，直到 /api/shutdown 或 Ctrl+C。
pub async fn run(core: Arc<Mutex<Core>>, port: u16) -> Result<(), String> {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let listener = TcpListener::bind(addr).await.map_err(|e| {
        format!("无法监听 http://{addr}：{e}。端口可能已被占用，请关闭占用程序或在配置中修改 server.port。")
    })?;
    serve_on(listener, core, None).await
}

/// 供原生桌面界面使用：先同步绑定端口（失败能立刻返回给调用方），再在后台线程运行 API 与调度循环。
pub fn spawn_gui_backend(core: Arc<Mutex<Core>>, port: u16, gui: GuiSignals) -> Result<JoinHandle<()>, String> {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let std_listener = StdTcpListener::bind(addr).map_err(|e| {
        format!("无法监听 127.0.0.1:{port}：{e}。端口可能已被占用，请关闭其它 Lumen 实例或在配置中修改 server.port。")
    })?;
    std_listener.set_nonblocking(true).map_err(|e| format!("无法设置监听 socket 为非阻塞：{e}"))?;
    let handle = std::thread::Builder::new()
        .name("lumen-api".to_string())
        .spawn(move || {
            let runtime = match tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build() {
                Ok(rt) => rt,
                Err(e) => {
                    eprintln!("Lumen 后台服务启动失败：无法创建异步运行时：{e}");
                    return;
                }
            };
            let result = runtime.block_on(async move {
                let listener = TcpListener::from_std(std_listener).map_err(|e| format!("初始化本地监听失败：{e}"))?;
                serve_on(listener, core, Some(gui)).await
            });
            if let Err(e) = result {
                eprintln!("Lumen 后台服务异常退出：{e}");
            }
        })
        .map_err(|e| format!("无法创建后台服务线程：{e}"))?;
    Ok(handle)
}

fn allowed_hosts(port: u16) -> Vec<String> {
    vec![format!("127.0.0.1:{port}"), format!("localhost:{port}")]
}

fn allowed_origins(port: u16) -> Vec<String> {
    vec![format!("http://127.0.0.1:{port}"), format!("http://localhost:{port}")]
}

fn host_allowed(host: &str, port: u16) -> bool {
    let host = host.trim().to_ascii_lowercase();
    allowed_hosts(port).iter().any(|h| h == &host)
}

async fn request_guard(State(state): State<AppState>, req: Request, next: Next) -> Response {
    let path = req.uri().path();
    if path == "/api" || path.starts_with("/api/") {
        let host = req.headers().get(header::HOST).and_then(|v| v.to_str().ok()).unwrap_or("");
        if !host_allowed(host, state.port) {
            return (
                StatusCode::FORBIDDEN,
                Json(json!({"error": "仅允许通过本机回环地址访问 Lumen API"})),
            )
                .into_response();
        }
        if !matches!(*req.method(), Method::GET | Method::HEAD | Method::OPTIONS) {
            let origins = allowed_origins(state.port);
            if let Some(origin) = req.headers().get(header::ORIGIN).and_then(|v| v.to_str().ok()) {
                if !origins.iter().any(|o| o == origin) {
                    return (
                        StatusCode::FORBIDDEN,
                        Json(json!({"error": "拒绝跨站写请求：请从 Lumen 桌面界面或 lumen 命令行操作"})),
                    )
                        .into_response();
                }
            }
            if let Some(site) = req.headers().get("sec-fetch-site").and_then(|v| v.to_str().ok()) {
                if !matches!(site, "same-origin" | "none") {
                    return (
                        StatusCode::FORBIDDEN,
                        Json(json!({"error": "拒绝跨站写请求：请从 Lumen 桌面界面或 lumen 命令行操作"})),
                    )
                        .into_response();
                }
            }
        }
    }
    next.run(req).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_guard_allows_only_loopback_hosts() {
        assert!(host_allowed("127.0.0.1:47821", 47821));
        assert!(host_allowed("LOCALHOST:47821", 47821));
        assert!(!host_allowed("evil.example:47821", 47821));
        assert!(!host_allowed("127.0.0.1:47822", 47821));
        assert!(!host_allowed("", 47821));
    }

    #[test]
    fn origin_allow_list_is_exact_loopback_web_origin() {
        let origins = allowed_origins(47821);
        assert!(origins.iter().any(|o| o == "http://127.0.0.1:47821"));
        assert!(origins.iter().any(|o| o == "http://localhost:47821"));
        assert!(!origins.iter().any(|o| o == "https://evil.example"));
        assert!(!origins.iter().any(|o| o == "http://127.0.0.1:47821.evil.example"));
    }
}
