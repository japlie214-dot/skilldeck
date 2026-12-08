use std::path::{Path, PathBuf};
use uuid::Uuid;

use skilldeck_core::{Result, SkillError, normalize_path_key, to_extended_length_path};

use crate::hash::{collect_regular_files_sorted, compute_skill_hash, is_root_allowlisted};

#[cfg(windows)]
const RETRYABLE_WIN32_ERRORS: &[i32] = &[
    5,   // ERROR_ACCESS_DENIED (Defender / AV scan lock)
    32,  // ERROR_SHARING_VIOLATION
    33,  // ERROR_LOCK_VIOLATION
    110, // ERROR_OPEN_FAILED
];

fn is_retryable(err: &std::io::Error) -> bool {
    #[cfg(windows)]
    {
        if let Some(code) = err.raw_os_error() {
            return RETRYABLE_WIN32_ERRORS.contains(&code);
        }
    }
    let _ = err;
    false
}

/// Retries transient Windows file locks (Defender / AV scans) up to 6 attempts (~1.57s max).
pub fn retry_fs_op<T, F: FnMut() -> std::io::Result<T>>(mut op: F) -> std::io::Result<T> {
    let mut delay_ms = 25u64;
    for attempt in 0..6 {
        match op() {
            Ok(val) => return Ok(val),
            Err(err) if is_retryable(&err) && attempt < 5 => {
                std::thread::sleep(std::time::Duration::from_millis(delay_ms));
                delay_ms *= 2;
            }
            Err(err) => return Err(err),
        }
    }
    unreachable!()
}

/// Sweeps any leftover `.skilldeck-tmp-*` or `.skilldeck-old-*` staging directories in `target_root`.
pub fn sweep_stale_staging_dirs(target_root: &Path) {
    let Ok(entries) = std::fs::read_dir(target_root) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if name_str.starts_with(".skilldeck-tmp-") || name_str.starts_with(".skilldeck-old-") {
            let p = to_extended_length_path(&entry.path());
            let _ = retry_fs_op(|| std::fs::remove_dir_all(&p));
        }
    }
}

/// Copies a skill directory safely, enforcing the symlink guard and optional root-skill allowlist.
pub fn copy_skill_dir(src: &Path, dest: &Path, enforce_root_allowlist: bool) -> Result<()> {
    let files = collect_regular_files_sorted(src)?;
    let ext_dest = to_extended_length_path(dest);
    std::fs::create_dir_all(&ext_dest)?;

    for (rel_posix, abs_src) in files {
        if enforce_root_allowlist && !is_root_allowlisted(&rel_posix) {
            continue;
        }
        let normalized_rel = if enforce_root_allowlist && rel_posix.eq_ignore_ascii_case("SKILL.md")
        {
            "SKILL.md".to_string()
        } else {
            rel_posix
        };

        let mut target_file = dest.to_path_buf();
        for seg in normalized_rel.split('/') {
            target_file.push(seg);
        }
        let ext_target = to_extended_length_path(&target_file);
        if let Some(parent) = ext_target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::copy(&abs_src, &ext_target)?;
    }

    Ok(())
}

/// Backs up a directory to `~/.skilldeck/backups/<timestamp>-<slug>-<shortid>/` and prunes older backups.
pub fn backup_directory(
    src: &Path,
    backups_dir: &Path,
    slug: &str,
    max_backups: usize,
) -> Result<Option<PathBuf>> {
    if !src.exists() {
        return Ok(None);
    }
    std::fs::create_dir_all(backups_dir)?;
    let ts = time::OffsetDateTime::now_utc().unix_timestamp();
    let short = &Uuid::now_v7().to_string()[..8];
    let dest = backups_dir.join(format!("{}-{}-{}", ts, slug, short));
    copy_skill_dir(src, &dest, false)?;

    // Prune oldest backups beyond max_backups
    if max_backups > 0
        && let Ok(entries) = std::fs::read_dir(backups_dir)
    {
        let mut dirs: Vec<(String, PathBuf)> = entries
            .flatten()
            .filter_map(|e| {
                let path = e.path();
                if path.is_dir() {
                    Some((e.file_name().to_string_lossy().to_string(), path))
                } else {
                    None
                }
            })
            .collect();
        dirs.sort_by(|a, b| a.0.cmp(&b.0));
        while dirs.len() > max_backups {
            let (_, oldest) = dirs.remove(0);
            let _ = retry_fs_op(|| std::fs::remove_dir_all(&oldest));
        }
    }

    Ok(Some(dest))
}

/// Two-phase same-volume sibling staging swap with rollback and Win32 transient lock retries (Part 2 §3.2).
pub fn materialize_copy(src: &Path, dest: &Path, expected_hash: &str) -> Result<()> {
    materialize_copy_inner(src, dest, expected_hash, false)
}

