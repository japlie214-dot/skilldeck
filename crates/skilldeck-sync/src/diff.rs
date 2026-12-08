use serde::{Deserialize, Serialize};
use similar::{ChangeTag, TextDiff};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use skilldeck_core::Result;

use crate::hash::collect_regular_files_sorted;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiffLine {
    pub kind: String, // "equal" | "delete" | "insert"
    pub old_line: Option<usize>,
    pub new_line: Option<usize>,
    pub content: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileDiff {
    pub rel_path: String,
    pub status: String, // "added" | "removed" | "modified" | "unchanged"
    pub binary: bool,
    pub unified: String,
    pub lines: Vec<DiffLine>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DirectoryDiff {
    pub left_label: String,
    pub right_label: String,
    pub files: Vec<FileDiff>,
    pub has_changes: bool,
}

/// Computes a structured file-by-file diff between two skill directories using `similar`.
pub fn diff_skill_dirs(
    left_dir: &Path,
    right_dir: &Path,
    left_label: &str,
    right_label: &str,
) -> Result<DirectoryDiff> {
    let left_map: BTreeMap<String, PathBuf> = if left_dir.exists() {
        collect_regular_files_sorted(left_dir)?
            .into_iter()
            .collect()
    } else {
        BTreeMap::new()
    };
    let right_map: BTreeMap<String, PathBuf> = if right_dir.exists() {
        collect_regular_files_sorted(right_dir)?
            .into_iter()
            .collect()
    } else {
        BTreeMap::new()
    };

    let mut all_paths: BTreeMap<String, (Option<&PathBuf>, Option<&PathBuf>)> = BTreeMap::new();
    for (k, v) in &left_map {
        all_paths.entry(k.clone()).or_insert((None, None)).0 = Some(v);
    }
    for (k, v) in &right_map {
        all_paths.entry(k.clone()).or_insert((None, None)).1 = Some(v);
    }

    let mut files = Vec::new();
    let mut has_changes = false;

    for (rel_path, (left_p, right_p)) in all_paths {
        let left_bytes = match left_p {
            Some(p) => Some(std::fs::read(p)?),
            None => None,
        };
        let right_bytes = match right_p {
            Some(p) => Some(std::fs::read(p)?),
            None => None,
        };

        if left_bytes == right_bytes {
            continue;
        }
        has_changes = true;

        let status = match (&left_bytes, &right_bytes) {
            (None, Some(_)) => "added",
            (Some(_), None) => "removed",
            (Some(_), Some(_)) => "modified",
            (None, None) => "unchanged",
        }
        .to_string();

        let left_text = left_bytes
            .as_deref()
            .and_then(|b| std::str::from_utf8(b).ok())
            .map(|s| s.replace("\r\n", "\n"));
        let right_text = right_bytes
            .as_deref()
            .and_then(|b| std::str::from_utf8(b).ok())
            .map(|s| s.replace("\r\n", "\n"));

        match (
            left_bytes.is_some(),
            right_bytes.is_some(),
            left_text,
            right_text,
        ) {
            (true, _, None, _) | (_, true, _, None) => {
                files.push(FileDiff {
                    rel_path,
                    status,
                    binary: true,
                    unified: "Binary file differs\n".to_string(),
                    lines: Vec::new(),
                });
            }
            (_, _, l_opt, r_opt) => {
                let l_str = l_opt.unwrap_or_default();
                let r_str = r_opt.unwrap_or_default();
                let diff = TextDiff::from_lines(&l_str, &r_str);
                let unified = diff
                    .unified_diff()
                    .context_radius(3)
                    .header(
                        &format!("{}/{}", left_label, rel_path),
                        &format!("{}/{}", right_label, rel_path),
                    )
                    .to_string();

                let mut lines = Vec::new();
                for change in diff.iter_all_changes() {
                    let kind = match change.tag() {
                        ChangeTag::Equal => "equal",
                        ChangeTag::Delete => "delete",
                        ChangeTag::Insert => "insert",
                    }
                    .to_string();
                    lines.push(DiffLine {
                        kind,
                        old_line: change.old_index().map(|i| i + 1),
                        new_line: change.new_index().map(|i| i + 1),
                        content: change.value().to_string(),
                    });
                }

                files.push(FileDiff {
                    rel_path,
                    status,
                    binary: false,
                    unified,
                    lines,
                });
            }
        }
    }

    Ok(DirectoryDiff {
        left_label: left_label.to_string(),
        right_label: right_label.to_string(),
        files,
        has_changes,
    })
}
