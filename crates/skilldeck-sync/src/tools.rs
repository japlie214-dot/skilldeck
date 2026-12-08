use flate2::read::GzDecoder;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::{Cursor, Read};
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tar::Archive;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use zip::ZipArchive;

use skilldeck_core::{Result, SkillError, ToolVersionRecord, VaultDb, VaultLayout, now_rfc3339};
use skilldeck_lint::HOOKS_RULES_YAML;

pub const TOOL_IDS: &[&str] = &["uv", "skillspector", "trivy", "opengrep"];
const CHECK_CADENCE_DAYS: i64 = 7;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolRuntimeInfo {
    #[serde(flatten)]
    pub record: ToolVersionRecord,
    pub display_name: String,
    pub role: String,
    pub rules_present: bool,
    pub policy_note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolsOverview {
    pub tools: Vec<ToolRuntimeInfo>,
    pub tools_dir: String,
    pub check_stale: bool,
    pub docker_available: bool,
}

#[derive(Debug, Deserialize)]
struct GitHubRelease {
    tag_name: String,
    #[serde(default)]
    assets: Vec<GitHubAsset>,
}

#[derive(Debug, Deserialize)]
struct GitHubAsset {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    digest: Option<String>,
}

#[derive(Debug, Deserialize)]
struct PyPiPackage {
    info: PyPiInfo,
}

#[derive(Debug, Deserialize)]
struct PyPiInfo {
    version: String,
}

#[derive(Debug, Deserialize)]
struct GitHubTag {
    name: String,
}

fn http_client() -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .user_agent(concat!("skilldeck/", env!("CARGO_PKG_VERSION")))
        .timeout(Duration::from_secs(45))
        .build()
        .map_err(|e| SkillError::NetworkOrGit(format!("http client init failed: {}", e)))
}

/// Computes lowercase hex SHA-256 of arbitrary bytes.
pub fn compute_sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
}

/// Verifies downloaded bytes match an expected lowercase/uppercase hex SHA-256 digest.
pub fn verify_sha256_bytes(label: &str, bytes: &[u8], expected_hex: &str) -> Result<()> {
    let clean_expected = expected_hex
        .trim()
        .strip_prefix("sha256:")
        .unwrap_or(expected_hex.trim())
        .to_ascii_lowercase();
    let actual = compute_sha256_hex(bytes);
    if actual != clean_expected {
        return Err(SkillError::ZipSecurity(format!(
            "SHA-256 verification failed for {}: expected {}, got {}",
            label, clean_expected, actual
        )));
    }
    Ok(())
}

/// Parses a `sha256` sidecar file (`<hash>  <filename>` or bare hex) or multi-line `checksums.txt`.
pub fn parse_checksum_for_asset(checksum_text: &str, asset_name: &str) -> Option<String> {
    let lines: Vec<&str> = checksum_text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    if lines.len() == 1 {
        let first_tok = lines[0].split_whitespace().next()?;
        if first_tok.len() == 64 && first_tok.chars().all(|c| c.is_ascii_hexdigit()) {
            return Some(first_tok.to_ascii_lowercase());
        }
    }
    for line in lines {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() >= 2 {
            let hash = parts[0].trim();
            let file_tok = parts[1].trim().trim_start_matches('*');
            let file_base = file_tok.rsplit('/').next().unwrap_or(file_tok);
            if (file_base == asset_name || file_tok == asset_name)
                && hash.len() == 64
                && hash.chars().all(|c| c.is_ascii_hexdigit())
            {
                return Some(hash.to_ascii_lowercase());
            }
        }
    }
    None
}

pub fn uv_binary_path(layout: &VaultLayout) -> PathBuf {
    let exe = if cfg!(windows) { "uv.exe" } else { "uv" };
    layout.tools_dir().join("uv").join(exe)
}

pub fn trivy_binary_path(layout: &VaultLayout) -> PathBuf {
    let exe = if cfg!(windows) { "trivy.exe" } else { "trivy" };
    layout.tools_dir().join("trivy").join(exe)
}

pub fn opengrep_dir(layout: &VaultLayout) -> PathBuf {
    layout.tools_dir().join("opengrep")
}

pub fn opengrep_binary_path(layout: &VaultLayout) -> PathBuf {
    let exe = if cfg!(windows) {
        "opengrep.exe"
    } else {
        "opengrep"
    };
    opengrep_dir(layout).join(exe)
}

pub fn opengrep_rules_dir(layout: &VaultLayout) -> PathBuf {
    opengrep_dir(layout).join("opengrep-rules")
}

