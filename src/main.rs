#![cfg_attr(
    all(target_os = "windows", not(debug_assertions)),
    windows_subsystem = "windows"
)]

mod config;
mod config_store;
mod icon;
mod paths;
mod printer;
mod scale;
mod system_printer;
mod tray;

use axum::{
    body::Bytes,
    extract::State,
    http::{HeaderValue, Method, StatusCode},
    response::{IntoResponse, Json, Response},
    routing::get,
    Router,
};
use serde_json::{json, Value};
use std::{future::Future, sync::Arc};
use subtle::ConstantTimeEq;
use tower_http::limit::RequestBodyLimitLayer;
use tracing::info;

use config_store::{AgentConfigUpdate, ConfigStore, ConfigStoreError};
use printer::PrinterManager;
use scale::{ScaleError, ScaleManager, SUPPORTED_PROTOCOLS};

#[derive(Clone)]
struct AppState {
    config_store: Arc<ConfigStore>,
    printer: Arc<PrinterManager>,
    scale: Arc<ScaleManager>,
    version: &'static str,
    auth: Arc<AuthToken>,
}

struct AuthToken {
    value: String,
}

impl AuthToken {
    fn load(config_store: &ConfigStore) -> Result<Self, ConfigStoreError> {
        let config = config_store.get();
        if config.agent_token.len() == 64
            && config
                .agent_token
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit())
        {
            return Ok(Self {
                value: config.agent_token,
            });
        }

        let mut bytes = [0_u8; 32];
        rand::RngCore::fill_bytes(&mut rand::rngs::OsRng, &mut bytes);
        let value = bytes
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        let mut config = config_store.get();
        config.agent_token = value.clone();
        let path = config_store.save(config)?;
        tracing::info!(
            "Created pairing token in {} (retrieve it through the local tray/installer)",
            path.display()
        );
        Ok(Self { value })
    }
}

fn main() {
    init_tracing();

    let config_store = Arc::new(ConfigStore::load());
    let auth = match AuthToken::load(&config_store) {
        Ok(auth) => Arc::new(auth),
        Err(err) => {
            tracing::error!("Unable to initialize pairing token: {err}");
            return;
        }
    };
    let scale = Arc::new(ScaleManager::new(Arc::clone(&config_store)));

    let state = AppState {
        printer: Arc::new(PrinterManager::new(Arc::clone(&config_store))),
        scale,
        config_store,
        version: env!("CARGO_PKG_VERSION"),
        auth,
    };

    tray::run(state);
}

fn init_tracing() {
    let filter = std::env::var("RUST_LOG").unwrap_or_else(|_| "efact_hardware_agent=info".into());
    let log_dir = paths::log_dir();
    let _ = std::fs::create_dir_all(&log_dir);

    let file_appender = tracing_appender::rolling::never(log_dir, "agent.log");
    let (non_blocking, guard) = tracing_appender::non_blocking(file_appender);

    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_ansi(false)
        .with_writer(non_blocking)
        .init();

    std::mem::forget(guard);
}

pub(crate) async fn run_server(
    state: AppState,
    port: u16,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> std::io::Result<()> {
    let app = Router::new()
        .route("/health", get(health))
        .route("/config", get(get_config).put(put_config))
        .route("/printers", get(list_printers))
        .route("/print", axum::routing::post(print_raw))
        .route("/scale/protocols", get(list_scale_protocols))
        .route("/scale/ports", get(list_scale_ports))
        .route("/scale/status", get(scale_status))
        .route("/scale/weight", get(scale_weight))
        .layer(RequestBodyLimitLayer::new(1024 * 1024))
        .layer(axum::middleware::from_fn_with_state(
            Arc::clone(&state.auth),
            authenticate,
        ))
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            cors_and_pna,
        ))
        .with_state(state);

    let addr = format!("127.0.0.1:{port}");
    info!("efact-hardware-agent listening on http://{addr}");

    let listener = tokio::net::TcpListener::bind(&addr).await?;
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown)
        .await
        .unwrap();

    Ok(())
}

