use axum::{
    Json,
    body::Body,
    extract::State,
    http::{Method, Request, StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Response},
};
use serde_json::json;

use crate::state::AppState;

/// Three-layer DNS-rebinding & CSRF guard (Part 4 §4.2):
/// 1. Server binds `127.0.0.1` only.
/// 2. Strict `Host` allowlist on every request (`127.0.0.1:<port>`, `localhost:<port>`, `[::1]:<port>`).
/// 3. Mutating `/api/*` requests require `Content-Type: application/json`,
///    valid `Origin` / `Sec-Fetch-Site` when present, and custom `X-Skilldeck-Client: ui` header.
pub async fn localhost_guard(
    State(state): State<AppState>,
    req: Request<Body>,
    next: Next,
) -> Response {
    let port = state.bound_port;
    let host = req
        .headers()
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");

    let allowed_hosts = [
        format!("127.0.0.1:{}", port),
        format!("localhost:{}", port),
        format!("[::1]:{}", port),
    ];
    if !allowed_hosts.iter().any(|h| h.eq_ignore_ascii_case(host)) {
        return forbidden("forbidden Host header");
    }

    let is_mutating = matches!(
        *req.method(),
        Method::POST | Method::PUT | Method::PATCH | Method::DELETE
    );
    let path = req.uri().path();

    if is_mutating && path.starts_with("/api/") {
        let ct = req
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        if !ct
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .eq_ignore_ascii_case("application/json")
        {
            return (
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                Json(json!({
                    "error": {
                        "code": "UNSUPPORTED_MEDIA_TYPE",
                        "message": "Content-Type: application/json is required"
                    }
                })),
            )
                .into_response();
        }

        if let Some(origin) = req
            .headers()
            .get(header::ORIGIN)
            .and_then(|v| v.to_str().ok())
        {
            let allowed_origins = [
                format!("http://127.0.0.1:{}", port),
                format!("http://localhost:{}", port),
                format!("http://[::1]:{}", port),
            ];
            if !allowed_origins
                .iter()
                .any(|o| o.eq_ignore_ascii_case(origin))
            {
                return forbidden("forbidden Origin header");
            }
        }

        if let Some(sfs) = req
            .headers()
            .get("sec-fetch-site")
            .and_then(|v| v.to_str().ok())
            && sfs != "same-origin"
            && sfs != "none"
        {
            return forbidden("forbidden Sec-Fetch-Site header");
        }

        let client_hdr = req
            .headers()
            .get("x-skilldeck-client")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        if client_hdr != "ui" {
            return forbidden("missing X-Skilldeck-Client: ui header");
        }
    }

    next.run(req).await
}

fn forbidden(msg: &str) -> Response {
    (
        StatusCode::FORBIDDEN,
        Json(json!({
            "error": {
                "code": "FORBIDDEN",
                "message": msg
            }
        })),
    )
        .into_response()
}