pub fn opengrep_hooks_rules_path(layout: &VaultLayout) -> PathBuf {
    opengrep_dir(layout).join("hooks_rules.yaml")
}

pub fn skillspector_venv_dir(layout: &VaultLayout) -> PathBuf {
    layout.tools_dir().join("skillspector").join(".venv")
}

pub fn skillspector_binary_path(layout: &VaultLayout) -> PathBuf {
    let venv = skillspector_venv_dir(layout);
    let bin_dir = if cfg!(windows) {
        venv.join("Scripts")
    } else {
        venv.join("bin")
    };
    for cand in if cfg!(windows) {
        ["skillspector.exe", "nvidia-skillspector.exe"]
    } else {
        ["skillspector", "nvidia-skillspector"]
    } {
        let p = bin_dir.join(cand);
        if p.is_file() {
            return p;
        }
    }
    bin_dir.join(if cfg!(windows) {
        "skillspector.exe"
    } else {
        "skillspector"
    })
}

pub fn tool_binary_path(layout: &VaultLayout, tool_id: &str) -> PathBuf {
    match tool_id {
        "uv" => uv_binary_path(layout),
        "skillspector" => skillspector_binary_path(layout),
        "trivy" => trivy_binary_path(layout),
        "opengrep" => opengrep_binary_path(layout),
        _ => layout.tools_dir().join(tool_id),
    }
}

/// Checks if error output / OS error indicates Windows App Control / WDAC / AppLocker blocked an unsigned `.pyd` or DLL.
pub fn is_wdac_policy_block(err_msg: &str, os_raw_code: Option<i32>) -> bool {
    if os_raw_code == Some(4551) {
        return true;
    }
    let lower = err_msg.to_ascii_lowercase();
    lower.contains("4551")
        || lower.contains("application control")
        || lower.contains("applocker")
        || lower.contains("wdac")
        || lower.contains("dll load failed")
        || lower.contains("device guard")
}

fn probe_binary_version(path: &Path, args: &[&str]) -> (Option<String>, Option<String>) {
    if !path.is_file() {
        return (None, None);
    }
    match Command::new(path).args(args).output() {
        Ok(out) => {
            let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
            let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
            let combined = format!("{}\n{}", stdout, stderr);
            if !out.status.success() {
                if is_wdac_policy_block(&combined, out.status.code()) {
                    return (
                        None,
                        Some(
                            "Blocked by Windows App Control (unsigned .pyd); Docker fallback available"
                                .to_string(),
                        ),
                    );
                }
                return (None, Some(format!("Probe failed: {}", combined.trim())));
            }
            let ver = extract_version_token(&combined);
            (ver, None)
        }
        Err(e) => {
            let msg = e.to_string();
            if is_wdac_policy_block(&msg, e.raw_os_error()) {
                (
                    None,
                    Some(
                        "Blocked by Windows App Control (unsigned .pyd); Docker fallback available"
                            .to_string(),
                    ),
                )
            } else {
                (None, Some(msg))
            }
        }
    }
}

fn extract_version_token(raw: &str) -> Option<String> {
    for tok in raw.split_whitespace() {
        let cleaned =
            tok.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '.' && c != '-');
        let stripped = cleaned.strip_prefix('v').unwrap_or(cleaned);
        let mut parts = stripped.split('.');
        if let (Some(a), Some(b)) = (parts.next(), parts.next())
            && a.chars().all(|c| c.is_ascii_digit())
            && b.chars().all(|c| c.is_ascii_digit())
        {
            return Some(stripped.to_string());
        }
    }
    None
}

pub fn normalize_version_str(v: &str) -> String {
    v.trim().strip_prefix('v').unwrap_or(v.trim()).to_string()
}

/// Checks if a RFC3339 `last_checked_at` timestamp is older than 7 days or absent.
pub fn is_check_timestamp_stale(last_checked_at: Option<&str>, now: OffsetDateTime) -> bool {
    let Some(raw) = last_checked_at else {
        return true;
    };
    let Ok(parsed) = OffsetDateTime::parse(raw.trim(), &Rfc3339) else {
        return true;
    };
    (now - parsed).whole_days() >= CHECK_CADENCE_DAYS
}

