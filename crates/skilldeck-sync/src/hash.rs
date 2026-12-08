use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

use skilldeck_core::{Result, SkillError, to_extended_length_path};

pub const ROOT_SKILL_ALLOWLIST_DIRS: &[&str] = &["scripts", "references", "assets", "agents"];
pub const ROOT_SKILL_ALLOWLIST_FILES: &[&str] = &["SKILL.md", "LICENSE", "LICENSE.md"];

fn is_excluded_name(name: &str) -> bool {
    name == ".DS_Store"
        || name == "Thumbs.db"
        || name == "desktop.ini"
        || name == ".git"
        || name.starts_with(".skilldeck-tmp-")
        || name.starts_with(".skilldeck-old-")
}

/// Checks if a relative path should be kept under the root-skill allowlist rule (Part 1 §2).
pub fn is_root_allowlisted(rel_posix: &str) -> bool {
    let mut parts = rel_posix.split('/');
    let Some(first) = parts.next() else {
        return false;
    };
    let has_rest = parts.next().is_some();
    if !has_rest {
        return first.eq_ignore_ascii_case("SKILL.md")
            || first.eq_ignore_ascii_case("LICENSE")
            || first.eq_ignore_ascii_case("LICENSE.md");
    }
    ROOT_SKILL_ALLOWLIST_DIRS.contains(&first)
}

/// Collects all regular files under `skill_root` sorted lexicographically by relative POSIX path.
/// Uses `symlink_metadata` and rejects symlink escapes and cycles with `SkillError::UnsupportedSymlink`.
pub fn collect_regular_files_sorted(skill_root: &Path) -> Result<Vec<(String, PathBuf)>> {
    let ext_root = to_extended_length_path(skill_root);
    let canonical_root = std::fs::canonicalize(&ext_root).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            SkillError::NotFound(format!(
                "skill directory '{}' not found",
                skill_root.display()
            ))
        } else {
            SkillError::Io(e)
        }
    })?;

    let mut visited_dirs: HashSet<PathBuf> = HashSet::new();
    visited_dirs.insert(canonical_root.clone());

    let mut files: Vec<(String, PathBuf)> = Vec::new();
    walk_dir(
        &ext_root,
        &canonical_root,
        String::new(),
        &mut visited_dirs,
        &mut files,
    )?;

    files.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(files)
}

fn walk_dir(
    dir: &Path,
    canonical_root: &Path,
    rel_prefix: String,
    visited_dirs: &mut HashSet<PathBuf>,
    out: &mut Vec<(String, PathBuf)>,
) -> Result<()> {
    let mut entries: Vec<_> =
        std::fs::read_dir(dir)?.collect::<std::result::Result<Vec<_>, _>>()?;
    entries.sort_by_key(|e| e.file_name());

    for entry in entries {
        let name_os = entry.file_name();
        let name = name_os.to_string_lossy();
        if is_excluded_name(&name) {
            continue;
        }

        let path = entry.path();
        let meta = std::fs::symlink_metadata(&path)?;
        let rel_posix = if rel_prefix.is_empty() {
            name.to_string()
        } else {
            format!("{}/{}", rel_prefix, name)
        };

        if meta.file_type().is_symlink() {
            let target_canon = std::fs::canonicalize(&path).map_err(|e| {
                SkillError::UnsupportedSymlink(format!(
                    "broken or unreadable symlink '{}' ({})",
                    rel_posix, e
                ))
            })?;
            if !target_canon.starts_with(canonical_root) {
                return Err(SkillError::UnsupportedSymlink(format!(
                    "symlink '{}' escapes skill root '{}'",
                    rel_posix,
                    canonical_root.display()
                )));
            }
            if target_canon.is_dir() {
                if !visited_dirs.insert(target_canon.clone()) {
                    return Err(SkillError::UnsupportedSymlink(format!(
                        "symlink cycle detected at '{}'",
                        rel_posix
                    )));
                }
                walk_dir(&path, canonical_root, rel_posix, visited_dirs, out)?;
            } else if target_canon.is_file() {
                out.push((rel_posix, path));
            }
            continue;
        }

        if meta.is_dir() {
            let canon_dir = std::fs::canonicalize(&path)?;
            if !visited_dirs.insert(canon_dir) {
                return Err(SkillError::UnsupportedSymlink(format!(
                    "directory cycle detected at '{}'",
                    rel_posix
                )));
            }
            walk_dir(&path, canonical_root, rel_posix, visited_dirs, out)?;
        } else if meta.is_file() {
            out.push((rel_posix, path));
        }
    }

    Ok(())
}

