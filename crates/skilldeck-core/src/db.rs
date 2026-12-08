use rusqlite::{Connection, OptionalExtension, params};
use rusqlite_migration::{M, Migrations};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::LazyLock;
use time::format_description::well_known::Rfc3339;
use uuid::Uuid;

use crate::error::Result;

const MIGRATION_1_SQL: &str = r#"
CREATE TABLE skills (
    slug                TEXT PRIMARY KEY,
    display_name        TEXT NOT NULL,
    description         TEXT NOT NULL,
    description_chars   INTEGER NOT NULL,
    body_tokens_est     INTEGER NOT NULL,
    frontmatter_json    TEXT NOT NULL,
    has_scripts         INTEGER NOT NULL DEFAULT 0 CHECK (has_scripts IN (0, 1)),
    has_openai_yaml     INTEGER NOT NULL DEFAULT 0 CHECK (has_openai_yaml IN (0, 1)),
    source_type         TEXT NOT NULL CHECK (source_type IN ('local', 'github', 'git', 'archive', 'adopted')),
    source_locator      TEXT,
    source_url          TEXT,
    source_ref          TEXT,
    source_commit       TEXT,
    source_skill_path   TEXT,
    vault_hash          TEXT NOT NULL,
    lint_status         TEXT NOT NULL CHECK (lint_status IN ('clean', 'warn', 'error')),
    risk_grade          TEXT NOT NULL CHECK (risk_grade IN ('clean', 'low', 'medium', 'high', 'critical')),
    created_at          TEXT NOT NULL,
    updated_at          TEXT NOT NULL
);

CREATE TABLE profiles (
    id                  TEXT PRIMARY KEY,
    name                TEXT NOT NULL UNIQUE,
    description         TEXT NOT NULL DEFAULT '',
    created_at          TEXT NOT NULL,
    updated_at          TEXT NOT NULL
);

CREATE TABLE profile_skills (
    profile_id          TEXT NOT NULL REFERENCES profiles(id) ON DELETE CASCADE,
    skill_slug          TEXT NOT NULL REFERENCES skills(slug) ON DELETE CASCADE,
    PRIMARY KEY (profile_id, skill_slug)
);

CREATE TABLE projects (
    id                  TEXT PRIMARY KEY,
    name                TEXT NOT NULL,
    display_path        TEXT NOT NULL,
    norm_path           TEXT NOT NULL UNIQUE,
    git_common_dir      TEXT,
    active_profile_id   TEXT REFERENCES profiles(id) ON DELETE SET NULL,
    created_at          TEXT NOT NULL
);

CREATE TABLE projections (
    id                  TEXT PRIMARY KEY,
    skill_slug          TEXT NOT NULL REFERENCES skills(slug) ON DELETE CASCADE,
    target_id           TEXT NOT NULL,
    scope               TEXT NOT NULL CHECK (scope IN ('global', 'project')),
    project_id          TEXT REFERENCES projects(id) ON DELETE CASCADE,
    enabled             INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    sync_mode           TEXT NOT NULL CHECK (sync_mode IN ('copy', 'symlink', 'codex_config')),
    git_exclude         INTEGER NOT NULL DEFAULT 0 CHECK (git_exclude IN (0, 1)),
    last_synced_hash    TEXT,
    live_hash           TEXT,
    drift_state         TEXT NOT NULL DEFAULT 'pending'
                        CHECK (drift_state IN (
                            'synced',
                            'pending',
                            'vault_ahead',
                            'target_modified',
                            'conflict',
                            'missing'
                        )),
    last_synced_at      TEXT,
    CHECK (
        (scope = 'global'  AND project_id IS NULL AND git_exclude = 0) OR
        (scope = 'project' AND project_id IS NOT NULL)
    )
);

CREATE UNIQUE INDEX idx_projections_global_unique
    ON projections(skill_slug, target_id)
    WHERE scope = 'global';

CREATE UNIQUE INDEX idx_projections_project_unique
    ON projections(skill_slug, target_id, project_id)
    WHERE scope = 'project';

CREATE INDEX idx_projections_target ON projections(target_id, scope, project_id);
CREATE INDEX idx_projections_drift  ON projections(drift_state);

CREATE TABLE scan_baselines (
    id                  TEXT PRIMARY KEY,
    skill_slug          TEXT NOT NULL REFERENCES skills(slug) ON DELETE CASCADE,
    rule_id             TEXT NOT NULL,
    fingerprint         TEXT NOT NULL,
    reason              TEXT NOT NULL DEFAULT '',
    accepted_at         TEXT NOT NULL,
    UNIQUE (skill_slug, rule_id, fingerprint)
);

CREATE TABLE quarantine_items (
    id                  TEXT PRIMARY KEY,
    proposed_slug       TEXT NOT NULL,
    source_type         TEXT NOT NULL CHECK (source_type IN ('github', 'git', 'local', 'archive')),
    source_locator      TEXT NOT NULL,
    source_url          TEXT,
    source_ref          TEXT,
    source_commit       TEXT,
    source_skill_path   TEXT,
    staged_hash         TEXT NOT NULL,
    scan_report_json    TEXT NOT NULL,
    risk_grade          TEXT NOT NULL CHECK (risk_grade IN ('clean', 'low', 'medium', 'high', 'critical')),
    replaces_slug       TEXT REFERENCES skills(slug) ON DELETE SET NULL,
    created_at          TEXT NOT NULL
);

CREATE TABLE activity_log (
    id                  INTEGER PRIMARY KEY AUTOINCREMENT,
    action              TEXT NOT NULL,
    skill_slug          TEXT,
    target_id           TEXT,
    summary             TEXT NOT NULL,
    created_at          TEXT NOT NULL
);
"#;

const MIGRATION_2_SQL: &str = r#"
CREATE TABLE workbench_cache (
    cache_key    TEXT PRIMARY KEY,
    payload_json TEXT NOT NULL,
    updated_at   TEXT NOT NULL
);
"#;

const MIGRATION_3_SQL: &str = r#"
CREATE TABLE skill_groups (
    item_key    TEXT PRIMARY KEY,
    group_name  TEXT NOT NULL,
    color_key   TEXT,
    updated_at  TEXT NOT NULL
);
"#;

const MIGRATION_4_SQL: &str = r#"
UPDATE projects SET active_profile_id = NULL;
DROP TABLE IF EXISTS profile_skills;
DROP TABLE IF EXISTS profiles;

CREATE TABLE projects_v060 (
    id              TEXT PRIMARY KEY,
    name            TEXT NOT NULL,
    display_path    TEXT NOT NULL,
    norm_path       TEXT NOT NULL UNIQUE,
    git_common_dir  TEXT,
    created_at      TEXT NOT NULL
);
INSERT INTO projects_v060 (id, name, display_path, norm_path, git_common_dir, created_at)
    SELECT id, name, display_path, norm_path, git_common_dir, created_at FROM projects;
DROP TABLE projects;
ALTER TABLE projects_v060 RENAME TO projects;

CREATE TABLE plugins (
    id                    TEXT PRIMARY KEY,
    name                  TEXT NOT NULL,
    version               TEXT,
    creator               TEXT NOT NULL DEFAULT '',
    marketplace           TEXT,
    harness_id            TEXT NOT NULL,
    root_path             TEXT NOT NULL,
    content_hash          TEXT NOT NULL,
    manifest_json         TEXT NOT NULL DEFAULT '{}',
    component_counts_json TEXT NOT NULL DEFAULT '{}',
    discovered_at         TEXT NOT NULL
);
CREATE INDEX idx_plugins_harness ON plugins(harness_id);

