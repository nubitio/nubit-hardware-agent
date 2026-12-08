#![cfg_attr(
    all(target_os = "windows", not(debug_assertions)),
    windows_subsystem = "windows"
)]

mod config;
mod config_store;
mod icon;
mod logs;
mod panel;
mod paths;
mod printer;
mod scale;
mod system_printer;
mod tray;
mod update;

use axum::{
    body::Bytes,
    extract::{Query, State},
    http::{header, HeaderValue, Method, StatusCode},
    response::{IntoResponse, Json, Response},
    routing::get,
    Router,
};
use serde_json::{json, Value};
use std::{
    future::Future,
    sync::{Arc, OnceLock},
    time::Duration,
};
use tracing::info;

use config_store::{AgentConfigUpdate, ConfigStore, ConfigStoreError};
use printer::PrinterManager;
use scale::{ScaleError, ScaleManager, SUPPORTED_PROTOCOLS};

#[derive(Clone)]
struct AppState {
    config_store: Arc<ConfigStore>,
    printer: Arc<PrinterManager>,
    scale: Arc<ScaleManager>,
    tray: Arc<tray::TrayHandle>,
    updater: Arc<update::Updater>,
    /// Port the HTTP server is bound to; differs from the config after an unapplied change.
    listening_port: u16,
    /// Set when the HTTP server could not start; the tray and the panel show it.
    server_error: Arc<OnceLock<String>>,
    version: &'static str,
}

fn main() {
    // Fix the executable's path before anything can move it.
    paths::exe_path();

    // The updater runs a downloaded build with this flag before installing it.
    if std::env::args().any(|arg| arg == "--version") {
        println!("{}", update::version_line(env!("CARGO_PKG_VERSION")));
        return;
    }

    let log_guard = init_tracing();

    let config_store = Arc::new(ConfigStore::load());
    let scale = Arc::new(ScaleManager::new(Arc::clone(&config_store)));

    let tray = Arc::new(tray::TrayHandle::default());
    let state = AppState {
        printer: Arc::new(PrinterManager::new(Arc::clone(&config_store))),
        scale,
        updater: update::Updater::start(Arc::clone(&config_store), Arc::clone(&tray)),
        tray,
        listening_port: config_store.get().port,
        server_error: Arc::default(),
        config_store,
        version: env!("CARGO_PKG_VERSION"),
    };

    // `--panel` opens the panel on start (used when restarting from it); `--panel=balanza`
    // opens it on that section.
    let open_panel = std::env::args().find_map(|arg| {
        let section = arg.strip_prefix("--panel")?;
        Some(panel::Section::from_arg(section.trim_start_matches('=')))
    });
    let exit_code = tray::run(state, open_panel);

    // Dropping the guard writes out the log lines still queued.
    drop(log_guard);
    std::process::exit(exit_code);
}

fn init_tracing() -> tracing_appender::non_blocking::WorkerGuard {
    let filter = std::env::var("RUST_LOG").unwrap_or_else(|_| "nubit_hardware_agent=info".into());
    let log_dir = paths::log_dir();
    let _ = std::fs::create_dir_all(&log_dir);

    let log = logs::RotatingLog::new(log_dir.join(paths::LOG_FILE_NAME), logs::MAX_LOG_BYTES);
    let (non_blocking, guard) = tracing_appender::non_blocking(log);

    // Local time with its UTC offset: the people reading this file are at the machine.
    tracing_subscriber::fmt()
        .with_timer(tracing_subscriber::fmt::time::ChronoLocal::rfc_3339())
        .with_env_filter(filter)
        .with_ansi(false)
        .with_writer(non_blocking)
        .init();

    guard
}

