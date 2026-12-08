use std::path::{Component, Path, PathBuf};

use crate::error::{Result, SkillError};

/// Canonical Skilldeck vault directory layout (`~/.skilldeck/` or `SKILLDECK_HOME`).
#[derive(Debug, Clone)]
pub struct VaultLayout {
    pub home: PathBuf,
}

impl VaultLayout {
    /// Resolves the vault root from `SKILLDECK_HOME` (must be absolute) or `%USERPROFILE%\.skilldeck` / `$HOME/.skilldeck`.
    pub fn resolve() -> Result<Self> {
        if let Ok(raw) = std::env::var("SKILLDECK_HOME") {
            let trimmed = raw.trim();
            if !trimmed.is_empty() {
                let path = PathBuf::from(trimmed);
                if !path.is_absolute() {
                    return Err(SkillError::InvalidArgs(format!(
                        "SKILLDECK_HOME must be an absolute path, got '{}'",
                        trimmed
                    )));
                }
                return Ok(Self { home: path });
            }
        }
        let user_home = user_home_dir().ok_or_else(|| {
            SkillError::Config("could not determine user home directory (USERPROFILE/HOME)".into())
        })?;
        Ok(Self {
            home: user_home.join(".skilldeck"),
        })
    }

    pub fn from_home(home: impl Into<PathBuf>) -> Result<Self> {
        let home = home.into();
        if !home.is_absolute() {
            return Err(SkillError::InvalidArgs(format!(
                "vault home must be an absolute path, got '{}'",
                home.display()
            )));
        }
        Ok(Self { home })
    }

    pub fn config_toml(&self) -> PathBuf {
        self.home.join("config.toml")
    }

    pub fn adapters_toml(&self) -> PathBuf {
        self.home.join("adapters.toml")
    }

    pub fn vault_db(&self) -> PathBuf {
        self.home.join("vault.db")
    }

    pub fn store_dir(&self) -> PathBuf {
        self.home.join("store")
    }

    pub fn skill_dir(&self, slug: &str) -> PathBuf {
        self.store_dir().join(slug)
    }

    pub fn quarantine_dir(&self) -> PathBuf {
        self.home.join("quarantine")
    }

    pub fn quarantine_item_dir(&self, id: &str) -> PathBuf {
        self.quarantine_dir().join(id)
    }

    pub fn quarantine_src_dir(&self, id: &str) -> PathBuf {
        self.quarantine_item_dir(id).join("src")
    }

    /// Resolves the Quarantine item's working source directory (`v0.6.1` `src/` with legacy `staged/` fallback).
    pub fn resolve_quarantine_content_dir(&self, id: &str) -> PathBuf {
        let item_dir = self.quarantine_item_dir(id);
        let src = item_dir.join("src");
        if src.exists() {
            return src;
        }
        let staged = item_dir.join("staged");
        if staged.exists() {
            return staged;
        }
        src
    }

    pub fn rules_dir(&self) -> PathBuf {
        self.home.join("rules")
    }

    pub fn tools_dir(&self) -> PathBuf {
        self.home.join("tools")
    }

    pub fn runner_dir(&self) -> PathBuf {
        self.quarantine_dir().join("_runner")
    }

    pub fn backups_dir(&self) -> PathBuf {
        self.home.join("backups")
    }

    /// Returns true when a legacy v0.5 Vault store exists on disk with at least one entry.
    pub fn has_legacy_vault_store(&self) -> bool {
        let store = self.store_dir();
        if !store.is_dir() {
            return false;
        }
        std::fs::read_dir(store)
            .map(|mut it| it.next().is_some())
            .unwrap_or(false)
    }

    /// Creates the required subdirectories inside the Skilldeck home root without mutating legacy store/.
    pub fn ensure_dirs(&self) -> Result<()> {
        std::fs::create_dir_all(&self.home)?;
        std::fs::create_dir_all(self.quarantine_dir())?;
        std::fs::create_dir_all(self.runner_dir())?;
        std::fs::create_dir_all(self.rules_dir())?;
        std::fs::create_dir_all(self.tools_dir())?;
        Ok(())
    }
}