/// Computes deterministic cross-platform SHA-256 hash over sorted relative POSIX paths and file bytes.
pub fn compute_skill_hash(skill_root: &Path) -> Result<String> {
    let entries = collect_regular_files_sorted(skill_root)?;
    let mut hasher = Sha256::new();
    hasher.update(b"skilldeck-tree-v1\0");

    for (rel_posix_path, abs_path) in entries {
        let bytes = std::fs::read(&abs_path)?;
        hasher.update((rel_posix_path.len() as u64).to_le_bytes());
        hasher.update(rel_posix_path.as_bytes());
        hasher.update(b"\0");
        hasher.update((bytes.len() as u64).to_le_bytes());
        hasher.update(&bytes);
    }

    Ok(format!("sha256:{:x}", hasher.finalize()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn deterministic_hash_ignores_os_junk() {
        let dir = tempdir().unwrap();
        std::fs::write(
            dir.path().join("SKILL.md"),
            "---\nname: a\ndescription: b\n---\n",
        )
        .unwrap();
        std::fs::create_dir_all(dir.path().join("scripts")).unwrap();
        std::fs::write(dir.path().join("scripts/run.sh"), "echo hi\n").unwrap();
        let h1 = compute_skill_hash(dir.path()).unwrap();

        std::fs::write(dir.path().join(".DS_Store"), b"junk").unwrap();
        std::fs::write(dir.path().join("Thumbs.db"), b"junk").unwrap();
        let h2 = compute_skill_hash(dir.path()).unwrap();
        assert_eq!(h1, h2);
    }

    #[test]
    fn symlink_cycle_and_escape_rejected() {
        let dir = tempdir().unwrap();
        let skill_dir = dir.path().join("my-skill");
        let outside_dir = dir.path().join("outside");
        std::fs::create_dir_all(&skill_dir).unwrap();
        std::fs::create_dir_all(&outside_dir).unwrap();
        std::fs::write(
            skill_dir.join("SKILL.md"),
            "---\nname: my-skill\ndescription: x\n---\n",
        )
        .unwrap();
        std::fs::write(outside_dir.join("secret.txt"), "top-secret").unwrap();

        let escape_link = skill_dir.join("escape");
        let cycle_link = skill_dir.join("loop");

        #[cfg(windows)]
        let linked_escape = std::os::windows::fs::symlink_dir(&outside_dir, &escape_link);
        #[cfg(unix)]
        let linked_escape = std::os::unix::fs::symlink(&outside_dir, &escape_link);

        if linked_escape.is_ok() {
            let err = compute_skill_hash(&skill_dir).unwrap_err();
            assert!(matches!(err, SkillError::UnsupportedSymlink(_)));
            let _ = std::fs::remove_dir(&escape_link);
        }

        #[cfg(windows)]
        let linked_cycle = std::os::windows::fs::symlink_dir(&skill_dir, &cycle_link);
        #[cfg(unix)]
        let linked_cycle = std::os::unix::fs::symlink(&skill_dir, &cycle_link);

        if linked_cycle.is_ok() {
            let err = compute_skill_hash(&skill_dir).unwrap_err();
            assert!(matches!(err, SkillError::UnsupportedSymlink(_)));
            let _ = std::fs::remove_dir(&cycle_link);
        } else {
            // Fallback on Windows when Developer Mode is disabled: test NTFS junction cycle or escape!
            #[cfg(windows)]
            {
                let out = std::process::Command::new("cmd")
                    .args([
                        "/C",
                        "mklink",
                        "/J",
                        &cycle_link.to_string_lossy(),
                        &skill_dir.to_string_lossy(),
                    ])
                    .output();
                if let Ok(res) = out
                    && res.status.success()
                {
                    let err = compute_skill_hash(&skill_dir).unwrap_err();
                    assert!(matches!(err, SkillError::UnsupportedSymlink(_)));
                    let _ = std::fs::remove_dir(&cycle_link);
                }
            }
        }
    }
}
