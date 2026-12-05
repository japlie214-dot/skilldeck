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

static MIGRATIONS: LazyLock<Migrations<'static>> = LazyLock::new(|| {
    Migrations::from_iter([
        M::up(MIGRATION_1_SQL),
        M::up(MIGRATION_2_SQL),
        M::up(MIGRATION_3_SQL),
    ])
});

pub fn now_rfc3339() -> String {
    time::OffsetDateTime::now_utc()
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
pub struct ProfileRecord {
    pub id: String,
    pub name: String,
    pub description: String,
    pub created_at: String,
    pub updated_at: String,
    pub skill_slugs: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProjectRecord {
    pub id: String,
    pub name: String,
    pub display_path: String,
    pub norm_path: String,
    pub git_common_dir: Option<String>,
    pub active_profile_id: Option<String>,
    pub created_at: String,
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
            INSERT INTO projects (id, name, display_path, norm_path, git_common_dir, active_profile_id, created_at)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
            "#,
            params![
                project.id,
                project.name,
                project.display_path,
                project.norm_path,
                project.git_common_dir,
                project.active_profile_id,
                project.created_at,
            ],
        )?;
        Ok(())
    }

    pub fn get_project(&self, id: &str) -> Result<Option<ProjectRecord>> {
        self.conn
            .query_row(
                "SELECT id, name, display_path, norm_path, git_common_dir, active_profile_id, created_at FROM projects WHERE id = ?1",
                params![id],
                row_to_project,
            )
            .optional()
            .map_err(Into::into)
    }

    pub fn get_project_by_norm_path(&self, norm_path: &str) -> Result<Option<ProjectRecord>> {
        self.conn
            .query_row(
                "SELECT id, name, display_path, norm_path, git_common_dir, active_profile_id, created_at FROM projects WHERE norm_path = ?1",
                params![norm_path],
                row_to_project,
            )
            .optional()
            .map_err(Into::into)
    }

    pub fn list_projects(&self) -> Result<Vec<ProjectRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, name, display_path, norm_path, git_common_dir, active_profile_id, created_at FROM projects ORDER BY name ASC, created_at ASC",
        )?;
        let rows = stmt.query_map([], row_to_project)?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    pub fn set_project_active_profile(&self, project_id: &str, profile_id: Option<&str>) -> Result<()> {
        self.conn.execute(
            "UPDATE projects SET active_profile_id = ?1 WHERE id = ?2",
            params![profile_id, project_id],
        )?;
        Ok(())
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

    // === Profiles ===

    pub fn upsert_profile(
        &self,
        id: &str,
        name: &str,
        description: &str,
        skill_slugs: &[String],
    ) -> Result<ProfileRecord> {
        let now = now_rfc3339();
        let existing_id: Option<String> = self
            .conn
            .query_row(
                "SELECT id FROM profiles WHERE name = ?1",
                params![name],
                |r| r.get(0),
            )
            .optional()?;
        let effective_id = existing_id.unwrap_or_else(|| id.to_string());

        self.conn.execute(
            r#"
            INSERT INTO profiles (id, name, description, created_at, updated_at)
            VALUES (?1, ?2, ?3, ?4, ?4)
            ON CONFLICT(id) DO UPDATE SET
                name = excluded.name,
                description = excluded.description,
                updated_at = excluded.updated_at
            "#,
            params![effective_id, name, description, now],
        )?;

        self.conn.execute(
            "DELETE FROM profile_skills WHERE profile_id = ?1",
            params![effective_id],
        )?;
        for slug in skill_slugs {
            self.conn.execute(
                "INSERT OR IGNORE INTO profile_skills (profile_id, skill_slug) VALUES (?1, ?2)",
                params![effective_id, slug],
            )?;
        }

        self.get_profile(&effective_id)?
            .ok_or_else(|| crate::error::SkillError::NotFound(format!("profile '{}'", effective_id)))
    }

    pub fn get_profile(&self, id: &str) -> Result<Option<ProfileRecord>> {
        let row = self
            .conn
            .query_row(
                "SELECT id, name, description, created_at, updated_at FROM profiles WHERE id = ?1",
                params![id],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, String>(4)?,
                    ))
                },
            )
            .optional()?;
        let Some((id, name, description, created_at, updated_at)) = row else {
            return Ok(None);
        };
        let skill_slugs = self.list_profile_skill_slugs(&id)?;
        Ok(Some(ProfileRecord {
            id,
            name,
            description,
            created_at,
            updated_at,
            skill_slugs,
        }))
    }

    pub fn get_profile_by_name(&self, name: &str) -> Result<Option<ProfileRecord>> {
        let id: Option<String> = self
            .conn
            .query_row(
                "SELECT id FROM profiles WHERE name = ?1",
                params![name],
                |r| r.get(0),
            )
            .optional()?;
        match id {
            Some(id) => self.get_profile(&id),
            None => Ok(None),
        }
    }

    pub fn list_profiles(&self) -> Result<Vec<ProfileRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, name, description, created_at, updated_at FROM profiles ORDER BY name ASC",
        )?;
        let base_rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
            ))
        })?;
        let mut profiles = Vec::new();
        for item in base_rows {
            let (id, name, description, created_at, updated_at) = item?;
            let skill_slugs = self.list_profile_skill_slugs(&id)?;
            profiles.push(ProfileRecord {
                id,
                name,
                description,
                created_at,
                updated_at,
                skill_slugs,
            });
        }
        Ok(profiles)
    }

    pub fn delete_profile(&self, id: &str) -> Result<bool> {
        let count = self
            .conn
            .execute("DELETE FROM profiles WHERE id = ?1", params![id])?;
        Ok(count > 0)
    }

    fn list_profile_skill_slugs(&self, profile_id: &str) -> Result<Vec<String>> {
        let mut stmt = self.conn.prepare(
            "SELECT skill_slug FROM profile_skills WHERE profile_id = ?1 ORDER BY skill_slug ASC",
        )?;
        let rows = stmt.query_map(params![profile_id], |r| r.get::<_, String>(0))?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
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
        active_profile_id: r.get(5)?,
        created_at: r.get(6)?,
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
            active_profile_id: None,
            created_at: now_rfc3339(),
        };
        db.insert_project(&p1).unwrap();

        let p2 = ProjectRecord {
            id: new_uuid_v7(),
            name: "app-dup".into(),
            display_path: "d:/projects/app".into(),
            norm_path: normalize_path_str("d:/projects/app"),
            git_common_dir: None,
            active_profile_id: None,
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
            active_profile_id: None,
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
}
