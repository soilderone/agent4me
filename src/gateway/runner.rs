use std::net::SocketAddr;
use std::sync::Arc;

use axum::{
    Router,
    extract::{Request, State},
    http::StatusCode,
    middleware,
    response::IntoResponse,
    routing::{get, post},
    Json,
};
use serde_json::{json, Value};
use tokio::sync::Mutex;
use tower_http::cors::CorsLayer;
use tracing::{error, info, warn};

use std::collections::HashMap;

use crate::core::stream::StreamEvent;
use crate::gateway::auth::GatewayAuth;
use crate::gateway::handler::GatewayHandler;
use crate::gateway::platforms::PlatformRegistry;
use crate::gateway::session::SessionStore;

pub struct GatewayRunner {
    port: u16,
    platform_registry: Arc<Mutex<PlatformRegistry>>,
    handler: Arc<GatewayHandler>,
    session_store: Arc<SessionStore>,
    gateway_secret: String,
}

impl GatewayRunner {
    pub fn new(
        port: u16,
        platform_registry: PlatformRegistry,
        handler: GatewayHandler,
        session_store: SessionStore,
    ) -> Self {
        let enabled = platform_registry.enabled_platforms();
        info!(
            "[gateway] Initializing on port {} with {} platform(s): {:?}",
            port,
            enabled.len(),
            enabled.iter().map(|p| p.name()).collect::<Vec<_>>()
        );

        let gateway_secret = std::env::var("AGENT_GATEWAY_SECRET").unwrap_or_default();

        Self {
            port,
            platform_registry: Arc::new(Mutex::new(platform_registry)),
            handler: Arc::new(handler),
            session_store: Arc::new(session_store),
            gateway_secret,
        }
    }

    pub async fn start(self) {
        let addr = SocketAddr::from(([0, 0, 0, 0], self.port));
        info!("[gateway] Starting HTTP server on {}", addr);

        let state = Arc::new(AppState {
            platform_registry: self.platform_registry,
            handler: self.handler,
            session_store: self.session_store,
            sse_subscribers: Arc::new(Mutex::new(HashMap::new())),
        });

        let auth = Arc::new(GatewayAuth::new(self.gateway_secret));

        let protected = Router::new()
            .route("/gateway/dingtalk", post(incoming_handler))
            .route("/gateway/feishu", post(incoming_handler))
            .route("/gateway/wecom", post(incoming_handler))
            .route("/gateway/status", get(status_handler))
            .route("/gateway/sse/{chat_id}", get(crate::gateway::sse::sse_handler))
            .layer(middleware::from_fn_with_state((state.clone(), auth), crate::gateway::auth::auth_and_rate_limit));

        let app = Router::new()
            .route("/health", get(health_handler))
            .merge(protected)
            .layer(CorsLayer::permissive())
            .with_state(state);

        let listener = match tokio::net::TcpListener::bind(addr).await {
            Ok(l) => l,
            Err(e) => {
                error!("[gateway] Failed to bind to {}: {}", addr, e);
                return;
            }
        };

        info!("[gateway] Ready to receive messages on /gateway/{{dingtalk,feishu,wecom}}");
        if !self.gateway_secret.is_empty() {
            info!("[gateway] Authentication enabled (X-Gateway-Secret header or ?secret= query param)");
        }
        if let Err(e) = axum::serve(listener, app).await {
            error!("[gateway] Server error: {}", e);
        }
    }
}

pub struct AppState {
    platform_registry: Arc<Mutex<PlatformRegistry>>,
    handler: Arc<GatewayHandler>,
    session_store: Arc<SessionStore>,
    pub sse_subscribers: Arc<Mutex<HashMap<String, Vec<tokio::sync::mpsc::Sender<StreamEvent>>>>>,
}

async fn health_handler() -> impl IntoResponse {
    Json(json!({"status": "ok", "service": "agent-rs gateway"}))
}

async fn status_handler(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let registry = state.platform_registry.lock().await;
    let platforms: Vec<Value> = registry.list().iter().map(|name| {
        json!({
            "name": name,
            "enabled": registry.find(name).map(|p| p.is_enabled()).unwrap_or(false),
        })
    }).collect();
    drop(registry);

    let sessions = state.session_store.len();
    let active = state.handler.active_sessions().await;

    Json(json!({
        "platforms": platforms,
        "sessions": sessions,
        "active_agents": active,
    }))
}

async fn incoming_handler(
    State(state): State<Arc<AppState>>,
    request: Request,
) -> impl IntoResponse {
    let path = request.uri().path();
    let platform_name = path
        .rsplit('/')
        .next()
        .unwrap_or("")
        .to_string();

    let header_pairs: Vec<(String, String)> = request
        .headers()
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_str().unwrap_or("").to_string()))
        .collect();

    let body = axum::body::to_bytes(request.into_body(), 1024 * 1024)
        .await
        .unwrap_or_default();

    let registry = state.platform_registry.lock().await;
    let platform = match registry.find(&platform_name) {
        Some(p) => p,
        None => {
            warn!("[gateway] Unknown platform: {}", platform_name);
            return respond_error(StatusCode::NOT_FOUND, "unknown platform");
        }
    };

    if let Some(challenge_response) = platform.verify_challenge(&body) {
        info!("[gateway] Challenge verification for {}", platform_name);
        return (
            StatusCode::OK,
            [(axum::http::header::CONTENT_TYPE, "application/json")],
            challenge_response,
        ).into_response();
    }

    let messages = match platform.parse_incoming(&header_pairs, &body).await {
        Ok(msgs) => msgs,
        Err(e) => {
            error!("[gateway] Parse error from {}: {}", platform_name, e);
            return respond_error(StatusCode::BAD_REQUEST, &e.to_string());
        }
    };

    drop(registry);

    for msg in messages {
        state.session_store.record_message(&msg);

        let reply = state.handler.handle(msg.clone()).await;

        let registry = state.platform_registry.lock().await;
        if let Some(p) = registry.find(&msg.platform) {
            if let Err(e) = p.send_reply(&reply, &msg).await {
                warn!("[gateway] Reply to {} failed: {}", msg.platform, e);
            }
        }
    }

    (StatusCode::OK, Json(json!({"status": "ok"}))).into_response()
}

fn respond_error(status: StatusCode, msg: &str) -> axum::response::Response {
    (status, Json(json!({"error": msg}))).into_response()
}

impl Default for GatewayRunner {
    fn default() -> Self {
        Self {
            port: 8080,
            platform_registry: Arc::new(Mutex::new(PlatformRegistry::new())),
            handler: Arc::new(GatewayHandler::new(Arc::new(|| unreachable!()))),
            session_store: Arc::new(SessionStore::default()),
        }
    }
}
