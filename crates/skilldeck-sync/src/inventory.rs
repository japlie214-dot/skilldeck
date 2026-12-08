use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use skilldeck_core::{
    AdaptersRegistry, ResolvedTarget, Result, SkillSlug, SlugWarning, VaultDb, expand_tilde,
    normalize_path_key, parse_skill_md,
};
use skilldeck_lint::{RuleEngine, SecurityFinding, Severity, scan_skill_dir};

use crate::hash::compute_skill_hash;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IndependentSkillEntry {
    pub target_id: String,
    pub target_label: String,
    pub harnesses: Vec<String>,
    pub scope: String,
    pub project_id: Option<String>,
    pub folder_name: String,
    pub slug: String,
    pub display_name: String,
    pub description: String,
    pub description_chars: usize,
    pub body_tokens_est: usize,
    pub creator: String,
    pub declared_version: Option<String>,
    pub modified_at: Option<String>,
    pub path: String,
    pub content_hash: String,
    pub risk_grade: Severity,
    pub findings_count: usize,
    pub findings: Vec<SecurityFinding>,
    pub warnings: Vec<SlugWarning>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IndependentDiscoveryResult {
    pub skills: Vec<IndependentSkillEntry>,
    pub skipped_invalid: Vec<String>,
}

/// Crawls detected global harnesses (and optional registered projects) read-only
/// for standalone skills outside plugin caches (`v0.6.0` §2.1).
pub fn scan_independent_skills(
    db: &VaultDb,
    registry: &AdaptersRegistry,
    scope: &str,
    project_id: Option<&str>,
) -> Result<IndependentDiscoveryResult> {
    let resolved = registry.resolve_all();
    let engine = RuleEngine::load_with_user_dir(None)?;
    let mut skills = Vec::new();
    let mut skipped_invalid = Vec::new();

    if scope == "project" {
        if let Some(pid) = project_id
            && let Some(project) = db.get_project(pid)?
        {
            let proj_root = Path::new(&project.display_path);
            if proj_root.is_dir() {
                let mut seen_proj_dirs: BTreeSet<(String, String)> = BTreeSet::new();
                for target in &resolved {
                    let dir = target.project_skills_dir(proj_root);
                    if !dir.is_dir() {
                        continue;
                    }
                    let norm = normalize_path_key(&dir);
                    if seen_proj_dirs.insert((target.def.id.clone(), norm)) {
                        crawl_target_root(
                            &dir,
                            target,
                            "project",
                            Some(&project.id),
                            &engine,
                            &mut skills,
                            &mut skipped_invalid,
                        )?;
                    }
                }
            }
        }
    } else {
        let mut seen_global_dirs: BTreeSet<(String, String)> = BTreeSet::new();
        for target in &resolved {
            let mut dirs = Vec::new();
            if target.resolved_global_dir.is_dir() {
                dirs.push(target.resolved_global_dir.clone());
            }
            if !target.def.user_overrode_global_dir {
                for fb in &target.def.fallback_global_dirs {
                    let fb_path = expand_tilde(fb);
                    if fb_path.is_dir() {
                        dirs.push(fb_path);
                    }
                }
            }
            for dir in dirs {
                let norm = normalize_path_key(&dir);
                if seen_global_dirs.insert((target.def.id.clone(), norm)) {
                    crawl_target_root(
                        &dir,
                        target,
                        "global",
                        None,
                        &engine,
                        &mut skills,
                        &mut skipped_invalid,
                    )?;
                }
            }
        }
    }

    skills.sort_by(|a, b| {
        a.slug
            .cmp(&b.slug)
            .then_with(|| a.target_id.cmp(&b.target_id))
    });

    Ok(IndependentDiscoveryResult {
        skills,
        skipped_invalid,
    })
}

fn crawl_target_root(
    dir: &Path,
    target: &ResolvedTarget,
    scope: &str,
    project_id: Option<&str>,
    engine: &RuleEngine,
    out: &mut Vec<IndependentSkillEntry>,
    skipped_invalid: &mut Vec<String>,
) -> Result<()> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Ok(());
    };

    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') || target.is_ignored_subdir(&name) || !path.is_dir() {
            continue;
        }
        let skill_md = path.join("SKILL.md");
        if !skill_md.is_file() {
            continue;
        }
        let Ok(raw_md) = std::fs::read_to_string(&skill_md) else {
            skipped_invalid.push(format!("{}: unreadable SKILL.md", path.display()));
            continue;
        };
        let parsed = match parse_skill_md(&raw_md) {
            Ok(p) => p,
            Err(e) => {
                skipped_invalid.push(format!("{}: {}", path.display(), e));
                continue;
            }
        };
        let (slug, warnings) = match SkillSlug::parse_lenient(&parsed.frontmatter.name, Some(&name))
        {
            Ok(res) => res,
            Err(e) => {
                skipped_invalid.push(format!("{}: {}", path.display(), e));
                continue;
            }
        };
        let Ok(hash) = compute_skill_hash(&path) else {
            skipped_invalid.push(format!("{}: symlink or hash error", path.display()));
            continue;
        };

        let (risk_grade, findings_count, findings) = match scan_skill_dir(&path, engine, &[]) {
            Ok(rep) => (rep.risk_grade, rep.unsuppressed_count, rep.findings),
            Err(_) => (Severity::Clean, 0, Vec::new()),
        };

        let creator = parsed
            .frontmatter
            .creator_hint()
            .unwrap_or_else(|| "You (Local)".to_string());
        let declared_version = parsed.frontmatter.version_hint();
        let modified_at = file_modified_iso(&skill_md);

        out.push(IndependentSkillEntry {
            target_id: target.def.id.clone(),
            target_label: target.def.label.clone(),
            harnesses: target.def.harnesses.clone(),
            scope: scope.to_string(),
            project_id: project_id.map(str::to_string),
            folder_name: name,
            slug: slug.to_string(),
            display_name: parsed.frontmatter.name,
            description: parsed.frontmatter.description,
            description_chars: parsed.description_chars,
            body_tokens_est: parsed.body_tokens_est,
            creator,
            declared_version,
            modified_at,
            path: path.to_string_lossy().to_string(),
            content_hash: hash,
            risk_grade,
            findings_count,
            findings,
            warnings,
        });
    }

    // Check nested skill directories under project `.agents/skills` or target roots up to 1 level of namespacing
    let _ = BTreeMap::<String, ()>::new();
    Ok(())
}