fn docker_is_available() -> bool {
    Command::new("docker")
        .arg("--version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

fn tool_metadata(tool_id: &str) -> (&'static str, &'static str) {
    match tool_id {
        "uv" => (
            "uv Python Manager",
            "Manages isolated Python 3.13 venv for SkillSpector",
        ),
        "skillspector" => (
            "NVIDIA SkillSpector",
            "Skill-native static analyzer, AST inspection, and SARIF emitter",
        ),
        "trivy" => (
            "Aqua Trivy",
            "Lockfile vulnerabilities, IaC misconfigs, and secrets",
        ),
        "opengrep" => (
            "Opengrep + AikidoSec Rules",
            "Multi-language script SAST and custom plugin hook rules",
        ),
        _ => ("Tool", "Managed security scanner"),
    }
}

fn default_tool_record(tool_id: &str, layout: &VaultLayout) -> (ToolVersionRecord, Option<String>) {
    let bin = tool_binary_path(layout, tool_id);
    let version_args: &[&str] = match tool_id {
        "uv" => &["--version"],
        "skillspector" => &["--version"],
        "trivy" => &["version"],
        "opengrep" => &["--version"],
        _ => &["--version"],
    };
    let (installed_version, policy_note) = probe_binary_version(&bin, version_args);
    let status = if policy_note
        .as_deref()
        .is_some_and(|n| n.contains("Windows App Control"))
    {
        "blocked_policy".to_string()
    } else if bin.is_file() && installed_version.is_some() {
        "installed".to_string()
    } else if bin.is_file() {
        "installed".to_string()
    } else {
        "missing".to_string()
    };

    let rec = ToolVersionRecord {
        tool_id: tool_id.to_string(),
        installed_version,
        latest_version: None,
        binary_path: bin.is_file().then(|| bin.to_string_lossy().to_string()),
        last_checked_at: None,
        status,
    };
    (rec, policy_note)
}

/// Builds a snapshot of local scanner status without making network calls.
pub fn build_tools_overview(db: &VaultDb, layout: &VaultLayout) -> Result<ToolsOverview> {
    let persisted = db.list_tool_versions()?;
    let now = OffsetDateTime::now_utc();
    let mut check_stale = false;
    let mut tools = Vec::new();

    for &tool_id in TOOL_IDS {
        let (mut rec, policy_note) = default_tool_record(tool_id, layout);
        if let Some(prev) = persisted.iter().find(|p| p.tool_id == tool_id) {
            rec.latest_version = prev.latest_version.clone();
            rec.last_checked_at = prev.last_checked_at.clone();
            if rec.status == "installed" {
                if let (Some(inst), Some(lat)) = (
                    rec.installed_version.as_deref(),
                    rec.latest_version.as_deref(),
                ) {
                    rec.status = if normalize_version_str(inst) == normalize_version_str(lat) {
                        "up_to_date".into()
                    } else {
                        "update_available".into()
                    };
                } else {
                    rec.status = "up_to_date".into();
                }
            }
        }
        if is_check_timestamp_stale(rec.last_checked_at.as_deref(), now) {
            check_stale = true;
        }
        let (display_name, role) = tool_metadata(tool_id);
        let rules_present = match tool_id {
            "opengrep" => {
                opengrep_rules_dir(layout).is_dir() && opengrep_hooks_rules_path(layout).is_file()
            }
            _ => rec.binary_path.is_some(),
        };
        tools.push(ToolRuntimeInfo {
            record: rec,
            display_name: display_name.into(),
            role: role.into(),
            rules_present,
            policy_note,
        });
    }

    Ok(ToolsOverview {
        tools,
        tools_dir: layout.tools_dir().to_string_lossy().to_string(),
        check_stale,
        docker_available: docker_is_available(),
    })
}

async fn fetch_github_release(client: &reqwest::Client, repo: &str) -> Result<GitHubRelease> {
    let url = format!("https://api.github.com/repos/{}/releases/latest", repo);
    let resp = client
        .get(&url)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(|e| SkillError::NetworkOrGit(format!("GitHub API error for {}: {}", repo, e)))?;
    if !resp.status().is_success() {
        return Err(SkillError::NetworkOrGit(format!(
            "GitHub API HTTP {} for {}",
            resp.status(),
            repo
        )));
    }
    resp.json::<GitHubRelease>()
        .await
        .map_err(|e| SkillError::NetworkOrGit(format!("Invalid GitHub JSON for {}: {}", repo, e)))
}

async fn fetch_skillspector_latest(client: &reqwest::Client) -> Result<String> {
    let pypi_url = "https://pypi.org/pypi/skillspector/json";
    if let Ok(resp) = client.get(pypi_url).send().await
        && resp.status().is_success()
        && let Ok(pkg) = resp.json::<PyPiPackage>().await
    {
        return Ok(normalize_version_str(&pkg.info.version));
    }
    if let Ok(rel) = fetch_github_release(client, "NVIDIA/SkillSpector").await {
        return Ok(normalize_version_str(&rel.tag_name));
    }
    let tags_url = "https://api.github.com/repos/NVIDIA/SkillSpector/tags";
    let resp = client
        .get(tags_url)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(|e| SkillError::NetworkOrGit(format!("SkillSpector tag check failed: {}", e)))?;
    let tags = resp
        .json::<Vec<GitHubTag>>()
        .await
        .map_err(|e| SkillError::NetworkOrGit(format!("SkillSpector tags JSON failed: {}", e)))?;
    tags.first()
        .map(|t| normalize_version_str(&t.name))
        .ok_or_else(|| SkillError::NotFound("SkillSpector release/tag not found".into()))
}

/// Checks latest upstream versions for `uv`, `skillspector`, `trivy`, and `opengrep`,
/// updating `tool_versions` in SQLite (`last_checked_at`).
pub async fn check_tool_versions(
    db_arc: &Arc<Mutex<VaultDb>>,
    layout: &VaultLayout,
) -> Result<ToolsOverview> {
    let client = http_client()?;
    let now = now_rfc3339();

    let (uv_res, sp_res, trivy_res, og_res) = tokio::join!(
        fetch_github_release(&client, "astral-sh/uv"),
        fetch_skillspector_latest(&client),
        fetch_github_release(&client, "aquasecurity/trivy"),
        fetch_github_release(&client, "opengrep/opengrep"),
    );

    let latest_map = [
        (
            "uv",
            uv_res.ok().map(|r| normalize_version_str(&r.tag_name)),
        ),
        ("skillspector", sp_res.ok()),
        (
            "trivy",
            trivy_res.ok().map(|r| normalize_version_str(&r.tag_name)),
        ),
        (
            "opengrep",
            og_res.ok().map(|r| normalize_version_str(&r.tag_name)),
        ),
    ];

    let db = db_arc.lock().expect("db mutex poisoned");
    for (tool_id, latest_opt) in latest_map {
        let (mut rec, policy_note) = default_tool_record(tool_id, layout);
        if let Some(lat) = latest_opt {
            rec.last_checked_at = Some(now.clone());
            rec.latest_version = Some(lat.clone());
            if policy_note
                .as_deref()
                .is_some_and(|n| n.contains("Windows App Control"))
            {
                rec.status = "blocked_policy".into();
            } else if let Some(inst) = rec.installed_version.as_deref() {
                rec.status = if normalize_version_str(inst) == normalize_version_str(&lat) {
                    "up_to_date".into()
                } else {
                    "update_available".into()
                };
            }
        }
        db.upsert_tool_version(&rec)?;
    }

    build_tools_overview(&db, layout)
}

fn select_uv_asset(assets: &[GitHubAsset]) -> Result<&GitHubAsset> {
    let preferred: &[&str] = if cfg!(all(target_os = "windows", target_arch = "x86_64")) {
        &["uv-x86_64-pc-windows-msvc.zip"]
    } else if cfg!(all(target_os = "windows", target_arch = "aarch64")) {
        &["uv-aarch64-pc-windows-msvc.zip"]
    } else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        &["uv-aarch64-apple-darwin.tar.gz"]
    } else if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
        &["uv-x86_64-apple-darwin.tar.gz"]
    } else if cfg!(all(target_os = "linux", target_arch = "aarch64")) {
        &["uv-aarch64-unknown-linux-gnu.tar.gz"]
    } else {
        &["uv-x86_64-unknown-linux-gnu.tar.gz"]
    };
    preferred
        .iter()
        .find_map(|name| assets.iter().find(|a| a.name == *name))
        .ok_or_else(|| SkillError::NotFound("No matching uv release asset for this OS/arch".into()))
}

