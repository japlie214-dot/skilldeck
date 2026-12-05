pub mod guard;
pub mod routes;
pub mod state;

use axum::{Router, extract::DefaultBodyLimit, middleware};
use rust_embed::RustEmbed;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use tokio::net::TcpListener;
use tower_http::trace::TraceLayer;

use skilldeck_core::{GlobalConfig, Result, SkillError, VaultDb, VaultLayout};

use crate::guard::localhost_guard;
use crate::routes::api_router;
use crate::state::AppState;

#[derive(RustEmbed)]
#[folder = "../../web/dist"]
pub struct WebAssets;

pub fn build_router(state: AppState) -> Router {
    let api = api_router().with_state(state.clone());

    #[cfg(not(feature = "dev"))]
    let app = api.merge(axum_frontend::embed_router::<WebAssets>());

    #[cfg(feature = "dev")]
    let app = api.merge(axum_frontend::dev_router(axum_frontend::DevConfig {
        proxy_port: 5173,
        ..Default::default()
    }));

    app.layer(DefaultBodyLimit::max(2 * 1024 * 1024))
        .layer(TraceLayer::new_for_http())
        .layer(middleware::from_fn_with_state(state, localhost_guard))
}

/// Starts the localhost-only HTTP server and opens the Webapp unless `no_open` is true.
pub async fn serve(layout: VaultLayout, explicit_port: Option<u16>, no_open: bool) -> Result<()> {
    layout.ensure_dirs()?;
    let config = GlobalConfig::load_or_default(&layout.config_toml())?;
    let desired_port = explicit_port.unwrap_or(config.server.port);
    let desired_addr = format!("127.0.0.1:{}", desired_port);

    let listener = match TcpListener::bind(&desired_addr).await {
        Ok(l) => l,
        Err(e) if e.kind() == std::io::ErrorKind::AddrInUse && explicit_port.is_none() => {
            TcpListener::bind("127.0.0.1:0").await?
        }
        Err(e) => return Err(SkillError::Io(e)),
    };

    let local_addr: SocketAddr = listener.local_addr()?;
    let bound_port = local_addr.port();

    let db = VaultDb::open(&layout.vault_db())?;
    let db_arc = Arc::new(Mutex::new(db));

    let state = AppState {
        home: layout.home.clone(),
        layout,
        db: db_arc.clone(),
        sync_lock: Arc::new(tokio::sync::Mutex::new(())),
        bound_port,
    };

    let router = build_router(state);
    let url = format!("http://127.0.0.1:{}", bound_port);
    eprintln!("Skilldeck UI listening at {}", url);

    if !no_open && config.server.open_browser {
        let _ = open::that(&url);
    }

    axum::serve(listener, router)
        .with_graceful_shutdown(shutdown_signal())
        .await
        .map_err(SkillError::Io)?;

    if let Ok(db) = db_arc.lock() {
        let _ = db.optimize();
    }
    Ok(())
}

