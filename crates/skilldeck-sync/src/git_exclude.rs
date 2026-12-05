use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;

use skilldeck_core::Result;

const START_MARKER: &str = "# >>> skilldeck-managed (do not edit between markers)";
const END_MARKER: &str = "# <<< skilldeck-managed";

/// Resolves `<git-common-dir>` safely across standard repos, linked worktrees, and submodules (Part 2 §7.1).
pub fn resolve_git_common_dir(project_path: &Path) -> Option<PathBuf> {
    if let Ok(output) = Command::new("git")
        .arg("-C")
        .arg(project_path)
        .args(["rev-parse", "--path-format=absolute", "--git-common-dir"])
        .output()
        && output.status.success()
    {
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        if !stdout.is_empty() {
            let p = PathBuf::from(&stdout);
            return Some(if p.is_absolute() {
                p
            } else {
                project_path.join(p)
            });
        }
    }

    // Pure-Rust fallback if git binary is unavailable
    let dot_git = project_path.join(".git");
    if dot_git.is_dir() {
        return Some(dot_git);
    }
    if dot_git.is_file()
        && let Ok(content) = std::fs::read_to_string(&dot_git)
        && let Some(raw_dir) = content
            .lines()
            .find_map(|l| l.trim().strip_prefix("gitdir:"))
            .map(str::trim)
    {
        let git_dir = {
            let p = PathBuf::from(raw_dir);
            if p.is_absolute() {
                p
            } else {
                project_path.join(p)
            }
        };
        let commondir_file = git_dir.join("commondir");
        if commondir_file.is_file()
            && let Ok(rel_common) = std::fs::read_to_string(&commondir_file)
        {
            let trimmed = rel_common.trim();
            if !trimmed.is_empty() {
                let common = PathBuf::from(trimmed);
                return Some(if common.is_absolute() {
                    common
                } else {
                    git_dir.join(common)
                });
            }
        }
        return Some(git_dir);
    }

    None
}

/// Idempotently updates the `# >>> skilldeck-managed` block in `<git-common-dir>/info/exclude`.
/// Returns `Ok(true)` if a `.git` common dir existed and was updated, `Ok(false)` if not a Git repo.
pub fn sync_managed_git_exclude(
    project_path: &Path,
    excluded_rel_dirs: &BTreeSet<String>,
) -> Result<bool> {
    let Some(common_dir) = resolve_git_common_dir(project_path) else {
        return Ok(false);
    };
    let info_dir = common_dir.join("info");
    std::fs::create_dir_all(&info_dir)?;
    let exclude_path = info_dir.join("exclude");

    let existing = if exclude_path.exists() {
        std::fs::read_to_string(&exclude_path)?
    } else {
        String::new()
    };

    let updated = rewrite_managed_block(&existing, excluded_rel_dirs);
    if updated != existing || !exclude_path.exists() {
        std::fs::write(&exclude_path, updated)?;
    }
    Ok(true)
}

fn rewrite_managed_block(existing: &str, excluded_rel_dirs: &BTreeSet<String>) -> String {
    let normalized = existing.replace("\r\n", "\n");
    let mut kept_lines: Vec<&str> = Vec::new();
    let mut inside_block = false;

    for line in normalized.lines() {
        if line.trim() == START_MARKER {
            inside_block = true;
            continue;
        }
        if inside_block {
            if line.trim() == END_MARKER {
                inside_block = false;
            }
            continue;
        }
        kept_lines.push(line);
    }

    while kept_lines.last().is_some_and(|l| l.trim().is_empty()) {
        kept_lines.pop();
    }

    let mut out = kept_lines.join("\n");
    if !excluded_rel_dirs.is_empty() {
        if !out.is_empty() {
            out.push_str("\n\n");
        }
        out.push_str(START_MARKER);
        out.push('\n');
        for entry in excluded_rel_dirs {
            let mut posix = entry.replace('\\', "/");
            if !posix.starts_with('/') {
                posix.insert(0, '/');
            }
            if !posix.ends_with('/') {
                posix.push('/');
            }
            out.push_str(&posix);
            out.push('\n');
        }
        out.push_str(END_MARKER);
        out.push('\n');
    } else if !out.is_empty() {
        out.push('\n');
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn git_exclude_works_in_linked_worktree() {
        let root = tempdir().unwrap();
        let main_repo = root.path().join("main-repo");
        let worktree = root.path().join("wt-feat");
        std::fs::create_dir_all(&main_repo).unwrap();

        let status = Command::new("git")
            .args(["init", &main_repo.to_string_lossy()])
            .status()
            .unwrap();
        assert!(status.success());

        Command::new("git")
            .current_dir(&main_repo)
            .args(["config", "user.email", "test@example.com"])
            .status()
            .unwrap();
        Command::new("git")
            .current_dir(&main_repo)
            .args(["config", "user.name", "Test"])
            .status()
            .unwrap();
        std::fs::write(main_repo.join("README.md"), "hi\n").unwrap();
        Command::new("git")
            .current_dir(&main_repo)
            .args(["add", "README.md"])
            .status()
            .unwrap();
        Command::new("git")
            .current_dir(&main_repo)
            .args(["commit", "-m", "init"])
            .status()
            .unwrap();

        let wt_status = Command::new("git")
            .current_dir(&main_repo)
            .args(["worktree", "add", &worktree.to_string_lossy(), "-b", "feat"])
            .status()
            .unwrap();
        assert!(wt_status.success());

        let common = resolve_git_common_dir(&worktree).unwrap();
        let exclude_file = common.join("info/exclude");
        std::fs::create_dir_all(exclude_file.parent().unwrap()).unwrap();
        std::fs::write(&exclude_file, "# user rule\n*.log\n").unwrap();

        let mut set = BTreeSet::new();
        set.insert(".claude/skills/my-personal".to_string());
        set.insert(".agents/skills/my-personal".to_string());

        assert!(sync_managed_git_exclude(&worktree, &set).unwrap());
        let content = std::fs::read_to_string(&exclude_file).unwrap();
        assert!(content.contains("# user rule"));
        assert!(content.contains("/.agents/skills/my-personal/"));
        assert!(content.contains("/.claude/skills/my-personal/"));

        // Removing all personal excludes strips the managed block cleanly
        assert!(sync_managed_git_exclude(&worktree, &BTreeSet::new()).unwrap());
        let cleaned = std::fs::read_to_string(&exclude_file).unwrap();
        assert!(cleaned.contains("*.log"));
        assert!(!cleaned.contains(START_MARKER));
    }
}
