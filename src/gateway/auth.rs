use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use axum::{
    extract::{Request, State},
    http::StatusCode,
    middleware::Next,
    response::IntoResponse,
};
use tokio::sync::Mutex;
use tracing::warn;

use super::runner::AppState;

pub struct RateLimitEntry {
    pub timestamps: Vec<Instant>,
}

pub struct GatewayAuth {
    pub secret: String,
    pub rate_limits: Mutex<HashMap<String, RateLimitEntry>>,
    pub max_requests_per_minute: usize,
}

impl GatewayAuth {
    pub fn new(secret: String) -> Self {
        Self {
            secret,
            rate_limits: Mutex::new(HashMap::new()),
            max_requests_per_minute: 60,
        }
    }

    pub fn secret_is_configured(&self) -> bool {
        !self.secret.is_empty()
    }
}

pub async fn auth_and_rate_limit(
    State((state, auth)): State<(Arc<AppState>, Arc<GatewayAuth>)>,
    req: Request,
    next: Next,
) -> impl IntoResponse {
    if let Some(client_ip) = extract_ip(&req) {
        let mut limits = auth.rate_limits.lock().await;
        let now = Instant::now();
        let cutoff = now - std::time::Duration::from_secs(60);

        let entry = limits.entry(client_ip.clone()).or_insert_with(|| RateLimitEntry {
            timestamps: Vec::new(),
        });
        entry.timestamps.retain(|t| *t > cutoff);

        if entry.timestamps.len() >= auth.max_requests_per_minute {
            drop(limits);
            warn!("[gateway] Rate limited: {}", client_ip);
            return (
                StatusCode::TOO_MANY_REQUESTS,
                "Rate limit exceeded".to_string(),
            )
                .into_response();
        }
        entry.timestamps.push(now);
    }

    if auth.secret_is_configured() {
        let provided = req
            .headers()
            .get("X-Gateway-Secret")
            .and_then(|v| v.to_str().ok())
            .map(String::from)
            .or_else(|| {
                req.uri().query().and_then(|q| {
                    q.split('&')
                        .find_map(|pair| {
                            let mut kv = pair.splitn(2, '=');
                            let key = kv.next()?;
                            let val = kv.next()?;
                            if key == "secret" {
                                Some(val.to_string())
                            } else {
                                None
                            }
                        })
                })
            });

        match provided {
            Some(ref s) if s == &auth.secret => {}
            _ => {
                warn!("[gateway] Unauthorized request");
                return (
                    StatusCode::UNAUTHORIZED,
                    "Invalid or missing gateway secret".to_string(),
                )
                    .into_response();
            }
        }
    }

    next.run(req).await
}

fn extract_ip(req: &Request) -> Option<String> {
    req.headers()
        .get("x-forwarded-for")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.split(',').next().unwrap_or("").trim().to_string())
        .or_else(|| {
            req.headers()
                .get("x-real-ip")
                .and_then(|v| v.to_str().ok())
                .map(String::from)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auth_configured_with_secret() {
        let auth = GatewayAuth::new("my_secret".into());
        assert!(auth.secret_is_configured());
    }

    #[test]
    fn auth_not_configured_empty() {
        let auth = GatewayAuth::new(String::new());
        assert!(!auth.secret_is_configured());
    }
}