pub(crate) fn materialize_copy_inner(
    src: &Path,
    dest: &Path,
    expected_hash: &str,
    fail_step2_for_test: bool,
) -> Result<()> {
    let target_root = dest.parent().ok_or_else(|| {
        SkillError::InvalidArgs(format!(
            "destination '{}' has no parent directory",
            dest.display()
        ))
    })?;
    std::fs::create_dir_all(to_extended_length_path(target_root))?;
    sweep_stale_staging_dirs(target_root);

    let id = Uuid::now_v7().to_string();
    let tmp_dir = target_root.join(format!(".skilldeck-tmp-{}", id));
    let old_dir = target_root.join(format!(".skilldeck-old-{}", id));

    copy_skill_dir(src, &tmp_dir, false)?;

    let staged_hash = compute_skill_hash(&tmp_dir)?;
    if staged_hash != expected_hash {
        let _ = retry_fs_op(|| std::fs::remove_dir_all(to_extended_length_path(&tmp_dir)));
        return Err(SkillError::BlockedByPolicy(format!(
            "staged copy hash mismatch: expected {}, got {}",
            expected_hash, staged_hash
        )));
    }

    let ext_dest = to_extended_length_path(dest);
    let ext_tmp = to_extended_length_path(&tmp_dir);
    let ext_old = to_extended_length_path(&old_dir);

    let had_existing = std::fs::symlink_metadata(&ext_dest).is_ok();
    if had_existing {
        retry_fs_op(|| std::fs::rename(&ext_dest, &ext_old))?;
    }

    let step2_res = if fail_step2_for_test {
        Err(std::io::Error::other("simulated step 2 rename failure"))
    } else {
        retry_fs_op(|| std::fs::rename(&ext_tmp, &ext_dest))
    };

    if let Err(err) = step2_res {
        if had_existing && std::fs::symlink_metadata(&ext_old).is_ok() {
            let _ = retry_fs_op(|| std::fs::rename(&ext_old, &ext_dest));
        }
        let _ = retry_fs_op(|| std::fs::remove_dir_all(&ext_tmp));
        return Err(SkillError::Io(err));
    }

    if had_existing && std::fs::symlink_metadata(&ext_old).is_ok() {
        let _ = retry_fs_op(|| std::fs::remove_dir_all(&ext_old));
    }

    Ok(())
}

/// Removes a materialized skill directory or symlink cleanly.
pub fn remove_materialized_path(dest: &Path) -> Result<()> {
    let ext_dest = to_extended_length_path(dest);
    let Ok(meta) = std::fs::symlink_metadata(&ext_dest) else {
        return Ok(());
    };
    if meta.file_type().is_symlink() {
        retry_fs_op(|| {
            #[cfg(windows)]
            {
                std::fs::remove_dir(&ext_dest).or_else(|_| std::fs::remove_file(&ext_dest))
            }
            #[cfg(not(windows))]
            {
                std::fs::remove_file(&ext_dest)
            }
        })?;
    } else if meta.is_dir() {
        retry_fs_op(|| std::fs::remove_dir_all(&ext_dest))?;
    } else {
        retry_fs_op(|| std::fs::remove_file(&ext_dest))?;
    }
    Ok(())
}

/// Opt-in symlink placement (macOS/Linux default; blocked on Windows unless `force_windows_symlink`).
pub fn materialize_symlink(src: &Path, dest: &Path, force_windows_symlink: bool) -> Result<()> {
    #[cfg(windows)]
    if !force_windows_symlink {
        return Err(SkillError::BlockedByPolicy(
            "symlink mode is disabled by default on Windows because Claude Desktop (#68318) and Codex (#8400) skip symlinked skills; use copy mode or --force-symlink".into(),
        ));
    }
    let _ = force_windows_symlink;

    let target_root = dest.parent().ok_or_else(|| {
        SkillError::InvalidArgs(format!(
            "destination '{}' has no parent directory",
            dest.display()
        ))
    })?;
    std::fs::create_dir_all(target_root)?;

    let src_canon = std::fs::canonicalize(src)?;
    let root_canon = std::fs::canonicalize(target_root)?;
    let src_norm = normalize_path_key(&src_canon);
    let root_norm = normalize_path_key(&root_canon);
    if src_norm == root_norm
        || src_norm.starts_with(&format!("{}/", root_norm)) && root_norm == src_norm
    {
        return Err(SkillError::UnsupportedSymlink(
            "target root cannot alias canonical vault directory".into(),
        ));
    }
    if root_canon.starts_with(&src_canon) {
        return Err(SkillError::UnsupportedSymlink(
            "target root cannot be inside canonical vault skill directory".into(),
        ));
    }

    if std::fs::symlink_metadata(dest).is_ok() {
        remove_materialized_path(dest)?;
    }

    #[cfg(unix)]
    {
        let tmp = target_root.join(format!(".skilldeck-tmp-{}", Uuid::now_v7()));
        std::os::unix::fs::symlink(&src_canon, &tmp)?;
        std::fs::rename(&tmp, dest)?;
    }
    #[cfg(windows)]
    {
        std::os::windows::fs::symlink_dir(&src_canon, dest)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn atomic_swap_rolls_back_on_step2_failure() {
        let dir = tempdir().unwrap();
        let src = dir.path().join("vault_skill");
        let dest = dir.path().join("target/demo");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dest).unwrap();
        std::fs::write(
            src.join("SKILL.md"),
            "---\nname: demo\ndescription: new\n---\nnew",
        )
        .unwrap();
        std::fs::write(
            dest.join("SKILL.md"),
            "---\nname: demo\ndescription: old\n---\nold",
        )
        .unwrap();

        let expected = compute_skill_hash(&src).unwrap();
        let err = materialize_copy_inner(&src, &dest, &expected, true).unwrap_err();
        assert!(err.to_string().contains("simulated step 2"));

        let restored = std::fs::read_to_string(dest.join("SKILL.md")).unwrap();
        assert!(restored.contains("old"));
    }

    #[cfg(windows)]
    #[test]
    fn windows_sharing_violation_retry_succeeds() {
        use std::os::windows::fs::OpenOptionsExt;

        let dir = tempdir().unwrap();
        let locked_file = dir.path().join("locked.txt");
        std::fs::write(&locked_file, "initial").unwrap();

        let handle = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .share_mode(0)
            .open(&locked_file)
            .unwrap();

        let thread = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(120));
            drop(handle);
        });

        let target = dir.path().join("renamed.txt");
        retry_fs_op(|| std::fs::rename(&locked_file, &target)).unwrap();
        thread.join().unwrap();
        assert!(target.exists());
    }
}