fn select_trivy_asset<'a>(assets: &'a [GitHubAsset], ver: &str) -> Result<&'a GitHubAsset> {
    let suffix = if cfg!(all(target_os = "windows", target_arch = "x86_64")) {
        format!("trivy_{}_windows-64bit.zip", ver)
    } else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        format!("trivy_{}_macOS-ARM64.tar.gz", ver)
    } else if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
        format!("trivy_{}_macOS-64bit.tar.gz", ver)
    } else if cfg!(all(target_os = "linux", target_arch = "aarch64")) {
        format!("trivy_{}_Linux-ARM64.tar.gz", ver)
    } else {
        format!("trivy_{}_Linux-64bit.tar.gz", ver)
    };
    assets
        .iter()
        .find(|a| a.name.eq_ignore_ascii_case(&suffix))
        .ok_or_else(|| SkillError::NotFound(format!("Trivy asset '{}' not found", suffix)))
}

fn select_opengrep_asset(assets: &[GitHubAsset]) -> Result<&GitHubAsset> {
    let candidates: &[&str] = if cfg!(target_os = "windows") {
        &["opengrep_windows_x86.zip", "opengrep_windows_x86.exe"]
    } else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        &["opengrep_osx_arm64", "opengrep-arm64-osx.tar.gz"]
    } else if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
        &["opengrep_osx_x86", "opengrep-x86_64-osx.tar.gz"]
    } else if cfg!(all(target_os = "linux", target_arch = "aarch64")) {
        &["opengrep_manylinux_aarch64", "opengrep_linux_aarch64"]
    } else {
        &["opengrep_manylinux_x86", "opengrep_linux_x86"]
    };
    candidates
        .iter()
        .find_map(|name| assets.iter().find(|a| a.name == *name))
        .ok_or_else(|| SkillError::NotFound("No matching Opengrep binary asset found".into()))
}

