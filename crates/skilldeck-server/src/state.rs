use axum::{
    Json,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde::Serialize;
use serde_json::json;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use skilldeck_core::{AdaptersRegistry, GlobalConfig, SkillError, VaultDb, VaultLayout};

#[derive(Default, Clone)]
pub struct WorkbenchCacheEntry {
    pub snapshot_json: Option<String>,
    pub cached_at: Option<String>,
    pub db_dirty: bool,
    pub refreshing: bool,
    pub last_error: Option<String>,
}

#[derive(Default)]
pub struct WorkbenchCacheStore {
    pub entries: HashMap<String, WorkbenchCacheEntry>,
}

pub fn workbench_cache_key(scope: &str, project_id: Option<&str>) -> String {
    match (scope, project_id) {
        ("project", Some(pid)) if !pid.trim().is_empty() => {
            format!("workbench:v3:project:{}", pid.trim())
        }
        _ => "workbench:v3:global".to_string(),
    }
}

#[derive(Clone)]
pub struct AppState {
    pub home: PathBuf,
    pub layout: VaultLayout,
    pub db: Arc<Mutex<VaultDb>>,
    pub sync_lock: Arc<tokio::sync::Mutex<()>>,
    pub workbench_cache: Arc<Mutex<WorkbenchCacheStore>>,
    pub bound_port: u16,
}

impl AppState {
    pub fn load_config(&self) -> Result<GlobalConfig, SkillError> {
        GlobalConfig::load_or_default(&self.layout.config_toml())
    }

    pub fn load_registry(&self) -> Result<AdaptersRegistry, SkillError> {
        AdaptersRegistry::load(&self.layout.adapters_toml())
    }
}

#[derive(Debug)]
pub struct ApiError(pub SkillError);

impl From<SkillError> for ApiError {
    fn from(err: SkillError) -> Self {
        Self(err)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let status = match &self.0 {
            SkillError::InvalidArgs(_) | SkillError::Frontmatter(_) | SkillError::Config(_) => {
                StatusCode::BAD_REQUEST
            }
            SkillError::NotFound(_) => StatusCode::NOT_FOUND,
            SkillError::BlockedByPolicy(_)
            | SkillError::UnsupportedSymlink(_)
            | SkillError::ZipSecurity(_) => StatusCode::CONFLICT,
            SkillError::NetworkOrGit(_) => StatusCode::BAD_GATEWAY,
            SkillError::Database(_)
            | SkillError::Migration(_)
            | SkillError::Serialization(_)
            | SkillError::Io(_) => StatusCode::INTERNAL_SERVER_ERROR,
        };
        (
            status,
            Json(json!({
                "error": {
                    "code": self.0.code_str(),
                    "message": self.0.to_string(),
                }
            })),
        )
            .into_response()
    }
}

#[derive(Serialize)]
pub struct ApiEnvelope<T: Serialize> {
    pub data: T,
}

pub fn ok_json<T: Serialize>(data: T) -> Json<ApiEnvelope<T>> {
    Json(ApiEnvelope { data })
}

pub async fn run_blocking<F, T>(f: F) -> Result<T, ApiError>
where
    F: FnOnce() -> Result<T, SkillError> + Send + 'static,
    T: Send + 'static,
{
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| ApiError(SkillError::Io(std::io::Error::other(e.to_string()))))?
        .map_err(ApiError)
}
