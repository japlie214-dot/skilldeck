use serde::{Deserialize, Serialize};
use std::fmt;

use crate::error::{Result, SkillError};

const WINDOWS_RESERVED: &[&str] = &[
    "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8",
    "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SlugWarning {
    pub code: String,
    pub message: String,
}

/// Validated canonical skill folder slug (`[a-z0-9]+(-[a-z0-9]+)*`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SkillSlug(String);

impl SkillSlug {
    /// Strict validation for new skills, remote installs, and CLI slug arguments.
    pub fn parse_strict(raw: &str) -> Result<Self> {
        check_hard_safety(raw)?;

        if raw.is_empty() || raw.len() > 64 {
            return Err(SkillError::InvalidArgs(format!(
                "skill slug '{}' must be 1..=64 characters",
                raw
            )));
        }

        if !is_strict_slug_chars(raw) {
            return Err(SkillError::InvalidArgs(format!(
                "skill slug '{}' must match ^[a-z0-9]+(-[a-z0-9]+)*$",
                raw
            )));
        }

        check_windows_reserved(raw)?;
        Ok(Self(raw.to_string()))
    }

    /// Lenient validation for adopting pre-existing local skills on disk.
    /// Sanitizes uppercase/underscores/spaces into a safe vault slug and returns warnings.
    pub fn parse_lenient(raw_name: &str, folder_name: Option<&str>) -> Result<(Self, Vec<SlugWarning>)> {
        let source = folder_name.unwrap_or(raw_name);
        check_hard_safety(raw_name)?;
        check_hard_safety(source)?;

        let mut warnings = Vec::new();
        if let Some(folder) = folder_name
            && folder != raw_name
        {
            warnings.push(SlugWarning {
                code: "spec.name_folder_mismatch".into(),
                message: format!(
                    "frontmatter name '{}' does not match folder name '{}'",
                    raw_name, folder
                ),
            });
        }

        if source.len() > 64 {
            warnings.push(SlugWarning {
                code: "spec.slug_too_long".into(),
                message: format!("slug '{}' exceeds 64 chars and will be truncated", source),
            });
        }

        if !is_strict_slug_chars(source) {
            warnings.push(SlugWarning {
                code: "spec.slug_sanitized".into(),
                message: format!(
                    "slug '{}' contains non-canonical characters and was sanitized",
                    source
                ),
            });
        }

        let sanitized = sanitize_to_slug(source);
        if sanitized.is_empty() {
            return Err(SkillError::InvalidArgs(format!(
                "cannot derive valid slug from '{}'",
                source
            )));
        }

        check_windows_reserved(&sanitized)?;
        Ok((Self(sanitized), warnings))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for SkillSlug {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl AsRef<str> for SkillSlug {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

fn check_hard_safety(raw: &str) -> Result<()> {
    if raw.trim().is_empty() {
        return Err(SkillError::InvalidArgs("skill slug cannot be empty".into()));
    }
    if raw.contains('/') || raw.contains('\\') || raw.contains("..") {
        return Err(SkillError::InvalidArgs(format!(
            "skill slug '{}' contains illegal path traversal characters",
            raw
        )));
    }
    if raw.chars().any(|c| c == '\0' || c.is_control()) {
        return Err(SkillError::InvalidArgs(
            "skill slug contains control or NUL characters".into(),
        ));
    }
    Ok(())
}

fn check_windows_reserved(slug: &str) -> Result<()> {
    let stem = slug.split('.').next().unwrap_or(slug).to_ascii_lowercase();
    if WINDOWS_RESERVED.contains(&stem.as_str()) {
        return Err(SkillError::InvalidArgs(format!(
            "skill slug '{}' is a reserved Windows device name",
            slug
        )));
    }
    Ok(())
}

fn is_strict_slug_chars(s: &str) -> bool {
    if s.is_empty() || s.starts_with('-') || s.ends_with('-') || s.contains("--") {
        return false;
    }
    s.bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn sanitize_to_slug(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len().min(64));
    let mut prev_hyphen = true; // suppresses leading hyphen

    for ch in raw.chars() {
        if out.len() >= 64 {
            break;
        }
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_hyphen = false;
        } else if !prev_hyphen {
            out.push('-');
            prev_hyphen = true;
        }
    }

    while out.ends_with('-') {
        out.pop();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slug_rejects_windows_reserved_and_traversal() {
        for bad in [
            "con",
            "NUL",
            "com1",
            "lpt9",
            "../escape",
            "foo/bar",
            "foo\\bar",
            "bad\x1b[31m",
            "bad\0slug",
            "UpperCase",
            "has_underscore",
            "-leading",
            "trailing-",
            "double--dash",
        ] {
            assert!(
                SkillSlug::parse_strict(bad).is_err(),
                "expected strict rejection for '{}'",
                bad
            );
        }

        assert_eq!(SkillSlug::parse_strict("rust-core-v2").unwrap().as_str(), "rust-core-v2");
    }

    #[test]
    fn lenient_adoption_warns_and_sanitizes() {
        let (slug, warnings) = SkillSlug::parse_lenient("MySkill", Some("my_skill_folder")).unwrap();
        assert_eq!(slug.as_str(), "my-skill-folder");
        assert!(warnings.iter().any(|w| w.code == "spec.name_folder_mismatch"));
        assert!(warnings.iter().any(|w| w.code == "spec.slug_sanitized"));
        assert!(SkillSlug::parse_lenient("con", Some("con")).is_err());
    }
}