async fn resolve_asset_sha256(
    client: &reqwest::Client,
    release: &GitHubRelease,
    asset: &GitHubAsset,
) -> Result<Option<String>> {
    if let Some(d) = &asset.digest {
        let trimmed = d.trim();
        if let Some(hex) = trimmed.strip_prefix("sha256:") {
            return Ok(Some(hex.to_ascii_lowercase()));
        }
    }
    let sha_name = format!("{}.sha256", asset.name);
    let sidecar = release.assets.iter().find(|a| {
        a.name == sha_name || a.name.ends_with("checksums.txt") || a.name == "sha256.sum"
    });
    if let Some(sum_asset) = sidecar {
        let resp = client
            .get(&sum_asset.browser_download_url)
            .send()
            .await
            .map_err(|e| SkillError::NetworkOrGit(format!("Checksum download failed: {}", e)))?;
        if resp.status().is_success() {
            let text = resp.text().await.unwrap_or_default();
            if let Some(parsed) = parse_checksum_for_asset(&text, &asset.name) {
                return Ok(Some(parsed));
            }
        }
    }
    Ok(None)
}

async fn download_verified_asset(
    client: &reqwest::Client,
    release: &GitHubRelease,
    asset: &GitHubAsset,
) -> Result<Vec<u8>> {
    let expected_sha = resolve_asset_sha256(client, release, asset).await?;
    let resp = client
        .get(&asset.browser_download_url)
        .send()
        .await
        .map_err(|e| {
            SkillError::NetworkOrGit(format!("Download failed for {}: {}", asset.name, e))
        })?;
    if !resp.status().is_success() {
        return Err(SkillError::NetworkOrGit(format!(
            "Download HTTP {} for {}",
            resp.status(),
            asset.name
        )));
    }
    let bytes = resp
        .bytes()
        .await
        .map_err(|e| SkillError::NetworkOrGit(format!("Read error for {}: {}", asset.name, e)))?
        .to_vec();

    if let Some(hex) = expected_sha {
        verify_sha256_bytes(&asset.name, &bytes, &hex)?;
    }
    Ok(bytes)
}

fn validate_archive_rel_path(rel: &Path) -> Result<PathBuf> {
    let mut clean = PathBuf::new();
    for comp in rel.components() {
        match comp {
            Component::Normal(p) => clean.push(p),
            Component::CurDir => {}
            _ => {
                return Err(SkillError::ZipSecurity(format!(
                    "unsafe archive entry path: {}",
                    rel.display()
                )));
            }
        }
    }
    if clean.as_os_str().is_empty() {
        return Err(SkillError::ZipSecurity("empty archive path".into()));
    }
    Ok(clean)
}

fn extract_zip_bytes(bytes: &[u8], dest_dir: &Path) -> Result<()> {
    let reader = Cursor::new(bytes);
    let mut archive =
        ZipArchive::new(reader).map_err(|e| SkillError::ZipSecurity(e.to_string()))?;
    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| SkillError::ZipSecurity(e.to_string()))?;
        let Some(enclosed) = entry.enclosed_name() else {
            continue;
        };
        if entry.is_dir() {
            continue;
        }
        let clean_rel = validate_archive_rel_path(&enclosed)?;
        let out_path = dest_dir.join(clean_rel);
        if let Some(parent) = out_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut buf = Vec::new();
        entry.read_to_end(&mut buf)?;
        std::fs::write(&out_path, &buf)?;
    }
    Ok(())
}