pub(crate) async fn run_server(
    state: AppState,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> std::io::Result<()> {
    let port = state.listening_port;
    let app = Router::new()
        .route("/health", get(health))
        .route("/config", get(get_config).put(put_config))
        .route("/printers", get(list_printers))
        .route("/print", axum::routing::post(print_raw))
        .route("/scale/protocols", get(list_scale_protocols))
        .route("/scale/ports", get(list_scale_ports))
        .route("/scale/status", get(scale_status))
        .route("/scale/weight", get(scale_weight))
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            cors_and_pna,
        ))
        .with_state(state);

    let addr = format!("127.0.0.1:{port}");
    let listener = bind_with_retry(&addr).await?;
    info!("nubit-hardware-agent listening on http://{addr}");

    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown)
        .await
}

/// Whether the program holding `port` is another copy of this agent.
pub(crate) async fn another_agent_on(port: u16) -> bool {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let probe = async {
        let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port)).await?;
        let request =
            format!("GET /health HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n");
        stream.write_all(request.as_bytes()).await?;
        let mut body = Vec::new();
        stream.take(16 * 1024).read_to_end(&mut body).await?;
        std::io::Result::Ok(body)
    };
    match tokio::time::timeout(Duration::from_secs(2), probe).await {
        Ok(Ok(body)) => {
            let text = String::from_utf8_lossy(&body);
            text.contains("\"config_path\"") && text.contains("\"services\"")
        }
        _ => false,
    }
}

/// A restart starts the new process before the old one has released the port, so give
/// the previous instance a few seconds to go away before giving up.
async fn bind_with_retry(addr: &str) -> std::io::Result<tokio::net::TcpListener> {
    const ATTEMPTS: u32 = 20;
    let mut attempt = 1;
    loop {
        match tokio::net::TcpListener::bind(addr).await {
            Ok(listener) => return Ok(listener),
            Err(err) if err.kind() == std::io::ErrorKind::AddrInUse && attempt < ATTEMPTS => {
                attempt += 1;
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
            Err(err) => return Err(err),
        }
    }
}

/// Rejects requests a browser makes on behalf of a page that is not allowed, and answers
/// CORS and Private Network Access for the ones that are.
async fn cors_and_pna(
    State(state): State<AppState>,
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    let headers = req.headers();

    // A page on another domain can point its name at 127.0.0.1 (DNS rebinding); it then
    // arrives with that domain as Host.
    let host = headers.get(header::HOST).and_then(|v| v.to_str().ok());
    if host.is_some_and(|host| !is_loopback_host(host)) {
        return forbidden("Host not allowed");
    }

    let origin = headers
        .get(header::ORIGIN)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let allowed = state.config_store.get().allowed_origins;
    if let Some(origin) = &origin {
        if !origin_allowed(&allowed, origin) {
            tracing::warn!("Rejected request from origin {origin}: not in allowed_origins");
            // The page may read this refusal (and nothing else), so the app can tell
            // "this site is not allowed" from "the agent is not installed".
            let mut response =
                forbidden("Origin not allowed. Add it to allowed_origins in the agent.");
            let h = response.headers_mut();
            if let Ok(value) = HeaderValue::from_str(origin) {
                h.insert("Access-Control-Allow-Origin", value);
                h.insert(header::VARY, HeaderValue::from_static("Origin"));
            }
            h.insert(
                "Access-Control-Allow-Private-Network",
                HeaderValue::from_static("true"),
            );
            return response;
        }
    }

    let mut response = if req.method() == Method::OPTIONS {
        let mut res = StatusCode::NO_CONTENT.into_response();
        let h = res.headers_mut();
        h.insert(
            "Access-Control-Allow-Methods",
            HeaderValue::from_static("GET, PUT, POST, OPTIONS"),
        );
        h.insert(
            "Access-Control-Allow-Headers",
            HeaderValue::from_static("*"),
        );
        res
    } else {
        next.run(req).await
    };

    let h = response.headers_mut();
    // With a list, echo the caller's origin rather than `*`.
    let allow_origin = match origin {
        Some(origin) if !allowed.is_empty() => {
            h.insert(header::VARY, HeaderValue::from_static("Origin"));
            HeaderValue::from_str(&origin).unwrap_or(HeaderValue::from_static("null"))
        }
        _ => HeaderValue::from_static("*"),
    };
    h.insert("Access-Control-Allow-Origin", allow_origin);
    h.insert(
        "Access-Control-Allow-Private-Network",
        HeaderValue::from_static("true"),
    );
    response
}

fn forbidden(message: &str) -> Response {
    (StatusCode::FORBIDDEN, Json(json!({ "error": message }))).into_response()
}

/// `127.0.0.1`, `localhost` or `[::1]`, with or without a port.
fn is_loopback_host(host: &str) -> bool {
    let name = match host.rsplit_once(':') {
        Some((name, port)) if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) => name,
        _ => host,
    };
    name == "127.0.0.1" || name == "[::1]" || name.eq_ignore_ascii_case("localhost")
}

