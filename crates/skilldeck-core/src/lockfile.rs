use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use crate::error::{Result, SkillError};

/// Deterministic project or global lockfile (`skilldeck.lock.json`, Part 1 §5).
/// Zero timestamps, sorted via BTreeMap/BTreeSet for merge-clean Git diffs.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SkillLockfile {
    pub version: u32,
    pub skills: BTreeMap<String, LockEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LockEntry {
    pub source_type: String,
    pub source: String,
    #[serde(rename = "ref", default, skip_serializing_if = "Option::is_none")]
    pub ref_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skill_path: Option<String>,
    pub computed_hash: String,
    pub sync_mode: String,
    pub targets: BTreeSet<String>,
}

impl Default for SkillLockfile {
    fn default() -> Self {
        Self {
            version: 1,
            skills: BTreeMap::new(),
        }
    }
}

impl SkillLockfile {
    pub fn load(path: &Path) -> Result<Self> {
        let raw = std::fs::read_to_string(path)?;
        let lf: Self = serde_json::from_str(&raw)
            .map_err(|e| SkillError::Serialization(format!("invalid lockfile JSON: {}", e)))?;
        if lf.version != 1 {
            return Err(SkillError::InvalidArgs(format!(
                "unsupported lockfile version {}; expected 1",
                lf.version
            )));
        }
        Ok(lf)
    }

    pub fn to_deterministic_json(&self) -> Result<String> {
        let mut s = serde_json::to_string_pretty(self)
            .map_err(|e| SkillError::Serialization(format!("lockfile serialize error: {}", e)))?;
        s.push('\n');
        Ok(s)
    }

    pub fn write(&self, path: &Path) -> Result<()> {
        let json = self.to_deterministic_json()?;
        std::fs::write(path, json)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lockfile_deterministic_btreemap_order() {
        let mut lf1 = SkillLockfile::default();
        let mut targets1 = BTreeSet::new();
        targets1.insert("universal_agents".into());
        targets1.insert("claude".into());

        lf1.skills.insert(
            "zeta".into(),
            LockEntry {
                source_type: "github".into(),
                source: "owner/zeta".into(),
                ref_name: Some("main".into()),
                commit: Some("a".repeat(40)),
                skill_path: Some("SKILL.md".into()),
                computed_hash: "sha256:1111".into(),
                sync_mode: "copy".into(),
                targets: targets1.clone(),
            },
        );
        lf1.skills.insert(
            "alpha".into(),
            LockEntry {
                source_type: "local".into(),
                source: "./skills/alpha".into(),
                ref_name: None,
                commit: None,
                skill_path: None,
                computed_hash: "sha256:2222".into(),
                sync_mode: "copy".into(),
                targets: targets1.clone(),
            },
        );

        let mut lf2 = SkillLockfile::default();

        lf2.skills.insert("alpha".into(), lf1.skills["alpha"].clone());
        lf2.skills.insert("zeta".into(), lf1.skills["zeta"].clone());

        let j1 = lf1.to_deterministic_json().unwrap();
        let j2 = lf2.to_deterministic_json().unwrap();
        assert_eq!(j1, j2);
        assert!(!j1.contains("updatedAt"));
        assert!(!j1.contains("installedAt"));
    }
}