fn extract_tar_gz_bytes(bytes: &[u8], dest_dir: &Path) -> Result<()> {
    let gz = GzDecoder::new(Cursor::new(bytes));
    let mut archive = Archive::new(gz);
    for entry_res in archive.entries()? {
        let mut entry = entry_res?;
        if !entry.header().entry_type().is_file() {
            continue;
        }
        let raw_path = entry.path()?.into_owned();
        let clean_rel = validate_archive_rel_path(&raw_path)?;
        let out_path = dest_dir.join(clean_rel);
        if let Some(parent) = out_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut buf = Vec::new();
        entry.read_to_end(&mut buf)?;
        std::fs::write(&out_path, &buf)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&out_path, std::fs::Permissions::from_mode(0o755));
        }
    }
    Ok(())
}

fn find_file_recursive(root: &Path, target_file: &str) -> Option<PathBuf> {
    let entries = std::fs::read_dir(root).ok()?;
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_file()
            && p.file_name()
                .is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(target_file))
        {
            return Some(p);
        }
        if p.is_dir()
            && let Some(found) = find_file_recursive(&p, target_file)
        {
            return Some(found);
        }
    }
    None
}

async fn install_or_update_uv(client: &reqwest::Client, layout: &VaultLayout) -> Result<String> {
    let rel = fetch_github_release(client, "astral-sh/uv").await?;
    let ver = normalize_version_str(&rel.tag_name);
    let asset = select_uv_asset(&rel.assets)?;
    let bytes = download_verified_asset(client, &rel, asset).await?;

    let tools_uv = layout.tools_dir().join("uv");
    std::fs::create_dir_all(&tools_uv)?;
    let stage = layout.tools_dir().join(".tmp-uv");
    if stage.exists() {
        std::fs::remove_dir_all(&stage)?;
    }
    std::fs::create_dir_all(&stage)?;

    if asset.name.ends_with(".zip") {
        extract_zip_bytes(&bytes, &stage)?;
    } else {
        extract_tar_gz_bytes(&bytes, &stage)?;
    }

    let exe_name = if cfg!(windows) { "uv.exe" } else { "uv" };
    let found_uv = find_file_recursive(&stage, exe_name)
        .ok_or_else(|| SkillError::NotFound("Extracted uv binary not found".into()))?;
    let dest = uv_binary_path(layout);
    std::fs::copy(&found_uv, &dest)?;
    let _ = std::fs::remove_dir_all(&stage);

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&dest, std::fs::Permissions::from_mode(0o755));
    }
    Ok(ver)
}

async fn install_or_update_trivy(client: &reqwest::Client, layout: &VaultLayout) -> Result<String> {
    let rel = fetch_github_release(client, "aquasecurity/trivy").await?;
    let ver = normalize_version_str(&rel.tag_name);
    let asset = select_trivy_asset(&rel.assets, &ver)?;
    let bytes = download_verified_asset(client, &rel, asset).await?;

    let tools_trivy = layout.tools_dir().join("trivy");
    std::fs::create_dir_all(&tools_trivy)?;
    let stage = layout.tools_dir().join(".tmp-trivy");
    if stage.exists() {
        std::fs::remove_dir_all(&stage)?;
    }
    std::fs::create_dir_all(&stage)?;

    if asset.name.ends_with(".zip") {
        extract_zip_bytes(&bytes, &stage)?;
    } else {
        extract_tar_gz_bytes(&bytes, &stage)?;
    }

    let exe_name = if cfg!(windows) { "trivy.exe" } else { "trivy" };
    let found = find_file_recursive(&stage, exe_name)
        .ok_or_else(|| SkillError::NotFound("Extracted trivy binary not found".into()))?;
    let dest = trivy_binary_path(layout);
    std::fs::copy(&found, &dest)?;
    let _ = std::fs::remove_dir_all(&stage);
    Ok(ver)
}