/// An empty list allows every origin.
fn origin_allowed(allowed: &[String], origin: &str) -> bool {
    allowed.is_empty()
        || allowed
            .iter()
            .any(|pattern| origin_matches(pattern, origin))
}

/// `https://app.example.com` matches that origin alone. `https://*.example.com` matches
/// every subdomain, at any depth, with the same scheme and port; not `example.com` itself.
fn origin_matches(pattern: &str, origin: &str) -> bool {
    let origin = origin.trim_end_matches('/').to_ascii_lowercase();
    let pattern = pattern.to_ascii_lowercase();

    let Some((scheme, domain)) = pattern.split_once("://*.") else {
        return pattern == origin;
    };
    let Some((origin_scheme, origin_host)) = origin.split_once("://") else {
        return false;
    };
    let Some(subdomain) = origin_host
        .strip_suffix(domain)
        .and_then(|rest| rest.strip_suffix('.'))
    else {
        return false;
    };
    origin_scheme == scheme
        && !subdomain.is_empty()
        && subdomain
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.')
}

async fn health(State(state): State<AppState>) -> Json<Value> {
    let scale_status = state.scale.status();
    Json(json!({
        "status": "ok",
        "version": state.version,
        "config_path": state.config_store.path().display().to_string(),
        "services": {
            "printer": { "available": true },
            "scale": {
                "enabled": scale_status.enabled,
                "connected": scale_status.connected,
                "protocol": scale_status.protocol,
                "port": scale_status.port,
            }
        }
    }))
}

async fn get_config(State(state): State<AppState>) -> Json<Value> {
    Json(json!({
        "config": state.config_store.get(),
        "path": state.config_store.path().display().to_string(),
    }))
}

async fn put_config(
    State(state): State<AppState>,
    Json(update): Json<AgentConfigUpdate>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    // Same checks as the panel: this endpoint is reachable from web pages.
    let saved = state
        .config_store
        .update(|current| update.merge_into(current).normalized());

    match saved {
        Ok(path) => {
            state.scale.reload();
            state.tray.send(tray::AgentCommand::ConfigChanged);
            Ok(Json(json!({
                "ok": true,
                "path": path.display().to_string(),
                "config": state.config_store.get(),
                "message": "Configuración guardada.",
            })))
        }
        Err(ConfigStoreError::Io(err)) => Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": err.to_string() })),
        )),
        Err(err) => Err((
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": err.to_string() })),
        )),
    }
}

async fn list_printers(State(state): State<AppState>) -> Json<Value> {
    // Listing runs OS commands; keep it off the async workers.
    let printer = Arc::clone(&state.printer);
    let printers = tokio::task::spawn_blocking(move || printer.list())
        .await
        .unwrap_or_default();
    Json(json!({
        "printers": printers,
        "named": state.config_store.get().printers,
    }))
}

#[derive(serde::Deserialize)]
struct PrintTarget {
    /// An extra printer's name. Absent: the main printer.
    printer: Option<String>,
}