CREATE TABLE scan_runs (
    id                TEXT PRIMARY KEY,
    target_kind       TEXT NOT NULL,
    target_ref        TEXT NOT NULL,
    content_hash      TEXT NOT NULL,
    engines_used_json TEXT NOT NULL DEFAULT '[]',
    llm_mode          TEXT NOT NULL DEFAULT 'off',
    llm_provider      TEXT,
    llm_model         TEXT,
    llm_effort        TEXT,
    verdict           TEXT NOT NULL CHECK (verdict IN ('APPROVE', 'CAUTION', 'REJECT')),
    risk_score        INTEGER NOT NULL DEFAULT 0,
    summary           TEXT NOT NULL DEFAULT '',
    llm_details_json  TEXT NOT NULL DEFAULT '{}',
    created_at        TEXT NOT NULL
);
CREATE INDEX idx_scan_runs_target ON scan_runs(target_kind, target_ref, created_at DESC);

CREATE TABLE scan_findings (
    id          TEXT PRIMARY KEY,
    scan_run_id TEXT NOT NULL REFERENCES scan_runs(id) ON DELETE CASCADE,
    engine      TEXT NOT NULL,
    rule_id     TEXT NOT NULL,
    category    TEXT NOT NULL DEFAULT '',
    severity    TEXT NOT NULL CHECK (severity IN ('clean', 'low', 'medium', 'high', 'critical')),
    file_path   TEXT NOT NULL,
    start_line  INTEGER NOT NULL DEFAULT 1,
    message     TEXT NOT NULL,
    fingerprint TEXT NOT NULL
);
CREATE INDEX idx_scan_findings_run ON scan_findings(scan_run_id);

CREATE TABLE quarantine_entries (
    id                 TEXT PRIMARY KEY,
    input_kind         TEXT NOT NULL CHECK (input_kind IN ('git', 'markdown', 'local_copy')),
    source_label       TEXT NOT NULL,
    local_path         TEXT NOT NULL,
    size_bytes         INTEGER NOT NULL DEFAULT 0,
    latest_scan_run_id TEXT REFERENCES scan_runs(id) ON DELETE SET NULL,
    created_at         TEXT NOT NULL,
    expires_at         TEXT NOT NULL
);
CREATE INDEX idx_quarantine_entries_expires ON quarantine_entries(expires_at);

CREATE TABLE tool_versions (
    tool_id           TEXT PRIMARY KEY,
    installed_version TEXT,
    latest_version    TEXT,
    binary_path       TEXT,
    last_checked_at   TEXT,
    status            TEXT NOT NULL DEFAULT 'missing'
);
"#;

const MIGRATION_5_SQL: &str = r#"
CREATE TABLE marketplaces (
    id             TEXT PRIMARY KEY,
    harness_id     TEXT NOT NULL,
    name           TEXT NOT NULL,
    source_url     TEXT NOT NULL,
    auto_update    INTEGER NOT NULL DEFAULT 0 CHECK (auto_update IN (0, 1)),
    last_synced_at TEXT NOT NULL
);
CREATE INDEX idx_marketplaces_harness ON marketplaces(harness_id);
"#;

const MIGRATION_6_SQL: &str = r#"
ALTER TABLE quarantine_entries ADD COLUMN repo_inventory_json TEXT;
"#;

static MIGRATIONS: LazyLock<Migrations<'static>> = LazyLock::new(|| {
    Migrations::from_iter([
        M::up(MIGRATION_1_SQL),
        M::up(MIGRATION_2_SQL),
        M::up(MIGRATION_3_SQL),
        M::up(MIGRATION_4_SQL),
        M::up(MIGRATION_5_SQL),
        M::up(MIGRATION_6_SQL),
    ])
});

pub fn now_rfc3339() -> String {
    time::OffsetDateTime::now_utc()
        .format(&Rfc3339)
        .unwrap_or_else(|_| "1970-01-01T00:00:00Z".into())
}

pub fn now_plus_days_rfc3339(days: i64) -> String {
    (time::OffsetDateTime::now_utc() + time::Duration::days(days))
        .format(&Rfc3339)
        .unwrap_or_else(|_| "1970-01-01T00:00:00Z".into())
}

