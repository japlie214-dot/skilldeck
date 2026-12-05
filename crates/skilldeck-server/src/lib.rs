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
use crate::routes::{api_router, workbench_dirty_middleware};
use crate::state::{AppState, WorkbenchCacheStore};

#[derive(RustEmbed)]
#[folder = "../../web/dist"]
pub struct WebAssets;

pub fn build_router(state: AppState) -> Router {
    let api = api_router()
        .layer(middleware::from_fn_with_state(
            state.clone(),
            workbench_dirty_middleware,
        ))
        .with_state(state.clone());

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
        workbench_cache: Arc::new(Mutex::new(WorkbenchCacheStore::default())),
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
            workbench_cache: Arc::new(Mutex::new(WorkbenchCacheStore::default())),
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
            workbench_cache: Arc::new(Mutex::new(WorkbenchCacheStore::default())),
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

    #[tokio::test]
    async fn workbench_cache_persists_and_validates_scope() {
        let tmp = tempdir().unwrap();
        let layout = VaultLayout::from_home(tmp.path().join("vault")).unwrap();
        layout.ensure_dirs().unwrap();
        let db_path = layout.vault_db();

        // First server instance populates persistent workbench_cache via background refresh
        {
            let db = VaultDb::open(&db_path).unwrap();
            let state = AppState {
                home: layout.home.clone(),
                layout: layout.clone(),
                db: Arc::new(Mutex::new(db)),
                sync_lock: Arc::new(tokio::sync::Mutex::new(())),
                workbench_cache: Arc::new(Mutex::new(WorkbenchCacheStore::default())),
                bound_port: 3847,
            };
            let app = build_router(state);

            // Negative case: invalid scope -> 400
            let bad_scope = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri("/api/v1/workbench?scope=bogus")
                        .header(header::HOST, "127.0.0.1:3847")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(bad_scope.status(), StatusCode::BAD_REQUEST);

            // Negative case: project scope without project_id -> 400
            let missing_proj = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri("/api/v1/workbench?scope=project")
                        .header(header::HOST, "127.0.0.1:3847")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(missing_proj.status(), StatusCode::BAD_REQUEST);

            // Initial open returns immediately and kicks off background refresh
            let first = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri("/api/v1/workbench?scope=global")
                        .header(header::HOST, "127.0.0.1:3847")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(first.status(), StatusCode::OK);

            // Poll cache_only until background scan finishes (generous timeout for debug FS scan)
            let mut completed = false;
            for _ in 0..200 {
                let res = app
                    .clone()
                    .oneshot(
                        Request::builder()
                            .uri("/api/v1/workbench?scope=global&cache_only=1")
                            .header(header::HOST, "127.0.0.1:3847")
                            .body(Body::empty())
                            .unwrap(),
                    )
                    .await
                    .unwrap();
                let status = res.status();
                let bytes = axum::body::to_bytes(res.into_body(), 16 * 1024 * 1024)
                    .await
                    .unwrap();
                assert_eq!(
                    status,
                    StatusCode::OK,
                    "unexpected status {} with body {:?}",
                    status,
                    String::from_utf8_lossy(&bytes)
                );
                let v: serde_json::Value = serde_json::from_slice(&bytes).unwrap_or_else(|e| {
                    panic!(
                        "invalid json ({}) for status {} body={:?}",
                        e,
                        status,
                        String::from_utf8_lossy(&bytes)
                    )
                });
                assert!(
                    v["data"]["refresh_error"].is_null(),
                    "unexpected refresh_error: {}",
                    v["data"]["refresh_error"]
                );
                if v["data"]["refreshing"] == false && v["data"]["cached_at"].is_string() {
                    completed = true;
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
            assert!(completed, "background workbench refresh must finish cleanly");
        }

        // Simulate fresh server restart reading the SQLite cache
        let db2 = VaultDb::open(&db_path).unwrap();
        let state2 = AppState {
            home: layout.home.clone(),
            layout,
            db: Arc::new(Mutex::new(db2)),
            sync_lock: Arc::new(tokio::sync::Mutex::new(())),
            workbench_cache: Arc::new(Mutex::new(WorkbenchCacheStore::default())),
            bound_port: 3847,
        };
        let app2 = build_router(state2);

        let warm = app2
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/workbench?scope=global&cache_only=1")
                    .header(header::HOST, "127.0.0.1:3847")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(warm.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(warm.into_body(), 16 * 1024 * 1024)
            .await
            .unwrap();
        let v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(v["data"]["from_cache"], true);
        assert!(v["data"]["cached_at"].is_string());

        // Manual refresh trigger starts cleanly without blocking
        let manual = app2
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/workbench/refresh")
                    .header(header::HOST, "127.0.0.1:3847")
                    .header(header::CONTENT_TYPE, "application/json")
                    .header(header::ORIGIN, "http://127.0.0.1:3847")
                    .header("x-skilldeck-client", "ui")
                    .body(Body::from(r#"{"scope":"global"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(manual.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn groups_and_inspect_endpoints_enforce_policy_and_persist() {
        let tmp = tempdir().unwrap();
        let layout = VaultLayout::from_home(tmp.path().join("vault")).unwrap();
        layout.ensure_dirs().unwrap();
        let db = VaultDb::open(&layout.vault_db()).unwrap();

        // Create a canonical skill in store_dir for inspection test
        let demo_dir = layout.skill_dir("demo-skill");
        std::fs::create_dir_all(&demo_dir).unwrap();
        std::fs::write(
            demo_dir.join("SKILL.md"),
            "---\nname: demo-skill\ndescription: Helps test inspection.\nmetadata:\n  author: Tester\n---\n# Demo\n",
        )
        .unwrap();

        let state = AppState {
            home: layout.home.clone(),
            layout: layout.clone(),
            db: Arc::new(Mutex::new(db)),
            sync_lock: Arc::new(tokio::sync::Mutex::new(())),
            workbench_cache: Arc::new(Mutex::new(WorkbenchCacheStore::default())),
            bound_port: 3847,
        };
        let app = build_router(state);

        // 1. Negative: empty group name -> 400
        let bad_group = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri("/api/v1/groups")
                    .header(header::HOST, "127.0.0.1:3847")
                    .header(header::CONTENT_TYPE, "application/json")
                    .header(header::ORIGIN, "http://127.0.0.1:3847")
                    .header("x-skilldeck-client", "ui")
                    .body(Body::from(r#"{"item_key":"vault:demo-skill","group_name":"   "}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(bad_group.status(), StatusCode::BAD_REQUEST);

        // 2. Positive: set custom group and verify it appears in /api/v1/workbench
        let set_group = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri("/api/v1/groups")
                    .header(header::HOST, "127.0.0.1:3847")
                    .header(header::CONTENT_TYPE, "application/json")
                    .header(header::ORIGIN, "http://127.0.0.1:3847")
                    .header("x-skilldeck-client", "ui")
                    .body(Body::from(
                        r#"{"item_key":"vault:demo-skill","group_name":"Favorites","color_key":"teal"}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(set_group.status(), StatusCode::OK);

        let wb = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/workbench?scope=global&cache_only=1")
                    .header(header::HOST, "127.0.0.1:3847")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(wb.status(), StatusCode::OK);
        let wb_bytes = axum::body::to_bytes(wb.into_body(), 16 * 1024 * 1024)
            .await
            .unwrap();
        let wb_json: serde_json::Value = serde_json::from_slice(&wb_bytes).unwrap();
        assert_eq!(wb_json["data"]["groups"][0]["group_name"], "Favorites");

        // 3. Delete group
        let del_group = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri("/api/v1/groups/vault:demo-skill")
                    .header(header::HOST, "127.0.0.1:3847")
                    .header(header::CONTENT_TYPE, "application/json")
                    .header(header::ORIGIN, "http://127.0.0.1:3847")
                    .header("x-skilldeck-client", "ui")
                    .body(Body::from("{}"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(del_group.status(), StatusCode::OK);

        // 4. Negative: inspect arbitrary non-skill path -> 409 CONFLICT (BlockedByPolicy)
        let outside = tmp.path().join("outside-secret");
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("SKILL.md"), "---\nname: x\ndescription: y\n---\n").unwrap();
        let outside_uri = format!(
            "/api/v1/inspect?path={}",
            outside.to_string_lossy().replace('\\', "/")
        );
        let denied = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(&outside_uri)
                    .header(header::HOST, "127.0.0.1:3847")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(denied.status(), StatusCode::CONFLICT);

        // 5. Positive: inspect skill directory in store_dir returns creator + body
        let ok_uri = format!(
            "/api/v1/inspect?path={}",
            demo_dir.to_string_lossy().replace('\\', "/")
        );
        let inspected = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(&ok_uri)
                    .header(header::HOST, "127.0.0.1:3847")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(inspected.status(), StatusCode::OK);
        let insp_bytes = axum::body::to_bytes(inspected.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let insp_json: serde_json::Value = serde_json::from_slice(&insp_bytes).unwrap();
        assert_eq!(insp_json["data"]["creator"], "Tester");

        // 6. Negative: inspect file path traversal -> 400 BAD_REQUEST
        let trav_uri = format!(
            "/api/v1/inspect/file?path={}&rel_path=../../vault.db",
            demo_dir.to_string_lossy().replace('\\', "/")
        );
        let trav = app
            .oneshot(
                Request::builder()
                    .uri(&trav_uri)
                    .header(header::HOST, "127.0.0.1:3847")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(trav.status(), StatusCode::BAD_REQUEST);
    }
}