async fn authenticate(
    State(token): State<Arc<AuthToken>>,
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    let protected = (req.method() == Method::PUT && req.uri().path() == "/config")
        || (req.method() == Method::POST && req.uri().path() == "/print");
    if !protected {
        return next.run(req).await;
    }
    let supplied = req
        .headers()
        .get("X-Agent-Token")
        .and_then(|value| value.to_str().ok());
    let Some(supplied) = supplied else {
        tracing::warn!(method = %req.method(), path = %req.uri().path(), result = "missing_token", "Authentication rejected");
        return StatusCode::UNAUTHORIZED.into_response();
    };
    if supplied
        .as_bytes()
        .ct_eq(token.value.as_bytes())
        .unwrap_u8()
        != 1
    {
        tracing::warn!(method = %req.method(), path = %req.uri().path(), result = "invalid_token", "Authentication rejected");
        return StatusCode::FORBIDDEN.into_response();
    }
    tracing::info!(method = %req.method(), path = %req.uri().path(), result = "authenticated", "Authenticated request");
    next.run(req).await
}

async fn cors_and_pna(
    State(state): State<AppState>,
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    let origin = req
        .headers()
        .get("Origin")
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);
    if let Some(ref origin) = origin {
        if !state
            .config_store
            .get()
            .allowed_origins
            .iter()
            .any(|allowed| allowed == origin)
        {
            tracing::warn!(method = %req.method(), path = %req.uri().path(), result = "origin_rejected", "Origin rejected");
            return StatusCode::FORBIDDEN.into_response();
        }
    }
    let is_preflight = req.method() == Method::OPTIONS;

    if is_preflight {
        let mut res = StatusCode::NO_CONTENT.into_response();
        let h = res.headers_mut();
        if let Some(origin) = origin
            .as_ref()
            .and_then(|value| HeaderValue::from_str(value).ok())
        {
            h.insert("Access-Control-Allow-Origin", origin);
        }
        h.insert(
            "Access-Control-Allow-Methods",
            HeaderValue::from_static("GET, PUT, POST, OPTIONS"),
        );
        h.insert(
            "Access-Control-Allow-Headers",
            HeaderValue::from_static("Content-Type, X-Agent-Token"),
        );
        h.insert(
            "Access-Control-Allow-Private-Network",
            HeaderValue::from_static("true"),
        );
        return res;
    }

    let mut response = next.run(req).await;
    let h = response.headers_mut();
    if let Some(origin) = origin
        .as_ref()
        .and_then(|value| HeaderValue::from_str(value).ok())
    {
        h.insert("Access-Control-Allow-Origin", origin);
    }
    h.insert(
        "Access-Control-Allow-Private-Network",
        HeaderValue::from_static("true"),
    );
    response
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
    let mut config = serde_json::to_value(state.config_store.get()).expect("config serializes");
    config
        .as_object_mut()
        .expect("config is an object")
        .remove("agent_token");
    Json(json!({
        "config": config,
        "path": state.config_store.path().display().to_string(),
    }))
}

async fn put_config(
    State(state): State<AppState>,
    Json(update): Json<AgentConfigUpdate>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let current = state.config_store.get();
    let next = update.merge_into(current);

    if let Err(error) = validate_config(&next) {
        return Err((StatusCode::BAD_REQUEST, Json(json!({ "error": error }))));
    }

    match state.config_store.save(next) {
        Ok(path) => {
            state.scale.reload();
            Ok(Json(json!({
                "ok": true,
                "path": path.display().to_string(),
                "config": public_config(&state.config_store.get()),
                "message": "Configuración guardada. La balanza se reconectó con los nuevos parámetros.",
            })))
        }
        Err(ConfigStoreError::Io(err)) => Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": err.to_string() })),
        )),
        Err(ConfigStoreError::Serialize(err)) => Err((
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": err.to_string() })),
        )),
        Err(ConfigStoreError::Parse(err)) => Err((
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": err.to_string() })),
        )),
    }
}