pub fn new_uuid_v7() -> String {
    Uuid::now_v7().to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SkillRecord {
    pub slug: String,
    pub display_name: String,
    pub description: String,
    pub description_chars: usize,
    pub body_tokens_est: usize,
    pub frontmatter_json: String,
    pub has_scripts: bool,
    pub has_openai_yaml: bool,
    pub source_type: String,
    pub source_locator: Option<String>,
    pub source_url: Option<String>,
    pub source_ref: Option<String>,
    pub source_commit: Option<String>,
    pub source_skill_path: Option<String>,
    pub vault_hash: String,
    pub lint_status: String,
    pub risk_grade: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProjectRecord {
    pub id: String,
    pub name: String,
    pub display_path: String,
    pub norm_path: String,
    pub git_common_dir: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PluginRecord {
    pub id: String,
    pub name: String,
    pub version: Option<String>,
    pub creator: String,
    pub marketplace: Option<String>,
    pub harness_id: String,
    pub root_path: String,
    pub content_hash: String,
    pub manifest_json: String,
    pub component_counts_json: String,
    pub discovered_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MarketplaceRecord {
    pub id: String,
    pub harness_id: String,
    pub name: String,
    pub source_url: String,
    pub auto_update: bool,
    pub last_synced_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ScanRunRecord {
    pub id: String,
    pub target_kind: String,
    pub target_ref: String,
    pub content_hash: String,
    pub engines_used_json: String,
    pub llm_mode: String,
    pub llm_provider: Option<String>,
    pub llm_model: Option<String>,
    pub llm_effort: Option<String>,
    pub verdict: String,
    pub risk_score: i64,
    pub summary: String,
    pub llm_details_json: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ScanFindingRecord {
    pub id: String,
    pub scan_run_id: String,
    pub engine: String,
    pub rule_id: String,
    pub category: String,
    pub severity: String,
    pub file_path: String,
    pub start_line: i64,
    pub message: String,
    pub fingerprint: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct QuarantineEntryRecord {
    pub id: String,
    pub input_kind: String,
    pub source_label: String,
    pub local_path: String,
    pub size_bytes: i64,
    pub latest_scan_run_id: Option<String>,
    pub created_at: String,
    pub expires_at: String,
    #[serde(default)]
    pub repo_inventory_json: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ToolVersionRecord {
    pub tool_id: String,
    pub installed_version: Option<String>,
    pub latest_version: Option<String>,
    pub binary_path: Option<String>,
    pub last_checked_at: Option<String>,
    pub status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProjectionRecord {
    pub id: String,
    pub skill_slug: String,
    pub target_id: String,
    pub scope: String,
    pub project_id: Option<String>,
    pub enabled: bool,
    pub sync_mode: String,
    pub git_exclude: bool,
    pub last_synced_hash: Option<String>,
    pub live_hash: Option<String>,
    pub drift_state: String,
    pub last_synced_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ScanBaselineRecord {
    pub id: String,
    pub skill_slug: String,
    pub rule_id: String,
    pub fingerprint: String,
    pub reason: String,
    pub accepted_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct QuarantineItemRecord {
    pub id: String,
    pub proposed_slug: String,
    pub source_type: String,
    pub source_locator: String,
    pub source_url: Option<String>,
    pub source_ref: Option<String>,
    pub source_commit: Option<String>,
    pub source_skill_path: Option<String>,
    pub staged_hash: String,
    pub scan_report_json: String,
    pub risk_grade: String,
    pub replaces_slug: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ActivityRecord {
    pub id: i64,
    pub action: String,
    pub skill_slug: Option<String>,
    pub target_id: Option<String>,
    pub summary: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SkillGroupRecord {
    pub item_key: String,
    pub group_name: String,
    pub color_key: Option<String>,
    pub updated_at: String,
}

/// SQLite persistence wrapper for `vault.db`.
pub struct VaultDb {
    pub conn: Connection,
}

impl VaultDb {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut conn = Connection::open(path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.pragma_update(None, "busy_timeout", 5000)?;
        MIGRATIONS.to_latest(&mut conn)?;
        Ok(Self { conn })
    }

    pub fn open_in_memory() -> Result<Self> {
        let mut conn = Connection::open_in_memory()?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        MIGRATIONS.to_latest(&mut conn)?;
        Ok(Self { conn })
    }

    pub fn optimize(&self) -> Result<()> {
        self.conn.pragma_update(None, "analysis_limit", 400)?;
        self.conn.execute_batch("PRAGMA optimize;")?;
        Ok(())
    }

    // === Skills ===

    pub fn upsert_skill(&self, skill: &SkillRecord) -> Result<()> {
        self.conn.execute(
            r#"
            INSERT INTO skills (
                slug, display_name, description, description_chars, body_tokens_est,
                frontmatter_json, has_scripts, has_openai_yaml,
                source_type, source_locator, source_url, source_ref, source_commit, source_skill_path,
                vault_hash, lint_status, risk_grade, created_at, updated_at
            ) VALUES (
                ?1, ?2, ?3, ?4, ?5,
                ?6, ?7, ?8,
                ?9, ?10, ?11, ?12, ?13, ?14,
                ?15, ?16, ?17, ?18, ?19
            )
            ON CONFLICT(slug) DO UPDATE SET
                display_name = excluded.display_name,
                description = excluded.description,
                description_chars = excluded.description_chars,
                body_tokens_est = excluded.body_tokens_est,
                frontmatter_json = excluded.frontmatter_json,
                has_scripts = excluded.has_scripts,
                has_openai_yaml = excluded.has_openai_yaml,
                source_type = excluded.source_type,
                source_locator = excluded.source_locator,
                source_url = excluded.source_url,
                source_ref = excluded.source_ref,
                source_commit = excluded.source_commit,
                source_skill_path = excluded.source_skill_path,
                vault_hash = excluded.vault_hash,
                lint_status = excluded.lint_status,
                risk_grade = excluded.risk_grade,
                updated_at = excluded.updated_at
            "#,
            params![
                skill.slug,
                skill.display_name,
                skill.description,
                skill.description_chars as i64,
                skill.body_tokens_est as i64,
                skill.frontmatter_json,
                skill.has_scripts as i64,
                skill.has_openai_yaml as i64,
                skill.source_type,
                skill.source_locator,
                skill.source_url,
                skill.source_ref,
                skill.source_commit,
                skill.source_skill_path,
                skill.vault_hash,
                skill.lint_status,
                skill.risk_grade,
                skill.created_at,
                skill.updated_at,
            ],
        )?;
        Ok(())
    }

    pub fn get_skill(&self, slug: &str) -> Result<Option<SkillRecord>> {
        self.conn
            .query_row(
                r#"
                SELECT slug, display_name, description, description_chars, body_tokens_est,
                       frontmatter_json, has_scripts, has_openai_yaml,
                       source_type, source_locator, source_url, source_ref, source_commit, source_skill_path,
                       vault_hash, lint_status, risk_grade, created_at, updated_at
                FROM skills WHERE slug = ?1
                "#,
                params![slug],
                row_to_skill,
            )
            .optional()
            .map_err(Into::into)
    }

    pub fn list_skills(&self) -> Result<Vec<SkillRecord>> {
        let mut stmt = self.conn.prepare(
            r#"
            SELECT slug, display_name, description, description_chars, body_tokens_est,
                   frontmatter_json, has_scripts, has_openai_yaml,
                   source_type, source_locator, source_url, source_ref, source_commit, source_skill_path,
                   vault_hash, lint_status, risk_grade, created_at, updated_at
            FROM skills ORDER BY slug ASC
            "#,
        )?;
        let rows = stmt.query_map([], row_to_skill)?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    pub fn delete_skill(&self, slug: &str) -> Result<bool> {
        let count = self
            .conn
            .execute("DELETE FROM skills WHERE slug = ?1", params![slug])?;
        Ok(count > 0)
    }

    // === Projects ===

    pub fn insert_project(&self, project: &ProjectRecord) -> Result<()> {
        self.conn.execute(
            r#"
            INSERT INTO projects (id, name, display_path, norm_path, git_common_dir, created_at)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6)
            "#,
            params![
                project.id,
                project.name,
                project.display_path,
                project.norm_path,
                project.git_common_dir,
                project.created_at,
            ],
        )?;
        Ok(())
    }

    pub fn get_project(&self, id: &str) -> Result<Option<ProjectRecord>> {
        self.conn
            .query_row(
                "SELECT id, name, display_path, norm_path, git_common_dir, created_at FROM projects WHERE id = ?1",
                params![id],
                row_to_project,
            )
            .optional()
            .map_err(Into::into)
    }

    pub fn get_project_by_norm_path(&self, norm_path: &str) -> Result<Option<ProjectRecord>> {
        self.conn
            .query_row(
                "SELECT id, name, display_path, norm_path, git_common_dir, created_at FROM projects WHERE norm_path = ?1",
                params![norm_path],
                row_to_project,
            )
            .optional()
            .map_err(Into::into)
    }

    pub fn list_projects(&self) -> Result<Vec<ProjectRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, name, display_path, norm_path, git_common_dir, created_at FROM projects ORDER BY name ASC, created_at ASC",
        )?;
        let rows = stmt.query_map([], row_to_project)?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    pub fn delete_project(&self, id: &str) -> Result<bool> {
        let count = self
            .conn
            .execute("DELETE FROM projects WHERE id = ?1", params![id])?;
        Ok(count > 0)
    }

    // === Projections ===

    pub fn upsert_projection(&self, proj: &ProjectionRecord) -> Result<()> {
        if proj.scope == "global" {
            self.conn.execute(
                r#"
                INSERT INTO projections (
                    id, skill_slug, target_id, scope, project_id, enabled, sync_mode,
                    git_exclude, last_synced_hash, live_hash, drift_state, last_synced_at
                ) VALUES (?1, ?2, ?3, 'global', NULL, ?4, ?5, 0, ?6, ?7, ?8, ?9)
                ON CONFLICT(skill_slug, target_id) WHERE scope = 'global' DO UPDATE SET
                    enabled = excluded.enabled,
                    sync_mode = excluded.sync_mode,
                    last_synced_hash = excluded.last_synced_hash,
                    live_hash = excluded.live_hash,
                    drift_state = excluded.drift_state,
                    last_synced_at = excluded.last_synced_at
                "#,
                params![
                    proj.id,
                    proj.skill_slug,
                    proj.target_id,
                    proj.enabled as i64,
                    proj.sync_mode,
                    proj.last_synced_hash,
                    proj.live_hash,
                    proj.drift_state,
                    proj.last_synced_at,
                ],
            )?;
        } else {
            self.conn.execute(
                r#"
                INSERT INTO projections (
                    id, skill_slug, target_id, scope, project_id, enabled, sync_mode,
                    git_exclude, last_synced_hash, live_hash, drift_state, last_synced_at
                ) VALUES (?1, ?2, ?3, 'project', ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
                ON CONFLICT(skill_slug, target_id, project_id) WHERE scope = 'project' DO UPDATE SET
                    enabled = excluded.enabled,
                    sync_mode = excluded.sync_mode,
                    git_exclude = excluded.git_exclude,
                    last_synced_hash = excluded.last_synced_hash,
                    live_hash = excluded.live_hash,
                    drift_state = excluded.drift_state,
                    last_synced_at = excluded.last_synced_at
                "#,
                params![
                    proj.id,
                    proj.skill_slug,
                    proj.target_id,
                    proj.project_id,
                    proj.enabled as i64,
                    proj.sync_mode,
                    proj.git_exclude as i64,
                    proj.last_synced_hash,
                    proj.live_hash,
                    proj.drift_state,
                    proj.last_synced_at,
                ],
            )?;
        }
        Ok(())
    }

    pub fn get_projection(&self, id: &str) -> Result<Option<ProjectionRecord>> {
        self.conn
            .query_row(
                r#"
                SELECT id, skill_slug, target_id, scope, project_id, enabled, sync_mode,
                       git_exclude, last_synced_hash, live_hash, drift_state, last_synced_at
                FROM projections WHERE id = ?1
                "#,
                params![id],
                row_to_projection,
            )
            .optional()
            .map_err(Into::into)
    }

    pub fn find_projection(
        &self,
        skill_slug: &str,
        target_id: &str,
        scope: &str,
        project_id: Option<&str>,
    ) -> Result<Option<ProjectionRecord>> {
        if scope == "global" {
            self.conn
                .query_row(
                    r#"
                    SELECT id, skill_slug, target_id, scope, project_id, enabled, sync_mode,
                           git_exclude, last_synced_hash, live_hash, drift_state, last_synced_at
                    FROM projections
                    WHERE skill_slug = ?1 AND target_id = ?2 AND scope = 'global'
                    "#,
                    params![skill_slug, target_id],
                    row_to_projection,
                )
                .optional()
                .map_err(Into::into)
        } else {
            self.conn
                .query_row(
                    r#"
                    SELECT id, skill_slug, target_id, scope, project_id, enabled, sync_mode,
                           git_exclude, last_synced_hash, live_hash, drift_state, last_synced_at
                    FROM projections
                    WHERE skill_slug = ?1 AND target_id = ?2 AND scope = 'project' AND project_id = ?3
                    "#,
                    params![skill_slug, target_id, project_id],
                    row_to_projection,
                )
                .optional()
                .map_err(Into::into)
        }
    }

    pub fn list_projections(
        &self,
        scope: Option<&str>,
        project_id: Option<&str>,
    ) -> Result<Vec<ProjectionRecord>> {
        let mut out = Vec::new();
        match (scope, project_id) {
            (Some("global"), _) => {
                let mut stmt = self.conn.prepare(
                    r#"
                    SELECT id, skill_slug, target_id, scope, project_id, enabled, sync_mode,
                           git_exclude, last_synced_hash, live_hash, drift_state, last_synced_at
                    FROM projections WHERE scope = 'global' ORDER BY skill_slug, target_id
                    "#,
                )?;
                for row in stmt.query_map([], row_to_projection)? {
                    out.push(row?);
                }
            }
            (Some("project"), Some(pid)) => {
                let mut stmt = self.conn.prepare(
                    r#"
                    SELECT id, skill_slug, target_id, scope, project_id, enabled, sync_mode,
                           git_exclude, last_synced_hash, live_hash, drift_state, last_synced_at
                    FROM projections WHERE scope = 'project' AND project_id = ?1 ORDER BY skill_slug, target_id
                    "#,
                )?;
                for row in stmt.query_map(params![pid], row_to_projection)? {
                    out.push(row?);
                }
            }
            _ => {
                let mut stmt = self.conn.prepare(
                    r#"
                    SELECT id, skill_slug, target_id, scope, project_id, enabled, sync_mode,
                           git_exclude, last_synced_hash, live_hash, drift_state, last_synced_at
                    FROM projections ORDER BY scope, skill_slug, target_id
                    "#,
                )?;
                for row in stmt.query_map([], row_to_projection)? {
                    out.push(row?);
                }
            }
        }
        Ok(out)
    }

    pub fn list_projections_for_skill(&self, skill_slug: &str) -> Result<Vec<ProjectionRecord>> {
        let mut stmt = self.conn.prepare(
            r#"
            SELECT id, skill_slug, target_id, scope, project_id, enabled, sync_mode,
                   git_exclude, last_synced_hash, live_hash, drift_state, last_synced_at
            FROM projections WHERE skill_slug = ?1 ORDER BY scope, target_id
            "#,
        )?;
        let rows = stmt.query_map(params![skill_slug], row_to_projection)?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    pub fn delete_projection(&self, id: &str) -> Result<bool> {
        let count = self
            .conn
            .execute("DELETE FROM projections WHERE id = ?1", params![id])?;
        Ok(count > 0)
    }

    // === Plugins Registry Cache (v0.6.0) ===

    pub fn replace_plugins(&self, plugins: &[PluginRecord]) -> Result<()> {
        self.conn.execute("DELETE FROM plugins", [])?;
        for p in plugins {
            self.conn.execute(
                r#"
                INSERT INTO plugins (
                    id, name, version, creator, marketplace, harness_id,
                    root_path, content_hash, manifest_json, component_counts_json, discovered_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
                "#,
                params![
                    p.id,
                    p.name,
                    p.version,
                    p.creator,
                    p.marketplace,
                    p.harness_id,
                    p.root_path,
                    p.content_hash,
                    p.manifest_json,
                    p.component_counts_json,
                    p.discovered_at,
                ],
            )?;
        }
        Ok(())
    }

    pub fn list_plugins(&self) -> Result<Vec<PluginRecord>> {
        let mut stmt = self.conn.prepare(
            r#"
            SELECT id, name, version, creator, marketplace, harness_id,
                   root_path, content_hash, manifest_json, component_counts_json, discovered_at
            FROM plugins ORDER BY harness_id, name
            "#,
        )?;
        let rows = stmt.query_map([], row_to_plugin)?;
        rows.collect::<std::result::Result<Vec<_>, _>>().map_err(Into::into)
    }

    // === Security Scan Runs & Findings (v0.6.0) ===

    pub fn insert_scan_run(
        &self,
        run: &ScanRunRecord,
        findings: &[ScanFindingRecord],
    ) -> Result<()> {
        self.conn.execute(
            r#"
            INSERT INTO scan_runs (
                id, target_kind, target_ref, content_hash, engines_used_json,
                llm_mode, llm_provider, llm_model, llm_effort, verdict,
                risk_score, summary, llm_details_json, created_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)
            "#,
            params![
                run.id,
                run.target_kind,
                run.target_ref,
                run.content_hash,
                run.engines_used_json,
                run.llm_mode,
                run.llm_provider,
                run.llm_model,
                run.llm_effort,
                run.verdict,
                run.risk_score,
                run.summary,
                run.llm_details_json,
                run.created_at,
            ],
        )?;
        for f in findings {
            self.conn.execute(
                r#"
                INSERT INTO scan_findings (
                    id, scan_run_id, engine, rule_id, category, severity,
                    file_path, start_line, message, fingerprint
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
                "#,
                params![
                    f.id,
                    f.scan_run_id,
                    f.engine,
                    f.rule_id,
                    f.category,
                    f.severity,
                    f.file_path,
                    f.start_line,
                    f.message,
                    f.fingerprint,
                ],
            )?;
        }
        Ok(())
    }

    pub fn update_scan_run_llm(
        &self,
        id: &str,
        llm_mode: &str,
        llm_provider: Option<&str>,
        llm_model: Option<&str>,
        llm_effort: Option<&str>,
        verdict: &str,
        risk_score: i64,
        summary: &str,
        llm_details_json: &str,
    ) -> Result<()> {
        self.conn.execute(
            r#"
            UPDATE scan_runs
            SET llm_mode = ?2,
                llm_provider = ?3,
                llm_model = ?4,
                llm_effort = ?5,
                verdict = ?6,
                risk_score = ?7,
                summary = ?8,
                llm_details_json = ?9
            WHERE id = ?1
            "#,
            params![
                id,
                llm_mode,
                llm_provider,
                llm_model,
                llm_effort,
                verdict,
                risk_score,
                summary,
                llm_details_json,
            ],
        )?;
        Ok(())
    }

    pub fn get_scan_run(&self, id: &str) -> Result<Option<ScanRunRecord>> {
        self.conn
            .query_row(
                r#"
                SELECT id, target_kind, target_ref, content_hash, engines_used_json,
                       llm_mode, llm_provider, llm_model, llm_effort, verdict,
                       risk_score, summary, llm_details_json, created_at
                FROM scan_runs WHERE id = ?1
                "#,
                params![id],
                row_to_scan_run,
            )
            .optional()
            .map_err(Into::into)
    }

    pub fn list_latest_scan_runs(&self) -> Result<Vec<ScanRunRecord>> {
        let mut stmt = self.conn.prepare(
            r#"
            SELECT id, target_kind, target_ref, content_hash, engines_used_json,
                   llm_mode, llm_provider, llm_model, llm_effort, verdict,
                   risk_score, summary, llm_details_json, created_at
            FROM scan_runs
            ORDER BY created_at DESC
            LIMIT 500
            "#,
        )?;
        let rows = stmt.query_map([], row_to_scan_run)?;
        rows.collect::<std::result::Result<Vec<_>, _>>().map_err(Into::into)
    }

    pub fn list_scan_findings(&self, scan_run_id: &str) -> Result<Vec<ScanFindingRecord>> {
        let mut stmt = self.conn.prepare(
            r#"
            SELECT id, scan_run_id, engine, rule_id, category, severity,
                   file_path, start_line, message, fingerprint
            FROM scan_findings WHERE scan_run_id = ?1
            ORDER BY start_line ASC, file_path ASC
            "#,
        )?;
        let rows = stmt.query_map(params![scan_run_id], row_to_scan_finding)?;
        rows.collect::<std::result::Result<Vec<_>, _>>().map_err(Into::into)
    }

    // === 30-Day TTL Quarantine Entries (v0.6.0) ===

    pub fn upsert_quarantine_entry(&self, entry: &QuarantineEntryRecord) -> Result<()> {
        self.conn.execute(
            r#"
            INSERT INTO quarantine_entries (
                id, input_kind, source_label, local_path, size_bytes,
                latest_scan_run_id, created_at, expires_at, repo_inventory_json
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
            ON CONFLICT(id) DO UPDATE SET
                size_bytes = excluded.size_bytes,
                latest_scan_run_id = excluded.latest_scan_run_id,
                repo_inventory_json = COALESCE(excluded.repo_inventory_json, quarantine_entries.repo_inventory_json)
            "#,
            params![
                entry.id,
                entry.input_kind,
                entry.source_label,
                entry.local_path,
                entry.size_bytes,
                entry.latest_scan_run_id,
                entry.created_at,
                entry.expires_at,
                entry.repo_inventory_json,
            ],
        )?;
        Ok(())
    }

    pub fn update_quarantine_inventory(&self, id: &str, repo_inventory_json: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE quarantine_entries SET repo_inventory_json = ?2 WHERE id = ?1",
            params![id, repo_inventory_json],
        )?;
        Ok(())
    }

    pub fn get_quarantine_entry(&self, id: &str) -> Result<Option<QuarantineEntryRecord>> {
        self.conn
            .query_row(
                r#"
                SELECT id, input_kind, source_label, local_path, size_bytes,
                       latest_scan_run_id, created_at, expires_at, repo_inventory_json
                FROM quarantine_entries WHERE id = ?1
                "#,
                params![id],
                row_to_quarantine_entry,
            )
            .optional()
            .map_err(Into::into)
    }

    pub fn list_quarantine_entries(&self) -> Result<Vec<QuarantineEntryRecord>> {
        let mut stmt = self.conn.prepare(
            r#"
            SELECT id, input_kind, source_label, local_path, size_bytes,
                   latest_scan_run_id, created_at, expires_at, repo_inventory_json
            FROM quarantine_entries ORDER BY created_at DESC
            "#,
        )?;
        let rows = stmt.query_map([], row_to_quarantine_entry)?;
        rows.collect::<std::result::Result<Vec<_>, _>>().map_err(Into::into)
    }

    pub fn list_expired_quarantine_entries(&self, now_iso: &str) -> Result<Vec<QuarantineEntryRecord>> {
        let mut stmt = self.conn.prepare(
            r#"
            SELECT id, input_kind, source_label, local_path, size_bytes,
                   latest_scan_run_id, created_at, expires_at, repo_inventory_json
            FROM quarantine_entries WHERE expires_at <= ?1
            "#,
        )?;
        let rows = stmt.query_map(params![now_iso], row_to_quarantine_entry)?;
        rows.collect::<std::result::Result<Vec<_>, _>>().map_err(Into::into)
    }

    pub fn delete_quarantine_entry(&self, id: &str) -> Result<bool> {
        let count = self
            .conn
            .execute("DELETE FROM quarantine_entries WHERE id = ?1", params![id])?;
        Ok(count > 0)
    }

    pub fn quarantine_entry_count(&self) -> Result<usize> {
        let count: i64 =
            self.conn
                .query_row("SELECT COUNT(*) FROM quarantine_entries", [], |r| r.get(0))?;
        Ok(count.max(0) as usize)
    }

    // === Marketplaces Registry (v0.6.0 Sec 8.1) ===

    pub fn upsert_marketplace(&self, mp: &MarketplaceRecord) -> Result<()> {
        self.conn.execute(
            r#"
            INSERT INTO marketplaces (id, harness_id, name, source_url, auto_update, last_synced_at)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6)
            ON CONFLICT(id) DO UPDATE SET
                name = excluded.name,
                source_url = excluded.source_url,
                auto_update = excluded.auto_update,
                last_synced_at = excluded.last_synced_at
            "#,
            params![
                mp.id,
                mp.harness_id,
                mp.name,
                mp.source_url,
                i32::from(mp.auto_update),
                mp.last_synced_at,
            ],
        )?;
        Ok(())
    }

    pub fn replace_marketplaces_for_harness(
        &self,
        harness_id: &str,
        items: &[MarketplaceRecord],
    ) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            "DELETE FROM marketplaces WHERE harness_id = ?1",
            params![harness_id],
        )?;
        for mp in items {
            tx.execute(
                r#"
                INSERT INTO marketplaces (id, harness_id, name, source_url, auto_update, last_synced_at)
                VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                ON CONFLICT(id) DO UPDATE SET
                    name = excluded.name,
                    source_url = excluded.source_url,
                    auto_update = excluded.auto_update,
                    last_synced_at = excluded.last_synced_at
                "#,
                params![
                    mp.id,
                    mp.harness_id,
                    mp.name,
                    mp.source_url,
                    i32::from(mp.auto_update),
                    mp.last_synced_at,
                ],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn list_marketplaces(&self) -> Result<Vec<MarketplaceRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, harness_id, name, source_url, auto_update, last_synced_at FROM marketplaces ORDER BY harness_id, name",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(MarketplaceRecord {
                id: r.get(0)?,
                harness_id: r.get(1)?,
                name: r.get(2)?,
                source_url: r.get(3)?,
                auto_update: r.get::<_, i32>(4)? != 0,
                last_synced_at: r.get(5)?,
            })
        })?;
        rows.collect::<std::result::Result<Vec<_>, _>>().map_err(Into::into)
    }

    pub fn delete_marketplace(&self, id: &str) -> Result<bool> {
        let count = self
            .conn
            .execute("DELETE FROM marketplaces WHERE id = ?1", params![id])?;
        Ok(count > 0)
    }

    // === Managed Tool Versions (v0.6.0) ===

    pub fn upsert_tool_version(&self, rec: &ToolVersionRecord) -> Result<()> {
        self.conn.execute(
            r#"
            INSERT INTO tool_versions (
                tool_id, installed_version, latest_version, binary_path, last_checked_at, status
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
            ON CONFLICT(tool_id) DO UPDATE SET
                installed_version = COALESCE(excluded.installed_version, tool_versions.installed_version),
                latest_version = COALESCE(excluded.latest_version, tool_versions.latest_version),
                binary_path = COALESCE(excluded.binary_path, tool_versions.binary_path),
                last_checked_at = COALESCE(excluded.last_checked_at, tool_versions.last_checked_at),
                status = excluded.status
            "#,
            params![
                rec.tool_id,
                rec.installed_version,
                rec.latest_version,
                rec.binary_path,
                rec.last_checked_at,
                rec.status,
            ],
        )?;
        Ok(())
    }

    pub fn get_tool_version(&self, tool_id: &str) -> Result<Option<ToolVersionRecord>> {
        self.conn
            .query_row(
                "SELECT tool_id, installed_version, latest_version, binary_path, last_checked_at, status FROM tool_versions WHERE tool_id = ?1",
                params![tool_id],
                row_to_tool_version,
            )
            .optional()
            .map_err(Into::into)
    }

    pub fn list_tool_versions(&self) -> Result<Vec<ToolVersionRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT tool_id, installed_version, latest_version, binary_path, last_checked_at, status FROM tool_versions ORDER BY tool_id",
        )?;
        let rows = stmt.query_map([], row_to_tool_version)?;
        rows.collect::<std::result::Result<Vec<_>, _>>().map_err(Into::into)
    }

    // === Scan Baselines ===

    pub fn upsert_baseline(&self, baseline: &ScanBaselineRecord) -> Result<()> {
        self.conn.execute(
            r#"
            INSERT INTO scan_baselines (id, skill_slug, rule_id, fingerprint, reason, accepted_at)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6)
            ON CONFLICT(skill_slug, rule_id, fingerprint) DO UPDATE SET
                reason = excluded.reason,
                accepted_at = excluded.accepted_at
            "#,
            params![
                baseline.id,
                baseline.skill_slug,
                baseline.rule_id,
                baseline.fingerprint,
                baseline.reason,
                baseline.accepted_at,
            ],
        )?;
        Ok(())
    }

    pub fn list_baselines_for_skill(&self, skill_slug: &str) -> Result<Vec<ScanBaselineRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, skill_slug, rule_id, fingerprint, reason, accepted_at FROM scan_baselines WHERE skill_slug = ?1 ORDER BY accepted_at DESC",
        )?;
        let rows = stmt.query_map(params![skill_slug], |r| {
            Ok(ScanBaselineRecord {
                id: r.get(0)?,
                skill_slug: r.get(1)?,
                rule_id: r.get(2)?,
                fingerprint: r.get(3)?,
                reason: r.get(4)?,
                accepted_at: r.get(5)?,
            })
        })?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    pub fn delete_baseline(&self, id: &str) -> Result<bool> {
        let count = self
            .conn
            .execute("DELETE FROM scan_baselines WHERE id = ?1", params![id])?;
        Ok(count > 0)
    }

    // === Quarantine ===

    pub fn insert_quarantine_item(&self, item: &QuarantineItemRecord) -> Result<()> {
        self.conn.execute(
            r#"
            INSERT INTO quarantine_items (
                id, proposed_slug, source_type, source_locator, source_url,
                source_ref, source_commit, source_skill_path, staged_hash,
                scan_report_json, risk_grade, replaces_slug, created_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
            "#,
            params![
                item.id,
                item.proposed_slug,
                item.source_type,
                item.source_locator,
                item.source_url,
                item.source_ref,
                item.source_commit,
                item.source_skill_path,
                item.staged_hash,
                item.scan_report_json,
                item.risk_grade,
                item.replaces_slug,
                item.created_at,
            ],
        )?;
        Ok(())
    }

    pub fn get_quarantine_item(&self, id: &str) -> Result<Option<QuarantineItemRecord>> {
        self.conn
            .query_row(
                r#"
                SELECT id, proposed_slug, source_type, source_locator, source_url,
                       source_ref, source_commit, source_skill_path, staged_hash,
                       scan_report_json, risk_grade, replaces_slug, created_at
                FROM quarantine_items WHERE id = ?1
                "#,
                params![id],
                row_to_quarantine,
            )
            .optional()
            .map_err(Into::into)
    }

    pub fn list_quarantine_items(&self) -> Result<Vec<QuarantineItemRecord>> {
        let mut stmt = self.conn.prepare(
            r#"
            SELECT id, proposed_slug, source_type, source_locator, source_url,
                   source_ref, source_commit, source_skill_path, staged_hash,
                   scan_report_json, risk_grade, replaces_slug, created_at
            FROM quarantine_items ORDER BY created_at DESC
            "#,
        )?;
        let rows = stmt.query_map([], row_to_quarantine)?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    pub fn delete_quarantine_item(&self, id: &str) -> Result<bool> {
        let count = self
            .conn
            .execute("DELETE FROM quarantine_items WHERE id = ?1", params![id])?;
        Ok(count > 0)
    }

    pub fn quarantine_count(&self) -> Result<usize> {
        let count: i64 =
            self.conn
                .query_row("SELECT COUNT(*) FROM quarantine_items", [], |r| r.get(0))?;
        Ok(count.max(0) as usize)
    }

    // === Activity Log (bounded last 500 rows) ===

    pub fn log_activity(
        &self,
        action: &str,
        skill_slug: Option<&str>,
        target_id: Option<&str>,
        summary: &str,
    ) -> Result<()> {
        let now = now_rfc3339();
        self.conn.execute(
            "INSERT INTO activity_log (action, skill_slug, target_id, summary, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![action, skill_slug, target_id, summary, now],
        )?;
        self.conn.execute(
            "DELETE FROM activity_log WHERE id NOT IN (SELECT id FROM activity_log ORDER BY id DESC LIMIT 500)",
            [],
        )?;
        Ok(())
    }

    pub fn list_activity(&self, limit: usize) -> Result<Vec<ActivityRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, action, skill_slug, target_id, summary, created_at FROM activity_log ORDER BY id DESC LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![limit as i64], |r| {
            Ok(ActivityRecord {
                id: r.get(0)?,
                action: r.get(1)?,
                skill_slug: r.get(2)?,
                target_id: r.get(3)?,
                summary: r.get(4)?,
                created_at: r.get(5)?,
            })
        })?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    // === Persistent Workbench SWR Cache ===

    pub fn get_workbench_cache(&self, cache_key: &str) -> Result<Option<(String, String)>> {
        self.conn
            .query_row(
                "SELECT payload_json, updated_at FROM workbench_cache WHERE cache_key = ?1",
                params![cache_key],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
            )
            .optional()
            .map_err(Into::into)
    }

    pub fn set_workbench_cache(
        &self,
        cache_key: &str,
        payload_json: &str,
        updated_at: &str,
    ) -> Result<()> {
        self.conn.execute(
            "INSERT INTO workbench_cache (cache_key, payload_json, updated_at)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(cache_key) DO UPDATE SET
               payload_json = excluded.payload_json,
               updated_at = excluded.updated_at",
            params![cache_key, payload_json, updated_at],
        )?;
        Ok(())
    }

    pub fn clear_workbench_cache(&self) -> Result<()> {
        self.conn.execute("DELETE FROM workbench_cache", [])?;
        Ok(())
    }

    // === Custom Skill Groups ===

    pub fn list_skill_groups(&self) -> Result<Vec<SkillGroupRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT item_key, group_name, color_key, updated_at FROM skill_groups ORDER BY group_name, item_key",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(SkillGroupRecord {
                item_key: r.get(0)?,
                group_name: r.get(1)?,
                color_key: r.get(2)?,
                updated_at: r.get(3)?,
            })
        })?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    pub fn set_skill_group(
        &self,
        item_key: &str,
        group_name: &str,
        color_key: Option<&str>,
    ) -> Result<SkillGroupRecord> {
        let now = now_rfc3339();
        let trimmed_key = item_key.trim();
        let trimmed_group = group_name.trim();
        if trimmed_key.is_empty() || trimmed_key.len() > 256 {
            return Err(crate::SkillError::InvalidArgs(
                "item_key must be between 1 and 256 characters".into(),
            ));
        }
        if trimmed_group.is_empty() || trimmed_group.len() > 64 {
            return Err(crate::SkillError::InvalidArgs(
                "group_name must be between 1 and 64 characters".into(),
            ));
        }
        let clean_color = color_key
            .map(|c| c.trim().to_string())
            .filter(|c| !c.is_empty());

        if let Some(ref color) = clean_color
            && color.len() > 32
        {
            return Err(crate::SkillError::InvalidArgs(
                "color_key must be at most 32 characters".into(),
            ));
        }

        self.conn.execute(
            "INSERT INTO skill_groups (item_key, group_name, color_key, updated_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(item_key) DO UPDATE SET
               group_name = excluded.group_name,
               color_key = excluded.color_key,
               updated_at = excluded.updated_at",
            params![trimmed_key, trimmed_group, clean_color, now],
        )?;
        if let Some(ref color) = clean_color {
            self.conn.execute(
                "UPDATE skill_groups SET color_key = ?1, updated_at = ?2 WHERE group_name = ?3",
                params![color, now, trimmed_group],
            )?;
        }
        Ok(SkillGroupRecord {
            item_key: trimmed_key.to_string(),
            group_name: trimmed_group.to_string(),
            color_key: clean_color,
            updated_at: now,
        })
    }

    pub fn delete_skill_group(&self, item_key: &str) -> Result<bool> {
        let count = self.conn.execute(
            "DELETE FROM skill_groups WHERE item_key = ?1",
            params![item_key.trim()],
        )?;
        Ok(count > 0)
    }
}

fn row_to_skill(r: &rusqlite::Row<'_>) -> rusqlite::Result<SkillRecord> {
    Ok(SkillRecord {
        slug: r.get(0)?,
        display_name: r.get(1)?,
        description: r.get(2)?,
        description_chars: r.get::<_, i64>(3)? as usize,
        body_tokens_est: r.get::<_, i64>(4)? as usize,
        frontmatter_json: r.get(5)?,
        has_scripts: r.get::<_, i64>(6)? != 0,
        has_openai_yaml: r.get::<_, i64>(7)? != 0,
        source_type: r.get(8)?,
        source_locator: r.get(9)?,
        source_url: r.get(10)?,
        source_ref: r.get(11)?,
        source_commit: r.get(12)?,
        source_skill_path: r.get(13)?,
        vault_hash: r.get(14)?,
        lint_status: r.get(15)?,
        risk_grade: r.get(16)?,
        created_at: r.get(17)?,
        updated_at: r.get(18)?,
    })
}

fn row_to_project(r: &rusqlite::Row<'_>) -> rusqlite::Result<ProjectRecord> {
    Ok(ProjectRecord {
        id: r.get(0)?,
        name: r.get(1)?,
        display_path: r.get(2)?,
        norm_path: r.get(3)?,
        git_common_dir: r.get(4)?,
        created_at: r.get(5)?,
    })
}

fn row_to_plugin(r: &rusqlite::Row<'_>) -> rusqlite::Result<PluginRecord> {
    Ok(PluginRecord {
        id: r.get(0)?,
        name: r.get(1)?,
        version: r.get(2)?,
        creator: r.get(3)?,
        marketplace: r.get(4)?,
        harness_id: r.get(5)?,
        root_path: r.get(6)?,
        content_hash: r.get(7)?,
        manifest_json: r.get(8)?,
        component_counts_json: r.get(9)?,
        discovered_at: r.get(10)?,
    })
}

fn row_to_scan_run(r: &rusqlite::Row<'_>) -> rusqlite::Result<ScanRunRecord> {
    Ok(ScanRunRecord {
        id: r.get(0)?,
        target_kind: r.get(1)?,
        target_ref: r.get(2)?,
        content_hash: r.get(3)?,
        engines_used_json: r.get(4)?,
        llm_mode: r.get(5)?,
        llm_provider: r.get(6)?,
        llm_model: r.get(7)?,
        llm_effort: r.get(8)?,
        verdict: r.get(9)?,
        risk_score: r.get(10)?,
        summary: r.get(11)?,
        llm_details_json: r.get(12)?,
        created_at: r.get(13)?,
    })
}

fn row_to_scan_finding(r: &rusqlite::Row<'_>) -> rusqlite::Result<ScanFindingRecord> {
    Ok(ScanFindingRecord {
        id: r.get(0)?,
        scan_run_id: r.get(1)?,
        engine: r.get(2)?,
        rule_id: r.get(3)?,
        category: r.get(4)?,
        severity: r.get(5)?,
        file_path: r.get(6)?,
        start_line: r.get(7)?,
        message: r.get(8)?,
        fingerprint: r.get(9)?,
    })
}

fn row_to_quarantine_entry(r: &rusqlite::Row<'_>) -> rusqlite::Result<QuarantineEntryRecord> {
    Ok(QuarantineEntryRecord {
        id: r.get(0)?,
        input_kind: r.get(1)?,
        source_label: r.get(2)?,
        local_path: r.get(3)?,
        size_bytes: r.get(4)?,
        latest_scan_run_id: r.get(5)?,
        created_at: r.get(6)?,
        expires_at: r.get(7)?,
        repo_inventory_json: r.get(8)?,
    })
}

fn row_to_tool_version(r: &rusqlite::Row<'_>) -> rusqlite::Result<ToolVersionRecord> {
    Ok(ToolVersionRecord {
        tool_id: r.get(0)?,
        installed_version: r.get(1)?,
        latest_version: r.get(2)?,
        binary_path: r.get(3)?,
        last_checked_at: r.get(4)?,
        status: r.get(5)?,
    })
}

fn row_to_projection(r: &rusqlite::Row<'_>) -> rusqlite::Result<ProjectionRecord> {
    Ok(ProjectionRecord {
        id: r.get(0)?,
        skill_slug: r.get(1)?,
        target_id: r.get(2)?,
        scope: r.get(3)?,
        project_id: r.get(4)?,
        enabled: r.get::<_, i64>(5)? != 0,
        sync_mode: r.get(6)?,
        git_exclude: r.get::<_, i64>(7)? != 0,
        last_synced_hash: r.get(8)?,
        live_hash: r.get(9)?,
        drift_state: r.get(10)?,
        last_synced_at: r.get(11)?,
    })
}

fn row_to_quarantine(r: &rusqlite::Row<'_>) -> rusqlite::Result<QuarantineItemRecord> {
    Ok(QuarantineItemRecord {
        id: r.get(0)?,
        proposed_slug: r.get(1)?,
        source_type: r.get(2)?,
        source_locator: r.get(3)?,
        source_url: r.get(4)?,
        source_ref: r.get(5)?,
        source_commit: r.get(6)?,
        source_skill_path: r.get(7)?,
        staged_hash: r.get(8)?,
        scan_report_json: r.get(9)?,
        risk_grade: r.get(10)?,
        replaces_slug: r.get(11)?,
        created_at: r.get(12)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::normalize_path_str;

    #[test]
    fn migrations_validate_cleanly() {
        MIGRATIONS.validate().expect("migrations must validate");
        let db = VaultDb::open_in_memory().expect("in-memory db must open");
        assert_eq!(db.quarantine_count().unwrap(), 0);
    }

    #[test]
    fn windows_path_norm_deduplicates_projects() {
        let db = VaultDb::open_in_memory().unwrap();
        let p1 = ProjectRecord {
            id: new_uuid_v7(),
            name: "app".into(),
            display_path: r"D:\Projects\App\".into(),
            norm_path: normalize_path_str(r"D:\Projects\App\"),
            git_common_dir: None,
            created_at: now_rfc3339(),
        };
        db.insert_project(&p1).unwrap();

        let p2 = ProjectRecord {
            id: new_uuid_v7(),
            name: "app-dup".into(),
            display_path: "d:/projects/app".into(),
            norm_path: normalize_path_str("d:/projects/app"),
            git_common_dir: None,
            created_at: now_rfc3339(),
        };
        assert!(db.insert_project(&p2).is_err());
    }

    #[test]
    fn projections_partial_unique_indexes() {
        let db = VaultDb::open_in_memory().unwrap();
        let now = now_rfc3339();
        db.upsert_skill(&SkillRecord {
            slug: "demo".into(),
            display_name: "demo".into(),
            description: "desc".into(),
            description_chars: 4,
            body_tokens_est: 10,
            frontmatter_json: "{}".into(),
            has_scripts: false,
            has_openai_yaml: false,
            source_type: "local".into(),
            source_locator: None,
            source_url: None,
            source_ref: None,
            source_commit: None,
            source_skill_path: None,
            vault_hash: "sha256:abc".into(),
            lint_status: "clean".into(),
            risk_grade: "clean".into(),
            created_at: now.clone(),
            updated_at: now.clone(),
        })
        .unwrap();

        let proj_id = new_uuid_v7();
        db.insert_project(&ProjectRecord {
            id: proj_id.clone(),
            name: "repo".into(),
            display_path: "D:/repo".into(),
            norm_path: "d:/repo".into(),
            git_common_dir: None,
            created_at: now.clone(),
        })
        .unwrap();

        // Direct SQL inserts to confirm partial unique index enforcement
        db.conn
            .execute(
                "INSERT INTO projections (id, skill_slug, target_id, scope, project_id, enabled, sync_mode, git_exclude, drift_state) VALUES (?1, 'demo', 'claude', 'global', NULL, 1, 'copy', 0, 'pending')",
                params![new_uuid_v7()],
            )
            .unwrap();
        assert!(
            db.conn
                .execute(
                    "INSERT INTO projections (id, skill_slug, target_id, scope, project_id, enabled, sync_mode, git_exclude, drift_state) VALUES (?1, 'demo', 'claude', 'global', NULL, 1, 'copy', 0, 'pending')",
                    params![new_uuid_v7()],
                )
                .is_err()
        );

        db.conn
            .execute(
                "INSERT INTO projections (id, skill_slug, target_id, scope, project_id, enabled, sync_mode, git_exclude, drift_state) VALUES (?1, 'demo', 'claude', 'project', ?2, 1, 'copy', 0, 'pending')",
                params![new_uuid_v7(), proj_id],
            )
            .unwrap();
        assert!(
            db.conn
                .execute(
                    "INSERT INTO projections (id, skill_slug, target_id, scope, project_id, enabled, sync_mode, git_exclude, drift_state) VALUES (?1, 'demo', 'claude', 'project', ?2, 1, 'copy', 0, 'pending')",
                    params![new_uuid_v7(), proj_id],
                )
                .is_err()
        );
    }

    #[test]
    fn skill_groups_sync_hex_colors_across_members() {
        let db = VaultDb::open_in_memory().unwrap();
        db.set_skill_group("local:unslop", "Design", Some("#8b5cf6")).unwrap();
        db.set_skill_group("local:watch", "Design", Some("#10b981")).unwrap();

        let groups = db.list_skill_groups().unwrap();
        assert_eq!(groups.len(), 2);
        assert!(groups.iter().all(|g| g.color_key.as_deref() == Some("#10b981")));

        assert!(db.delete_skill_group(" local:unslop ").unwrap());
        assert_eq!(db.list_skill_groups().unwrap().len(), 1);
    }

    #[test]
    fn v060_quarantine_ttl_and_scan_runs_roundtrip() {
        let db = VaultDb::open_in_memory().unwrap();
        let run = ScanRunRecord {
            id: new_uuid_v7(),
            target_kind: "quarantine".into(),
            target_ref: "q-1".into(),
            content_hash: "sha256:1234".into(),
            engines_used_json: r#"["builtin"]"#.into(),
            llm_mode: "off".into(),
            llm_provider: None,
            llm_model: None,
            llm_effort: None,
            verdict: "CAUTION".into(),
            risk_score: 40,
            summary: "1 medium finding".into(),
            llm_details_json: "{}".into(),
            created_at: now_rfc3339(),
        };
        let finding = ScanFindingRecord {
            id: new_uuid_v7(),
            scan_run_id: run.id.clone(),
            engine: "SkillSpector".into(),
            rule_id: "LP1".into(),
            category: "privilege".into(),
            severity: "medium".into(),
            file_path: "SKILL.md".into(),
            start_line: 10,
            message: "Broad tool".into(),
            fingerprint: "fp1".into(),
        };
        db.insert_scan_run(&run, &[finding]).unwrap();
        assert_eq!(db.list_scan_findings(&run.id).unwrap().len(), 1);

        db.upsert_quarantine_entry(&QuarantineEntryRecord {
            id: "q-expired".into(),
            input_kind: "markdown".into(),
            source_label: "test.md".into(),
            local_path: "C:/tmp/q-expired".into(),
            size_bytes: 120,
            latest_scan_run_id: Some(run.id.clone()),
            created_at: "2020-01-01T00:00:00Z".into(),
            expires_at: "2020-02-01T00:00:00Z".into(),
            repo_inventory_json: Some("{\"detected_kind\":\"markdown_file\"}".into()),
        })
        .unwrap();
        db.upsert_quarantine_entry(&QuarantineEntryRecord {
            id: "q-fresh".into(),
            input_kind: "git".into(),
            source_label: "https://github.com/a/b".into(),
            local_path: "C:/tmp/q-fresh".into(),
            size_bytes: 2048,
            latest_scan_run_id: None,
            created_at: now_rfc3339(),
            expires_at: now_plus_days_rfc3339(30),
            repo_inventory_json: None,
        })
        .unwrap();
        let expired = db.list_expired_quarantine_entries(&now_rfc3339()).unwrap();
        assert_eq!(expired.len(), 1);
        assert_eq!(expired[0].id, "q-expired");
        db.update_quarantine_inventory("q-fresh", "{\"detected_kind\":\"plugin\"}")
            .unwrap();
        let fresh = db.get_quarantine_entry("q-fresh").unwrap().unwrap();
        assert_eq!(
            fresh.repo_inventory_json.as_deref(),
            Some("{\"detected_kind\":\"plugin\"}")
        );
        assert!(db.delete_quarantine_entry("q-expired").unwrap());
        assert_eq!(db.quarantine_entry_count().unwrap(), 1);
    }

    #[test]
    fn migrations_upgrade_from_v3_with_legacy_rows() {
        let mut conn = Connection::open_in_memory().unwrap();
        let v1_to_v3 = Migrations::from_iter([
            M::up(MIGRATION_1_SQL),
            M::up(MIGRATION_2_SQL),
            M::up(MIGRATION_3_SQL),
        ]);
        v1_to_v3.to_latest(&mut conn).unwrap();

        // Seed v3 rows across legacy tables (profiles, profile_skills, projects.active_profile_id)
        conn.execute(
            "INSERT INTO profiles (id, name, description, created_at, updated_at) VALUES ('p1', 'work', 'Legacy profile', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO projects (id, name, display_path, norm_path, active_profile_id, created_at) VALUES ('proj1', 'repo', 'C:/repo', 'c:/repo', 'p1', '2026-01-01T00:00:00Z')",
            [],
        )
        .unwrap();

        // Upgrade through MIGRATION_4_SQL and validate new schema + preserved project row
        MIGRATIONS.to_latest(&mut conn).unwrap();
        let db = VaultDb { conn };
        let projects = db.list_projects().unwrap();
        assert_eq!(projects.len(), 1);
        assert_eq!(projects[0].name, "repo");
        assert_eq!(db.quarantine_entry_count().unwrap(), 0);
        assert!(db.list_latest_scan_runs().unwrap().is_empty());
        assert!(db.list_marketplaces().unwrap().is_empty());

        let mp = MarketplaceRecord {
            id: "claude-code:heydamir".into(),
            harness_id: "claude-code".into(),
            name: "heydamir".into(),
            source_url: "https://github.com/heydamir/unslop.git".into(),
            auto_update: true,
            last_synced_at: now_rfc3339(),
        };
        db.upsert_marketplace(&mp).unwrap();
        let mps = db.list_marketplaces().unwrap();
        assert_eq!(mps.len(), 1);
        assert_eq!(mps[0].name, "heydamir");
        assert!(db.delete_marketplace("claude-code:heydamir").unwrap());
    }
}