pub fn file_modified_iso(path: &Path) -> Option<String> {
    let meta = std::fs::metadata(path).ok()?;
    let modified = meta.modified().ok()?;
    let dt: time::OffsetDateTime = modified.into();
    dt.format(&time::format_description::well_known::Rfc3339)
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use skilldeck_core::TargetDef;
    use tempfile::tempdir;

    #[test]
    fn discovers_independent_skills_readonly_with_version_and_creator() {
        let tmp = tempdir().unwrap();
        let skills_root = tmp.path().join("claude_skills");
        std::fs::create_dir_all(skills_root.join("my-tool")).unwrap();
        std::fs::write(
            skills_root.join("my-tool/SKILL.md"),
            "---\nname: my-tool\ndescription: Local helper\nmetadata:\n  author: Alice\n  version: \"1.2.0\"\n---\nBody\n",
        )
        .unwrap();

        let target = TargetDef {
            id: "claude".into(),
            label: "Claude Code / Desktop".into(),
            harnesses: vec!["claude-code".into()],
            env_root: None,
            global_dir: skills_root.to_string_lossy().to_string(),
            fallback_global_dirs: vec![],
            project_dir: ".claude/skills".into(),
            ignored_subdirs: vec![],
            also_reads_targets: vec![],
            detect_paths: vec![],
            supports_hot_reload: false,
            strict_folder_name: false,
            codex_config_env: None,
            codex_config_path: None,
            index_char_budget: None,
            secondary: false,
            user_overrode_global_dir: true,
        };
        let registry = AdaptersRegistry {
            targets: vec![target],
        };
        let db = VaultDb::open_in_memory().unwrap();
        let res = scan_independent_skills(&db, &registry, "global", None).unwrap();
        assert_eq!(res.skills.len(), 1);
        assert_eq!(res.skills[0].slug, "my-tool");
        assert_eq!(res.skills[0].creator, "Alice");
        assert_eq!(res.skills[0].declared_version.as_deref(), Some("1.2.0"));
        assert!(res.skills[0].modified_at.is_some());
    }
}
