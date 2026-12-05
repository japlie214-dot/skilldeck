use std::path::Path;
use toml_edit::{ArrayOfTables, DocumentMut, Item, Table};
use uuid::Uuid;

use skilldeck_core::{Result, normalize_path_key};

use crate::fs_ops::retry_fs_op;

/// Inserts or updates a `[[skills.config]]` entry in `$CODEX_HOME/config.toml` while
/// preserving comments, ordering, and unrelated sections (Part 2 §6).
pub fn upsert_codex_skill_toggle(doc: &mut DocumentMut, skill_md_path: &Path, enabled: bool) {
    let target_norm = normalize_path_key(skill_md_path);
    let skills = doc
        .entry("skills")
        .or_insert_with(|| Item::Table(Table::new()));
    if !skills.is_table() {
        *skills = Item::Table(Table::new());
    }
    let skills_tbl = skills.as_table_mut().expect("skills is a table");
    let arr_item = skills_tbl
        .entry("config")
        .or_insert_with(|| Item::ArrayOfTables(ArrayOfTables::new()));
    if !arr_item.is_array_of_tables() {
        *arr_item = Item::ArrayOfTables(ArrayOfTables::new());
    }
    let arr = arr_item
        .as_array_of_tables_mut()
        .expect("skills.config is an array of tables");

    for tbl in arr.iter_mut() {
        if let Some(p) = tbl.get("path").and_then(|v| v.as_str())
            && normalize_path_key(Path::new(p)) == target_norm
        {
            tbl["enabled"] = toml_edit::value(enabled);
            return;
        }
    }

    let mut entry = Table::new();
    // Single-quoted TOML literal string avoids escaping Windows backslashes when path has no `'`
    let path_str = skill_md_path.to_string_lossy();
    if !path_str.contains('\'') {
        let literal = format!("'{}'", path_str);
        entry["path"] = literal
            .parse::<Item>()
            .unwrap_or_else(|_| toml_edit::value(path_str.as_ref()));
    } else {
        entry["path"] = toml_edit::value(path_str.as_ref());
    }
    entry["enabled"] = toml_edit::value(enabled);
    arr.push(entry);
}

/// Applies a toggle to `$CODEX_HOME/config.toml` atomically via same-directory temp file + rename.
pub fn apply_codex_config_toggle(
    config_path: &Path,
    skill_md_path: &Path,
    enabled: bool,
) -> Result<()> {
    if let Some(parent) = config_path.parent() {
        std::fs::create_dir_all(parent)?;
    }

    let existing = if config_path.exists() {
        std::fs::read_to_string(config_path)?
    } else {
        String::new()
    };

    let mut doc = if existing.trim().is_empty() {
        DocumentMut::new()
    } else {
        existing.parse::<DocumentMut>().map_err(|e| {
            skilldeck_core::SkillError::Config(format!(
                "failed to parse Codex config '{}': {}",
                config_path.display(),
                e
            ))
        })?
    };

    upsert_codex_skill_toggle(&mut doc, skill_md_path, enabled);

    let parent = config_path.parent().unwrap_or_else(|| Path::new("."));
    let tmp_path = parent.join(format!(".skilldeck-codex-{}.tmp", Uuid::now_v7()));
    std::fs::write(&tmp_path, doc.to_string())?;
    if config_path.exists() {
        let backup_tmp = parent.join(format!(".skilldeck-codex-old-{}.tmp", Uuid::now_v7()));
        retry_fs_op(|| std::fs::rename(config_path, &backup_tmp))?;
        let res = retry_fs_op(|| std::fs::rename(&tmp_path, config_path));
        if res.is_err() {
            let _ = retry_fs_op(|| std::fs::rename(&backup_tmp, config_path));
        } else {
            let _ = retry_fs_op(|| std::fs::remove_file(&backup_tmp));
        }
        res?;
    } else {
        retry_fs_op(|| std::fs::rename(&tmp_path, config_path))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codex_toml_edit_preserves_comments_and_literal_paths() {
        let raw = r#"# User Codex config
model = "gpt-5"

[mcp_servers.demo]
command = "node" # keep comment
"#;
        let mut doc: DocumentMut = raw.parse().unwrap();
        let skill_path = Path::new(r"C:\Users\alice\.agents\skills\caveman\SKILL.md");
        upsert_codex_skill_toggle(&mut doc, skill_path, false);
        upsert_codex_skill_toggle(&mut doc, skill_path, true);

        let rendered = doc.to_string();
        assert!(rendered.contains("# User Codex config"));
        assert!(rendered.contains("# keep comment"));
        assert!(rendered.contains(r"'C:\Users\alice\.agents\skills\caveman\SKILL.md'"));
        assert!(rendered.contains("enabled = true"));
        assert_eq!(rendered.matches("[[skills.config]]").count(), 1);
    }
}