async fn print_raw(
    State(state): State<AppState>,
    Query(target): Query<PrintTarget>,
    body: Bytes,
) -> Result<StatusCode, (StatusCode, Json<Value>)> {
    state.updater.activity.touch();
    if body.is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "empty body" })),
        ));
    }

    let name = target.printer.filter(|name| !name.trim().is_empty());
    let printer = Arc::clone(&state.printer);
    let result = tokio::task::spawn_blocking(move || printer.print_on(name.as_deref(), &body))
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
        .and_then(|printed| {
            printed.map_err(|e| {
                let status = match e {
                    printer::PrinterError::UnknownPrinter(_) => StatusCode::NOT_FOUND,
                    _ => StatusCode::INTERNAL_SERVER_ERROR,
                };
                (status, e.to_string())
            })
        });
    result.map_err(|(status, message)| {
        tracing::error!("Print error: {message}");
        (status, Json(json!({ "error": message })))
    })?;

    Ok(StatusCode::NO_CONTENT)
}

async fn list_scale_protocols() -> Json<Value> {
    Json(json!({ "protocols": SUPPORTED_PROTOCOLS }))
}

async fn list_scale_ports(State(state): State<AppState>) -> Json<Value> {
    Json(json!({ "ports": state.scale.list_ports() }))
}

async fn scale_status(State(state): State<AppState>) -> Json<Value> {
    Json(json!(state.scale.status()))
}

async fn scale_weight(
    State(state): State<AppState>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    state.updater.activity.touch();
    match state.scale.weight() {
        Ok(reading) => Ok(Json(json!(reading))),
        Err(ScaleError::Disabled) => Err((
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": ScaleError::Disabled.to_string() })),
        )),
        Err(ScaleError::NoReading) => {
            let status = state.scale.status();
            Ok(Json(json!({
                "kg": null,
                "value": null,
                "stable": false,
                "connected": status.connected,
                "protocol": status.protocol,
                "port": status.port,
                "last_error": status.last_error,
                "raw": null,
                "updated_at_ms": 0,
            })))
        }
        Err(err) => Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": err.to_string() })),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_loopback_hosts_pass() {
        for host in [
            "127.0.0.1:8765",
            "127.0.0.1",
            "localhost:8765",
            "LOCALHOST",
            "[::1]:8765",
        ] {
            assert!(is_loopback_host(host), "{host}");
        }
        for host in [
            "evil.example:8765",
            "127.0.0.1.evil.example",
            "192.168.1.5:8765",
            "",
        ] {
            assert!(!is_loopback_host(host), "{host}");
        }
    }

    #[test]
    fn origin_list_is_enforced_only_when_set() {
        assert!(origin_allowed(&[], "https://anything.example"));
        let allowed = vec!["https://app.example.com".to_string()];
        assert!(origin_allowed(&allowed, "https://app.example.com"));
        assert!(!origin_allowed(&allowed, "https://app.example.com.evil.io"));
        assert!(!origin_allowed(&allowed, "http://app.example.com"));
        assert!(!origin_allowed(&allowed, "null"));
    }

    #[test]
    fn wildcard_origins_match_subdomains_only() {
        let allowed = vec!["https://*.nubit.pe".to_string()];
        for origin in [
            "https://erp.nubit.pe",
            "https://ERP.Nubit.pe",
            "https://tienda.clientes.nubit.pe",
        ] {
            assert!(origin_allowed(&allowed, origin), "{origin}");
        }
        for origin in [
            "https://nubit.pe",
            "http://erp.nubit.pe",
            "https://erp.nubit.pe:8443",
            "https://evilnubit.pe",
            "https://nubit.pe.evil.io",
            "https://erp.nubit.pe.evil.io",
            "https://evil.io/.nubit.pe",
            "https://.nubit.pe",
            "null",
        ] {
            assert!(!origin_allowed(&allowed, origin), "{origin}");
        }

        let with_port = vec!["http://*.localhost:5173".to_string()];
        assert!(origin_allowed(&with_port, "http://app.localhost:5173"));
        assert!(!origin_allowed(&with_port, "http://app.localhost"));
    }
}