fn validate_config(config: &config::AgentConfig) -> Result<(), &'static str> {
    if config.allowed_origins.len() > 20
        || config.allowed_origins.iter().any(|origin| {
            origin.len() > 512
                || origin == "*"
                || !(origin.starts_with("http://") || origin.starts_with("https://"))
        })
    {
        return Err("allowed_origins must contain up to 20 explicit http(s) origins");
    }
    if config.tray_icon.len() > 16
        || !["auto", "color", "dark", "light"].contains(&config.tray_icon.as_str())
    {
        return Err("tray_icon must be auto, color, dark, or light");
    }
    if config.printer.chunk_size == 0 || config.printer.chunk_size > 65_536 {
        return Err("printer.chunk_size must be between 1 and 65536");
    }
    if config.scale.protocol.len() > 64
        || !SUPPORTED_PROTOCOLS
            .iter()
            .any(|protocol| protocol.id == config.scale.protocol)
    {
        return Err("scale.protocol is not supported");
    }
    Ok(())
}

fn public_config(config: &config::AgentConfig) -> Value {
    let mut value = serde_json::to_value(config).expect("config serializes");
    value
        .as_object_mut()
        .expect("config is an object")
        .remove("agent_token");
    value
}

#[cfg(test)]
#[allow(clippy::items_after_test_module)]
mod tests {
    use super::*;
    use axum::{body::Body, http::Request, routing::put};
    use tower::ServiceExt;

    fn protected_app() -> Router {
        let token = Arc::new(AuthToken {
            value: "a".repeat(64),
        });
        Router::new()
            .route("/config", put(|| async { StatusCode::NO_CONTENT }))
            .layer(axum::middleware::from_fn_with_state(token, authenticate))
    }

    #[tokio::test]
    async fn protected_endpoint_rejects_missing_token() {
        let response = protected_app()
            .oneshot(Request::put("/config").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn protected_endpoint_rejects_wrong_token() {
        let response = protected_app()
            .oneshot(
                Request::put("/config")
                    .header("X-Agent-Token", "b".repeat(64))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn protected_endpoint_accepts_pairing_token() {
        let response = protected_app()
            .oneshot(
                Request::put("/config")
                    .header("X-Agent-Token", "a".repeat(64))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NO_CONTENT);
    }

    #[tokio::test]
    async fn request_body_limit_returns_payload_too_large() {
        let app = Router::new()
            .route(
                "/print",
                axum::routing::post(|_: Bytes| async { StatusCode::NO_CONTENT }),
            )
            .layer(RequestBodyLimitLayer::new(1024 * 1024));
        let response = app
            .oneshot(
                Request::post("/print")
                    .body(Body::from(vec![0_u8; 1024 * 1024 + 1]))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
    }

    #[test]
    fn invalid_origins_are_rejected() {
        let config = config::AgentConfig {
            allowed_origins: vec!["*".to_string()],
            ..Default::default()
        };
        assert!(validate_config(&config).is_err());
    }

    #[test]
    fn public_config_never_contains_agent_token() {
        let config = config::AgentConfig {
            agent_token: "a".repeat(64),
            ..Default::default()
        };
        assert!(!public_config(&config)
            .to_string()
            .contains(&config.agent_token));
    }
}

async fn list_printers(State(state): State<AppState>) -> Json<Value> {
    let printers = state.printer.list();
    Json(json!({ "printers": printers }))
}

async fn print_raw(
    State(state): State<AppState>,
    body: Bytes,
) -> Result<StatusCode, (StatusCode, Json<Value>)> {
    if body.is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "empty body" })),
        ));
    }

    state.printer.print(&body).map_err(|e| {
        tracing::error!("Print error: {e}");
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e.to_string() })),
        )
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