async fn install_or_update_opengrep(
    client: &reqwest::Client,
    layout: &VaultLayout,
) -> Result<String> {
    let rel = fetch_github_release(client, "opengrep/opengrep").await?;
    let ver = normalize_version_str(&rel.tag_name);
    let asset = select_opengrep_asset(&rel.assets)?;
    let bytes = download_verified_asset(client, &rel, asset).await?;

    let og_dir = opengrep_dir(layout);
    std::fs::create_dir_all(&og_dir)?;

    if asset.name.ends_with(".zip") {
        extract_zip_bytes(&bytes, &og_dir)?;
    } else if asset.name.ends_with(".tar.gz") {
        extract_tar_gz_bytes(&bytes, &og_dir)?;
    } else {
        let dest = opengrep_binary_path(layout);
        std::fs::write(&dest, &bytes)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&dest, std::fs::Permissions::from_mode(0o755));
        }
    }

    // Ensure opengrep binary sits directly at opengrep_binary_path even if archive extracted nested folder
    let expected_og = opengrep_binary_path(layout);
    if !expected_og.is_file() {
        let exe_name = if cfg!(windows) {
            "opengrep.exe"
        } else {
            "opengrep"
        };
        if let Some(found) = find_file_recursive(&og_dir, exe_name) {
            if let Some(parent) = found.parent()
                && parent != og_dir
            {
                // Promote sibling DLLs/files from nested directory so Windows DLL loading succeeds
                if let Ok(entries) = std::fs::read_dir(parent) {
                    for e in entries.flatten() {
                        let p = e.path();
                        if p.is_file()
                            && let Some(fname) = p.file_name()
                        {
                            let _ = std::fs::copy(&p, og_dir.join(fname));
                        }
                    }
                }
            } else {
                let _ = std::fs::copy(&found, &expected_og);
            }
        }
    }

    // Materialize embedded custom hook rules YAML
    std::fs::write(opengrep_hooks_rules_path(layout), HOOKS_RULES_YAML)?;

    // Clone or fast-forward AikidoSec/opengrep-rules
    let rules_dir = opengrep_rules_dir(layout);
    if rules_dir.join(".git").is_dir() {
        let _ = Command::new("git")
            .arg("-C")
            .arg(&rules_dir)
            .args(["pull", "--ff-only"])
            .output();
    } else {
        if rules_dir.exists() {
            let _ = std::fs::remove_dir_all(&rules_dir);
        }
        let clone_out = Command::new("git")
            .args([
                "clone",
                "--depth",
                "1",
                "https://github.com/AikidoSec/opengrep-rules.git",
            ])
            .arg(&rules_dir)
            .output()
            .map_err(|e| {
                SkillError::NetworkOrGit(format!("git clone opengrep-rules failed: {}", e))
            })?;
        if !clone_out.status.success() {
            return Err(SkillError::NetworkOrGit(format!(
                "Failed to clone AikidoSec/opengrep-rules: {}",
                String::from_utf8_lossy(&clone_out.stderr)
            )));
        }
    }

    Ok(ver)
}

async fn install_or_update_skillspector(
    client: &reqwest::Client,
    layout: &VaultLayout,
) -> Result<String> {
    let uv = uv_binary_path(layout);
    if !uv.is_file() {
        install_or_update_uv(client, layout).await?;
    }

    let venv = skillspector_venv_dir(layout);
    if let Some(parent) = venv.parent() {
        std::fs::create_dir_all(parent)?;
    }

    if !venv.is_dir() {
        let venv_out = Command::new(&uv)
            .arg("venv")
            .arg(&venv)
            .args(["--python", "3.13"])
            .output()
            .map_err(|e| SkillError::NetworkOrGit(format!("uv venv failed: {}", e)))?;
        if !venv_out.status.success() {
            return Err(SkillError::NetworkOrGit(format!(
                "uv venv --python 3.13 failed: {}",
                String::from_utf8_lossy(&venv_out.stderr)
            )));
        }
    }

    let py_bin = if cfg!(windows) {
        venv.join("Scripts").join("python.exe")
    } else {
        venv.join("bin").join("python")
    };

    // Try PyPI `skillspector` first; fall back to NVIDIA/SkillSpector Git repository.
    let pip_pypi = Command::new(&uv)
        .args(["pip", "install", "--python"])
        .arg(&py_bin)
        .args(["--upgrade", "skillspector"])
        .output()
        .map_err(|e| SkillError::NetworkOrGit(format!("uv pip install failed: {}", e)))?;

    if !pip_pypi.status.success() {
        let pip_git = Command::new(&uv)
            .args(["pip", "install", "--python"])
            .arg(&py_bin)
            .args([
                "--upgrade",
                "git+https://github.com/NVIDIA/SkillSpector.git",
            ])
            .output()
            .map_err(|e| SkillError::NetworkOrGit(format!("uv pip install git failed: {}", e)))?;
        if !pip_git.status.success() {
            return Err(SkillError::NetworkOrGit(format!(
                "SkillSpector install failed: {}",
                String::from_utf8_lossy(&pip_git.stderr)
            )));
        }
    }

    let sp_bin = skillspector_binary_path(layout);
    let (ver_opt, policy_note) = probe_binary_version(&sp_bin, &["--version"]);
    if let Some(note) = policy_note {
        if note.contains("Windows App Control") {
            return Err(SkillError::BlockedByPolicy(note));
        }
    }
    Ok(ver_opt.unwrap_or_else(|| "installed".into()))
}