/// Returns the user's home directory across Windows and Unix.
pub fn user_home_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        std::env::var_os("USERPROFILE")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| {
                let drive = std::env::var_os("HOMEDRIVE")?;
                let path = std::env::var_os("HOMEPATH")?;
                let mut combined = PathBuf::from(drive);
                combined.push(path);
                Some(combined)
            })
            .or_else(|| std::env::var_os("HOME").filter(|v| !v.is_empty()).map(PathBuf::from))
    }
    #[cfg(not(windows))]
    {
        std::env::var_os("HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    }
}

/// Expands leading `~/` or `~\` against the user's home directory.
pub fn expand_tilde(template: &str) -> PathBuf {
    if template == "~" {
        return user_home_dir().unwrap_or_else(|| PathBuf::from("~"));
    }
    if let Some(rest) = template.strip_prefix("~/").or_else(|| template.strip_prefix("~\\"))
        && let Some(home) = user_home_dir()
    {
        let mut out = home;
        for part in rest.split(['/', '\\']).filter(|s| !s.is_empty()) {
            out.push(part);
        }
        return out;
    }
    PathBuf::from(template)
}

/// Produces a deterministic comparison key for filesystem paths (Part 1 §3.4).
///
/// - Strips `\\?\` and `\\?\UNC\` verbatim prefixes
/// - Converts `\` to `/`
/// - Resolves `.` / `..` lexically where possible
/// - Strips trailing `/` (preserving `/` and Windows drive roots like `c:/`)
/// - Lowercases ASCII on Windows (or everywhere for drive-letter paths)
pub fn normalize_path_key(path: &Path) -> String {
    let raw = path.to_string_lossy();
    normalize_path_str(&raw)
}

pub fn normalize_path_str(raw: &str) -> String {
    let stripped = if let Some(unc) = raw.strip_prefix(r"\\?\UNC\") {
        format!("//{}", unc)
    } else if let Some(verbatim) = raw.strip_prefix(r"\\?\") {
        verbatim.to_string()
    } else {
        raw.to_string()
    };

    let slashed = stripped.replace('\\', "/");
    let is_unc = slashed.starts_with("//");
    let parts: Vec<&str> = slashed.split('/').collect();
    let mut stack: Vec<String> = Vec::new();
    let mut prefix_root: Option<String> = None;

    for (idx, part) in parts.iter().enumerate() {
        if idx == 0 && !is_unc && part.is_empty() && slashed.starts_with('/') {
            prefix_root = Some("/".to_string());
            continue;
        }
        if idx == 0 && part.len() == 2 && part.as_bytes()[1] == b':' && part.as_bytes()[0].is_ascii_alphabetic() {
            prefix_root = Some(format!("{}:/", part.chars().next().unwrap().to_ascii_lowercase()));
            continue;
        }
        if part.is_empty() || *part == "." {
            continue;
        }
        if *part == ".." {
            if let Some(last) = stack.last()
                && last != ".."
            {
                stack.pop();
            } else if prefix_root.is_none() {
                stack.push("..".to_string());
            }
            continue;
        }
        stack.push((*part).to_string());
    }

    let mut joined = if is_unc {
        format!("//{}", stack.join("/"))
    } else if let Some(root) = prefix_root {
        if stack.is_empty() {
            root
        } else {
            format!("{}{}", root, stack.join("/"))
        }
    } else {
        stack.join("/")
    };

    if joined.len() > 1 && !(joined.len() == 3 && joined.ends_with(":/")) {
        while joined.ends_with('/') {
            joined.pop();
        }
    }

    #[cfg(windows)]
    {
        joined.make_ascii_lowercase();
    }
    #[cfg(not(windows))]
    {
        // Even on non-Windows hosts, normalize Windows drive-prefixed paths consistently in tests.
        if joined.len() >= 2 && joined.as_bytes()[1] == b':' && joined.as_bytes()[0].is_ascii_alphabetic() {
            joined.make_ascii_lowercase();
        }
    }

    joined
}

/// Converts a Windows path exceeding 240 UTF-16 code units into a verbatim `\\?\` path.
pub fn to_extended_length_path(path: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        let s = path.to_string_lossy();
        if s.starts_with(r"\\?\") {
            return path.to_path_buf();
        }
        let utf16_len: usize = s.encode_utf16().count();
        if utf16_len > 240 {
            let abs = if path.is_absolute() {
                path.to_path_buf()
            } else {
                std::env::current_dir()
                    .map(|cwd| cwd.join(path))
                    .unwrap_or_else(|_| path.to_path_buf())
            };
            let abs_clean = clean_lexical_path(&abs);
            let abs_str = abs_clean.to_string_lossy();
            if let Some(unc) = abs_str.strip_prefix(r"\\") {
                return PathBuf::from(format!(r"\\?\UNC\{}", unc));
            }
            return PathBuf::from(format!(r"\\?\{}", abs_str));
        }
        path.to_path_buf()
    }
    #[cfg(not(windows))]
    {
        path.to_path_buf()
    }
}

/// Validates that an identifier (such as a quarantine UUID) is a single safe path segment.
pub fn validate_single_segment_id(id: &str) -> Result<()> {
    if id.is_empty()
        || id == "."
        || id == ".."
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(SkillError::InvalidArgs(format!(
            "invalid identifier '{}': must be non-empty alphanumeric/hyphen/underscore",
            id
        )));
    }
    Ok(())
}

/// Validates a safe relative path inside a skill directory (rejects `..`, root prefixes, NUL bytes).
pub fn validate_skill_rel_path(rel: &str) -> Result<PathBuf> {
    if rel.is_empty() || rel.contains('\0') {
        return Err(SkillError::InvalidArgs("relative path cannot be empty or contain NUL".into()));
    }
    let normalized = rel.replace('\\', "/");
    let p = Path::new(&normalized);
    let mut out = PathBuf::new();
    for comp in p.components() {
        match comp {
            Component::Normal(seg) => {
                let s = seg.to_string_lossy();
                if s.contains('\x1b') {
                    return Err(SkillError::InvalidArgs(
                        "relative path contains ANSI escape bytes".into(),
                    ));
                }
                out.push(seg);
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(SkillError::InvalidArgs(format!(
                    "invalid path traversal component in '{}'",
                    rel
                )));
            }
        }
    }
    if out.as_os_str().is_empty() {
        return Err(SkillError::InvalidArgs(format!(
            "relative path '{}' resolved to empty path",
            rel
        )));
    }
    Ok(out)
}

#[allow(dead_code)]
fn clean_lexical_path(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_path_normalization_handles_slashes_verbatim_and_case() {
        let a = normalize_path_str(r"\\?\D:\Projects\My-App\");
        let b = normalize_path_str("d:/projects/my-app");
        let c = normalize_path_str(r"D:\Projects\.\My-App\sub\..");
        assert_eq!(a, "d:/projects/my-app");
        assert_eq!(a, b);
        assert_eq!(a, c);
    }

    #[test]
    fn validate_rel_path_blocks_traversal() {
        assert!(validate_skill_rel_path("../secret.txt").is_err());
        assert!(validate_skill_rel_path("/etc/passwd").is_err());
        assert!(validate_skill_rel_path("scripts/run.py").is_ok());
    }
}
