use serde::{Deserialize, Serialize};
use std::path::Path;

use crate::error::{Result, SkillError};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GlobalConfig {
    #[serde(default = "default_version")]
    pub version: u32,
    #[serde(default)]
    pub sync: SyncConfig,
    #[serde(default)]
    pub server: ServerConfig,
    #[serde(default)]
    pub budgets: BudgetConfig,
    #[serde(default)]
    pub ingest: IngestConfig,
    #[serde(default)]
    pub llm: LlmConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LlmConfig {
    /// "off" | "cli" | "api"
    #[serde(default = "default_llm_mode")]
    pub mode: String,
    /// "cc" | "agy" | "codex"
    #[serde(default = "default_cli_harness")]
    pub cli_harness: String,
    /// "openai" | "anthropic" | "gemini" | "nv_build" | "ollama" | "openai_compatible"
    #[serde(default = "default_api_provider")]
    pub api_provider: String,
    #[serde(default)]
    pub model: Option<String>,
    /// "low" | "medium" | "high"
    #[serde(default = "default_reasoning_effort")]
    pub reasoning_effort: String,
}

fn default_llm_mode() -> String {
    "off".to_string()
}
fn default_cli_harness() -> String {
    "cc".to_string()
}
fn default_api_provider() -> String {
    "openai_compatible".to_string()
}
fn default_reasoning_effort() -> String {
    "medium".to_string()
}

impl Default for LlmConfig {
    fn default() -> Self {
        Self {
            mode: default_llm_mode(),
            cli_harness: default_cli_harness(),
            api_provider: default_api_provider(),
            model: None,
            reasoning_effort: default_reasoning_effort(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncConfig {
    #[serde(default = "default_copy")]
    pub default_mode_windows: String,
    #[serde(default = "default_copy")]
    pub default_mode_unix: String,
    #[serde(default = "default_max_backups")]
    pub max_backups: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServerConfig {
    #[serde(default = "default_bind_host")]
    pub bind_host: String,
    #[serde(default = "default_port")]
    pub port: u16,
    #[serde(default = "default_true")]
    pub open_browser: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BudgetConfig {
    #[serde(default = "default_desc_chars")]
    pub warn_description_chars: usize,
    #[serde(default = "default_body_tokens")]
    pub warn_body_tokens: usize,
    #[serde(default = "default_total_index_chars")]
    pub warn_total_index_chars: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IngestConfig {
    #[serde(default = "default_max_bytes")]
    pub max_bytes: u64,
    #[serde(default = "default_max_files")]
    pub max_files: usize,
}

fn default_version() -> u32 {
    1
}
fn default_copy() -> String {
    "copy".to_string()
}
fn default_max_backups() -> usize {
    10
}
fn default_bind_host() -> String {
    "127.0.0.1".to_string()
}
fn default_port() -> u16 {
    3847
}
fn default_true() -> bool {
    true
}
fn default_desc_chars() -> usize {
    1024
}
fn default_body_tokens() -> usize {
    5000
}
fn default_total_index_chars() -> usize {
    8000
}
fn default_max_bytes() -> u64 {
    104_857_600 // 100 MiB
}
fn default_max_files() -> usize {
    10_000
}

impl Default for SyncConfig {
    fn default() -> Self {
        Self {
            default_mode_windows: default_copy(),
            default_mode_unix: default_copy(),
            max_backups: default_max_backups(),
        }
    }
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            bind_host: default_bind_host(),
            port: default_port(),
            open_browser: true,
        }
    }
}

impl Default for BudgetConfig {
    fn default() -> Self {
        Self {
            warn_description_chars: default_desc_chars(),
            warn_body_tokens: default_body_tokens(),
            warn_total_index_chars: default_total_index_chars(),
        }
    }
}

impl Default for IngestConfig {
    fn default() -> Self {
        Self {
            max_bytes: default_max_bytes(),
            max_files: default_max_files(),
        }
    }
}

impl Default for GlobalConfig {
    fn default() -> Self {
        Self {
            version: 1,
            sync: SyncConfig::default(),
            server: ServerConfig::default(),
            budgets: BudgetConfig::default(),
            ingest: IngestConfig::default(),
            llm: LlmConfig::default(),
        }
    }
}

impl GlobalConfig {
    pub fn load_or_default(path: &Path) -> Result<Self> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let raw = std::fs::read_to_string(path)?;
        toml::from_str(&raw).map_err(|e| SkillError::Config(format!("invalid config.toml: {}", e)))
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let encoded = toml::to_string_pretty(self)
            .map_err(|e| SkillError::Config(format!("failed to serialize config.toml: {}", e)))?;
        std::fs::write(path, encoded)?;
        Ok(())
    }

    pub fn default_sync_mode(&self) -> &str {
        #[cfg(windows)]
        {
            &self.sync.default_mode_windows
        }
        #[cfg(not(windows))]
        {
            &self.sync.default_mode_unix
        }
    }
}