/// Installs or updates one tool (`"uv" | "skillspector" | "trivy" | "opengrep"`) or `"all"`.
pub async fn update_tools(
    db_arc: &Arc<Mutex<VaultDb>>,
    layout: &VaultLayout,
    target_tool: &str,
) -> Result<ToolsOverview> {
    std::fs::create_dir_all(layout.tools_dir())?;
    let client = http_client()?;
    let ids: Vec<&str> = match target_tool.trim().to_ascii_lowercase().as_str() {
        "all" | "" => vec!["uv", "skillspector", "trivy", "opengrep"],
        "uv" => vec!["uv"],
        "skillspector" => vec!["skillspector"],
        "trivy" => vec!["trivy"],
        "opengrep" => vec!["opengrep"],
        other => {
            return Err(SkillError::InvalidArgs(format!(
                "unknown tool '{}'; expected all, uv, skillspector, trivy, or opengrep",
                other
            )));
        }
    };

    for id in ids {
        let res = match id {
            "uv" => install_or_update_uv(&client, layout).await,
            "trivy" => install_or_update_trivy(&client, layout).await,
            "opengrep" => install_or_update_opengrep(&client, layout).await,
            "skillspector" => install_or_update_skillspector(&client, layout).await,
            _ => unreachable!(),
        };

        let (mut rec, policy_note) = default_tool_record(id, layout);
        rec.last_checked_at = Some(now_rfc3339());
        match res {
            Ok(ver) => {
                rec.installed_version = rec.installed_version.or(Some(ver.clone()));
                rec.latest_version = Some(ver);
                rec.status = if policy_note
                    .as_deref()
                    .is_some_and(|n| n.contains("Windows App Control"))
                {
                    "blocked_policy".into()
                } else {
                    "up_to_date".into()
                };
            }
            Err(SkillError::BlockedByPolicy(msg)) => {
                rec.status = "blocked_policy".into();
                let db = db_arc.lock().expect("db mutex poisoned");
                db.upsert_tool_version(&rec)?;
                return Err(SkillError::BlockedByPolicy(msg));
            }
            Err(e) => {
                return Err(e);
            }
        }
        let db = db_arc.lock().expect("db mutex poisoned");
        db.upsert_tool_version(&rec)?;
    }

    let db = db_arc.lock().expect("db mutex poisoned");
    build_tools_overview(&db, layout)
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::Duration as TimeDuration;

    #[test]
    fn sha256_verification_accepts_match_and_rejects_tampering() {
        let payload = b"skilldeck-verified-binary";
        let valid_hex = compute_sha256_hex(payload);
        verify_sha256_bytes("test.zip", payload, &valid_hex).unwrap();
        verify_sha256_bytes("test.zip", payload, &format!("sha256:{}", valid_hex)).unwrap();

        let err = verify_sha256_bytes("test.zip", b"tampered-binary", &valid_hex).unwrap_err();
        assert!(matches!(err, SkillError::ZipSecurity(_)));
    }

    #[test]
    fn checksum_parser_handles_bare_and_trivy_manifest_formats() {
        let dummy_hex = "a".repeat(64);
        assert_eq!(
            parse_checksum_for_asset(&dummy_hex, "uv.zip"),
            Some(dummy_hex.clone())
        );

        let trivy_manifest = format!(
            "{}  trivy_0.60.0_Linux-64bit.tar.gz\n{}  trivy_0.60.0_windows-64bit.zip\n",
            "b".repeat(64),
            "c".repeat(64)
        );
        assert_eq!(
            parse_checksum_for_asset(&trivy_manifest, "trivy_0.60.0_windows-64bit.zip"),
            Some("c".repeat(64))
        );
    }

    #[test]
    fn seven_day_cadence_and_wdac_detection_behave_accurately() {
        let now = OffsetDateTime::now_utc();
        assert!(is_check_timestamp_stale(None, now));
        let fresh = (now - TimeDuration::days(2)).format(&Rfc3339).unwrap();
        assert!(!is_check_timestamp_stale(Some(&fresh), now));
        let stale = (now - TimeDuration::days(8)).format(&Rfc3339).unwrap();
        assert!(is_check_timestamp_stale(Some(&stale), now));

        assert!(is_wdac_policy_block("OS failure", Some(4551)));
        assert!(is_wdac_policy_block(
            "An Application Control policy has blocked this file",
            None
        ));
        assert!(!is_wdac_policy_block("No such file or directory", Some(2)));
    }
}