async fn shutdown_signal() {
    let _ = tokio::signal::ctrl_c().await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        body::Body,
        http::{Request, StatusCode, header},
    };
    use tempfile::tempdir;
    use tower::ServiceExt;

    fn test_app(port: u16) -> Router {
        let tmp = tempdir().unwrap();
        let layout = VaultLayout::from_home(tmp.path().join("vault")).unwrap();
        layout.ensure_dirs().unwrap();
        let db = VaultDb::open_in_memory().unwrap();
        let state = AppState {
            home: layout.home.clone(),
            layout,
            db: Arc::new(Mutex::new(db)),
            sync_lock: Arc::new(tokio::sync::Mutex::new(())),
            bound_port: port,
        };
        build_router(state)
    }

    #[tokio::test]
    async fn localhost_guard_blocks_dns_rebinding_and_csrf() {
        let app = test_app(3847);

        // 1. Reject evil Host (DNS rebinding)
        let res_evil_host = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/health")
                    .header(header::HOST, "evil.com:3847")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res_evil_host.status(), StatusCode::FORBIDDEN);

        // 2. Reject cross-origin Origin on POST
        let res_bad_origin = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/reconcile")
                    .header(header::HOST, "127.0.0.1:3847")
                    .header(header::CONTENT_TYPE, "application/json")
                    .header(header::ORIGIN, "https://evil.com")
                    .header("x-skilldeck-client", "ui")
                    .body(Body::from("{}"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res_bad_origin.status(), StatusCode::FORBIDDEN);

        // 3. Reject cross-site Sec-Fetch-Site on POST
        let res_sfs = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/reconcile")
                    .header(header::HOST, "127.0.0.1:3847")
                    .header(header::CONTENT_TYPE, "application/json")
                    .header("sec-fetch-site", "cross-site")
                    .header("x-skilldeck-client", "ui")
                    .body(Body::from("{}"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res_sfs.status(), StatusCode::FORBIDDEN);

        // 4. Reject missing X-Skilldeck-Client: ui
        let res_no_hdr = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/reconcile")
                    .header(header::HOST, "127.0.0.1:3847")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from("{}"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res_no_hdr.status(), StatusCode::FORBIDDEN);

        // 5. Accept valid same-origin JSON request
        let res_ok = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/reconcile")
                    .header(header::HOST, "127.0.0.1:3847")
                    .header(header::CONTENT_TYPE, "application/json")
                    .header(header::ORIGIN, "http://127.0.0.1:3847")
                    .header("sec-fetch-site", "same-origin")
                    .header("x-skilldeck-client", "ui")
                    .body(Body::from("{}"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res_ok.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn api_skill_lifecycle_works_end_to_end() {
        let app = test_app(3847);

        let create_res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/skills")
                    .header(header::HOST, "127.0.0.1:3847")
                    .header(header::CONTENT_TYPE, "application/json")
                    .header(header::ORIGIN, "http://127.0.0.1:3847")
                    .header("x-skilldeck-client", "ui")
                    .body(Body::from(
                        r#"{"name":"api-demo","description":"API test skill","create_scripts":true}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(create_res.status(), StatusCode::OK);

        let detail_res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/skills/api-demo")
                    .header(header::HOST, "127.0.0.1:3847")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(detail_res.status(), StatusCode::OK);

        let matrix_res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/matrix?scope=global")
                    .header(header::HOST, "127.0.0.1:3847")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(matrix_res.status(), StatusCode::OK);

        // Embedded SPA fallback serves index.html and returns 404 for missing asset files
        let spa_res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/workspaces")
                    .header(header::HOST, "127.0.0.1:3847")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(spa_res.status(), StatusCode::OK);

        let missing_js = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/assets/nonexistent.js")
                    .header(header::HOST, "127.0.0.1:3847")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(missing_js.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn quarantine_endpoints_block_path_traversal() {
        let tmp = tempdir().unwrap();
        let layout = VaultLayout::from_home(tmp.path().join("vault")).unwrap();
        layout.ensure_dirs().unwrap();
        let sentinel = layout.store_dir().join("keep-me.txt");
        std::fs::write(&sentinel, "precious").unwrap();

        let db = VaultDb::open_in_memory().unwrap();
        let state = AppState {
            home: layout.home.clone(),
            layout,
            db: Arc::new(Mutex::new(db)),
            sync_lock: Arc::new(tokio::sync::Mutex::new(())),
            bound_port: 3847,
        };
        let app = build_router(state);

        let del_res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri("/api/v1/quarantine/..%2Fstore")
                    .header(header::HOST, "127.0.0.1:3847")
                    .header(header::CONTENT_TYPE, "application/json")
                    .header(header::ORIGIN, "http://127.0.0.1:3847")
                    .header("x-skilldeck-client", "ui")
                    .body(Body::from("{}"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(del_res.status(), StatusCode::BAD_REQUEST);
        assert!(sentinel.is_file());

        let file_res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/quarantine/..%2Fstore/files/keep-me.txt")
                    .header(header::HOST, "127.0.0.1:3847")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(file_res.status(), StatusCode::BAD_REQUEST);

        let plugins_res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/plugins")
                    .header(header::HOST, "127.0.0.1:3847")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(plugins_res.status(), StatusCode::OK);
    }
}
