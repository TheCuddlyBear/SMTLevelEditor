use anyhow::{Context as _, Result, bail};
use flate2::read::GzDecoder;
use gpui::Context;
use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tar::Archive;
use ureq::tls::{TlsConfig, TlsProvider};
use zip::ZipArchive;

pub const GITHUB_OWNER: &str = "TheCuddlyBear";
pub const GITHUB_REPO: &str = "SMTLevelEditor";
pub const GITHUB_REPO_URL: &str = "https://github.com/TheCuddlyBear/SMTLevelEditor";
pub const GITHUB_RELEASES_URL: &str = "https://github.com/TheCuddlyBear/SMTLevelEditor/releases";

pub fn app_version() -> &'static str {
    env!("APP_VERSION")
}

pub fn app_git_sha() -> &'static str {
    env!("APP_GIT_SHA")
}

pub fn app_target() -> &'static str {
    env!("APP_TARGET")
}

pub fn version_summary() -> String {
    format!(
        "SMT Level Editor v{}\nCommit: {}\nTarget: {}\nRepository: {}",
        app_version(),
        app_git_sha(),
        app_target(),
        GITHUB_REPO_URL
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlatformAssetSpec {
    pub platform: &'static str,
    pub archive_ext: &'static str,
    pub binary_name: &'static str,
}

pub fn platform_asset_spec_for(os: &str, arch: &str) -> Option<PlatformAssetSpec> {
    match (os, arch) {
        ("windows", "x86_64") => Some(PlatformAssetSpec {
            platform: "windows-x86_64",
            archive_ext: ".zip",
            binary_name: "smt-level-editor.exe",
        }),
        ("windows", "aarch64") => Some(PlatformAssetSpec {
            platform: "windows-arm64",
            archive_ext: ".zip",
            binary_name: "smt-level-editor.exe",
        }),
        ("linux", "x86_64") => Some(PlatformAssetSpec {
            platform: "linux-x86_64",
            archive_ext: ".tar.gz",
            binary_name: "smt-level-editor",
        }),
        ("linux", "aarch64") => Some(PlatformAssetSpec {
            platform: "linux-arm64",
            archive_ext: ".tar.gz",
            binary_name: "smt-level-editor",
        }),
        ("macos", "x86_64") => Some(PlatformAssetSpec {
            platform: "macos-x86_64",
            archive_ext: ".tar.gz",
            binary_name: "smt-level-editor",
        }),
        ("macos", "aarch64") => Some(PlatformAssetSpec {
            platform: "macos-arm64",
            archive_ext: ".tar.gz",
            binary_name: "smt-level-editor",
        }),
        _ => None,
    }
}

pub fn current_platform_asset_spec() -> Option<PlatformAssetSpec> {
    platform_asset_spec_for(std::env::consts::OS, std::env::consts::ARCH)
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct ReleaseAsset {
    pub name: String,
    pub browser_download_url: String,
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseInfo {
    pub tag_name: String,
    pub name: String,
    pub body: String,
    pub html_url: String,
    pub published_at: String,
    pub prerelease: bool,
    pub asset: Option<ReleaseAsset>,
    pub checksums_url: Option<String>,
}

#[derive(Debug, Deserialize)]
struct GitHubRelease {
    tag_name: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    body: Option<String>,
    html_url: String,
    #[serde(default)]
    published_at: Option<String>,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    assets: Vec<ReleaseAsset>,
}

impl GitHubRelease {
    fn into_release_info(self, spec: Option<PlatformAssetSpec>) -> ReleaseInfo {
        let asset = spec.and_then(|s| select_platform_asset(&self.assets, s).cloned());
        let checksums_url = self
            .assets
            .iter()
            .find(|a| a.name.eq_ignore_ascii_case("SHA256SUMS.txt"))
            .map(|a| a.browser_download_url.clone());
        let display_name = self
            .name
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| self.tag_name.clone());
        ReleaseInfo {
            tag_name: self.tag_name,
            name: display_name,
            body: self.body.unwrap_or_default(),
            html_url: self.html_url,
            published_at: self.published_at.unwrap_or_default(),
            prerelease: self.prerelease,
            asset,
            checksums_url,
        }
    }
}

pub struct DownloadProgress {
    pub downloaded_bytes: AtomicU64,
    pub total_bytes: AtomicU64,
    pub stage: Mutex<String>,
}

impl DownloadProgress {
    pub fn new(total_bytes: u64, stage: impl Into<String>) -> Self {
        Self {
            downloaded_bytes: AtomicU64::new(0),
            total_bytes: AtomicU64::new(total_bytes),
            stage: Mutex::new(stage.into()),
        }
    }

    pub fn set_stage(&self, stage: impl Into<String>) {
        if let Ok(mut guard) = self.stage.lock() {
            *guard = stage.into();
        }
    }

    pub fn stage_text(&self) -> String {
        self.stage
            .lock()
            .map(|g| g.clone())
            .unwrap_or_else(|_| "Updating...".to_string())
    }
}

#[derive(Clone)]
pub enum UpdateState {
    Idle,
    Checking,
    UpToDate,
    Available(ReleaseInfo),
    Downloading {
        release: ReleaseInfo,
        progress: Arc<DownloadProgress>,
    },
    Installed {
        version: String,
        exe_path: PathBuf,
    },
    Error(String),
}

pub fn parse_semver(raw: &str) -> Option<Version> {
    let trimmed = raw.trim();
    let stripped = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed);
    Version::parse(stripped).ok()
}

pub fn is_newer_version(current: &str, latest_tag: &str) -> bool {
    let Some(latest) = parse_semver(latest_tag) else {
        return false;
    };
    let current_ver =
        parse_semver(current).or_else(|| parse_semver(env!("CARGO_PKG_VERSION")));
    match current_ver {
        Some(cur) => latest > cur,
        None => false,
    }
}

pub fn select_platform_asset(
    assets: &[ReleaseAsset],
    spec: PlatformAssetSpec,
) -> Option<&ReleaseAsset> {
    let suffix = format!("-{}{}", spec.platform, spec.archive_ext);
    assets
        .iter()
        .find(|a| a.name.starts_with("smt-level-editor-") && a.name.ends_with(&suffix))
}

pub fn parse_sha256sums(contents: &str, filename: &str) -> Option<String> {
    for line in contents.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut parts = trimmed.splitn(2, char::is_whitespace);
        let hash = parts.next()?.trim();
        let rest = parts.next()?.trim();
        let name = rest.strip_prefix('*').unwrap_or(rest).trim();
        let base_name = name.rsplit(['/', '\\']).next().unwrap_or(name);
        if (name == filename || base_name == filename)
            && hash.len() == 64
            && hash.chars().all(|c| c.is_ascii_hexdigit())
        {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

fn hex_encode_lower(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

pub fn extract_binary_from_zip(
    archive_path: &Path,
    binary_name: &str,
    dest_path: &Path,
) -> Result<()> {
    let file = File::open(archive_path)
        .with_context(|| format!("Failed to open zip archive '{}'", archive_path.display()))?;
    let mut archive = ZipArchive::new(file)
        .with_context(|| format!("Failed to read zip archive '{}'", archive_path.display()))?;

    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        if entry.is_dir() {
            continue;
        }
        let Some(safe_path) = entry.enclosed_name() else {
            continue;
        };
        if safe_path.file_name().and_then(|n| n.to_str()) == Some(binary_name) {
            if let Some(parent) = dest_path.parent() {
                fs::create_dir_all(parent)?;
            }
            let mut out = File::create(dest_path).with_context(|| {
                format!("Failed to create extracted binary '{}'", dest_path.display())
            })?;
            std::io::copy(&mut entry, &mut out)?;
            out.flush()?;
            return Ok(());
        }
    }

    bail!("Could not find '{binary_name}' inside zip archive")
}

pub fn extract_binary_from_tar_gz(
    archive_path: &Path,
    binary_name: &str,
    dest_path: &Path,
) -> Result<()> {
    let file = File::open(archive_path)
        .with_context(|| format!("Failed to open tar.gz archive '{}'", archive_path.display()))?;
    let decoder = GzDecoder::new(file);
    let mut archive = Archive::new(decoder);

    for entry in archive.entries()? {
        let mut entry = entry?;
        if !entry.header().entry_type().is_file() {
            continue;
        }
        let path = entry.path()?;
        if path.components().any(|c| matches!(c, std::path::Component::ParentDir)) {
            continue;
        }
        if path.file_name().and_then(|n| n.to_str()) == Some(binary_name) {
            if let Some(parent) = dest_path.parent() {
                fs::create_dir_all(parent)?;
            }
            let mut out = File::create(dest_path).with_context(|| {
                format!("Failed to create extracted binary '{}'", dest_path.display())
            })?;
            std::io::copy(&mut entry, &mut out)?;
            out.flush()?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = fs::set_permissions(dest_path, fs::Permissions::from_mode(0o755));
            }
            return Ok(());
        }
    }

    bail!("Could not find '{binary_name}' inside tar.gz archive")
}

pub fn open_url(url: &str) {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return;
    }
    #[cfg(target_os = "windows")]
    {
        let _ = Command::new("explorer.exe").arg(url).spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = Command::new("open").arg(url).spawn();
    }
    #[cfg(target_os = "linux")]
    {
        let _ = Command::new("xdg-open").arg(url).spawn();
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    {
        let _ = url;
    }
}

fn build_agent(timeout: Duration) -> ureq::Agent {
    let tls_config = TlsConfig::builder()
        .provider(TlsProvider::NativeTls)
        .build();
    let config = ureq::Agent::config_builder()
        .tls_config(tls_config)
        .timeout_global(Some(timeout))
        .user_agent(format!("smt-level-editor/{}", app_version()))
        .build();
    config.into()
}

pub fn fetch_latest_release(include_prereleases: bool) -> Result<ReleaseInfo> {
    let agent = build_agent(Duration::from_secs(15));
    let spec = current_platform_asset_spec();

    if include_prereleases {
        let url = format!(
            "https://api.github.com/repos/{GITHUB_OWNER}/{GITHUB_REPO}/releases?per_page=10"
        );
        let mut resp = agent
            .get(&url)
            .header("Accept", "application/vnd.github+json")
            .call()
            .context("Failed to contact GitHub Releases API")?;
        let releases: Vec<GitHubRelease> = resp
            .body_mut()
            .read_json()
            .context("Failed to parse GitHub releases JSON")?;
        let best = releases
            .into_iter()
            .filter(|r| !r.draft)
            .max_by(|a, b| match (parse_semver(&a.tag_name), parse_semver(&b.tag_name)) {
                (Some(va), Some(vb)) => va.cmp(&vb),
                (Some(_), None) => std::cmp::Ordering::Greater,
                (None, Some(_)) => std::cmp::Ordering::Less,
                (None, None) => std::cmp::Ordering::Equal,
            })
            .context("No published releases found on GitHub")?;
        Ok(best.into_release_info(spec))
    } else {
        let url = format!(
            "https://api.github.com/repos/{GITHUB_OWNER}/{GITHUB_REPO}/releases/latest"
        );
        let mut resp = agent
            .get(&url)
            .header("Accept", "application/vnd.github+json")
            .call()
            .context("Failed to contact GitHub Releases API")?;
        let release: GitHubRelease = resp
            .body_mut()
            .read_json()
            .context("Failed to parse GitHub latest release JSON")?;
        Ok(release.into_release_info(spec))
    }
}

pub fn download_verify_and_replace(
    release: &ReleaseInfo,
    progress: Arc<DownloadProgress>,
) -> Result<PathBuf> {
    let spec = current_platform_asset_spec()
        .context("Automatic updates are not available for this platform/architecture")?;
    let asset = release
        .asset
        .as_ref()
        .context("This release does not contain a matching binary archive for your platform")?;

    // Capture current_exe BEFORE self_replace because on Linux /proc/self/exe
    // gets suffixed with " (deleted)" after unlinking the running binary.
    let current_exe =
        std::env::current_exe().context("Could not determine current executable path")?;

    let temp_dir = std::env::temp_dir().join(format!(
        "smt-level-editor-update-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0)
    ));
    fs::create_dir_all(&temp_dir)
        .with_context(|| format!("Failed to create temp directory '{}'", temp_dir.display()))?;

    let result = (|| -> Result<PathBuf> {
        let archive_path = temp_dir.join(&asset.name);
        let extracted_path = temp_dir.join(spec.binary_name);

        progress.total_bytes.store(asset.size, Ordering::Relaxed);
        progress.downloaded_bytes.store(0, Ordering::Relaxed);
        progress.set_stage(format!("Downloading {}...", asset.name));

        let agent = build_agent(Duration::from_secs(180));
        let mut resp = agent
            .get(&asset.browser_download_url)
            .header("Accept", "application/octet-stream")
            .call()
            .with_context(|| format!("Failed to download '{}'", asset.name))?;

        if let Some(len) = resp
            .headers()
            .get("content-length")
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.parse::<u64>().ok())
            && len > 0
        {
            progress.total_bytes.store(len, Ordering::Relaxed);
        }

        let mut reader = resp.body_mut().as_reader();
        let mut out_file = File::create(&archive_path)
            .with_context(|| format!("Failed to create '{}'", archive_path.display()))?;
        let mut hasher = Sha256::new();
        let mut buf = [0u8; 32 * 1024];
        let mut total_read = 0u64;

        loop {
            let n = reader.read(&mut buf)?;
            if n == 0 {
                break;
            }
            out_file.write_all(&buf[..n])?;
            hasher.update(&buf[..n]);
            total_read += n as u64;
            progress.downloaded_bytes.store(total_read, Ordering::Relaxed);
        }
        out_file.flush()?;
        drop(out_file);

        let actual_sha = hex_encode_lower(&hasher.finalize());

        if let Some(checksums_url) = &release.checksums_url {
            progress.set_stage("Verifying SHA-256 checksum...");
            let mut sums_resp = agent
                .get(checksums_url)
                .call()
                .context("Failed to download SHA256SUMS.txt")?;
            let sums_text = sums_resp
                .body_mut()
                .read_to_string()
                .context("Failed to read SHA256SUMS.txt")?;
            let expected_sha = parse_sha256sums(&sums_text, &asset.name).with_context(|| {
                format!("No SHA-256 checksum entry found for '{}'", asset.name)
            })?;
            if actual_sha != expected_sha {
                bail!(
                    "SHA-256 checksum mismatch for '{}' (expected {expected_sha}, got {actual_sha})",
                    asset.name
                );
            }
        }

        progress.set_stage("Extracting update...");
        if spec.archive_ext == ".zip" {
            extract_binary_from_zip(&archive_path, spec.binary_name, &extracted_path)?;
        } else {
            extract_binary_from_tar_gz(&archive_path, spec.binary_name, &extracted_path)?;
        }

        progress.set_stage("Replacing executable...");
        if let Err(err) = self_replace::self_replace(&extracted_path) {
            let is_perm = matches!(
                err.kind(),
                std::io::ErrorKind::PermissionDenied
            );
            if is_perm {
                bail!(
                    "Permission denied while replacing '{}'. Try moving the editor to a user-writable folder or updating manually from GitHub Releases. ({err})",
                    current_exe.display()
                );
            }
            return Err(err).with_context(|| {
                format!(
                    "Failed to replace executable '{}'",
                    current_exe.display()
                )
            });
        }

        Ok(current_exe)
    })();

    let _ = fs::remove_dir_all(&temp_dir);
    result
}

pub struct UpdateStore {
    pub state: UpdateState,
}

impl UpdateStore {
    pub fn new() -> Self {
        Self {
            state: UpdateState::Idle,
        }
    }

    pub fn is_busy(&self) -> bool {
        matches!(
            self.state,
            UpdateState::Checking | UpdateState::Downloading { .. }
        )
    }

    pub fn check_for_updates(
        &mut self,
        include_prereleases: bool,
        silent_errors: bool,
        cx: &mut Context<Self>,
    ) {
        if self.is_busy() || matches!(self.state, UpdateState::Installed { .. }) {
            return;
        }
        self.state = UpdateState::Checking;
        cx.notify();

        let task = cx
            .background_executor()
            .spawn(async move { fetch_latest_release(include_prereleases) });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |store, cx| {
                match res {
                    Ok(release) => {
                        if is_newer_version(app_version(), &release.tag_name) {
                            store.state = UpdateState::Available(release);
                        } else {
                            store.state = UpdateState::UpToDate;
                        }
                    }
                    Err(err) => {
                        if silent_errors {
                            store.state = UpdateState::Idle;
                        } else {
                            store.state = UpdateState::Error(format!("{err:#}"));
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn install_available(&mut self, cx: &mut Context<Self>) {
        let release = match &self.state {
            UpdateState::Available(rel) => rel.clone(),
            _ => return,
        };
        let total = release.asset.as_ref().map(|a| a.size).unwrap_or(0);
        let progress = Arc::new(DownloadProgress::new(total, "Preparing download..."));
        self.state = UpdateState::Downloading {
            release: release.clone(),
            progress: Arc::clone(&progress),
        };
        cx.notify();

        let bg_release = release.clone();
        let bg_progress = Arc::clone(&progress);
        let task = cx
            .background_executor()
            .spawn(async move { download_verify_and_replace(&bg_release, bg_progress) });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |store, cx| {
                match res {
                    Ok(exe_path) => {
                        store.state = UpdateState::Installed {
                            version: release.tag_name,
                            exe_path,
                        };
                    }
                    Err(err) => {
                        store.state = UpdateState::Error(format!("Update failed: {err:#}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn restart_app(&self) -> Result<()> {
        let UpdateState::Installed { exe_path, .. } = &self.state else {
            bail!("No installed update pending restart");
        };
        Command::new(exe_path)
            .spawn()
            .with_context(|| format!("Failed to launch '{}'", exe_path.display()))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::Compression;
    use flate2::write::GzEncoder;
    use zip::write::SimpleFileOptions;

    #[test]
    fn semver_comparison_cases() {
        assert!(is_newer_version("1.2.0", "v1.2.1"));
        assert!(is_newer_version("v1.2.0", "1.3.0"));
        assert!(!is_newer_version("1.2.0", "v1.2.0"));
        assert!(!is_newer_version("1.3.0", "v1.2.9"));
        assert!(is_newer_version("1.2.0-beta.1", "v1.2.0"));
        assert!(!is_newer_version("1.2.0", "v1.2.0-beta.1"));
        assert!(!is_newer_version("1.2.0", "not-a-version"));

        // Non-semver dev build falls back to CARGO_PKG_VERSION (1.2.0).
        assert!(is_newer_version("dev-abcdef1", "v99.0.0"));
        assert!(!is_newer_version("dev-abcdef1", "v0.0.1"));
    }

    #[test]
    fn platform_asset_selection() {
        let assets = vec![
            ReleaseAsset {
                name: "smt-level-editor-v1.3.0-windows-x86_64.zip".to_string(),
                browser_download_url: "https://example.com/win-x64.zip".to_string(),
                size: 100,
            },
            ReleaseAsset {
                name: "smt-level-editor-v1.3.0-linux-x86_64.tar.gz".to_string(),
                browser_download_url: "https://example.com/linux-x64.tar.gz".to_string(),
                size: 200,
            },
            ReleaseAsset {
                name: "smt-level-editor-v1.3.0-macos-arm64.tar.gz".to_string(),
                browser_download_url: "https://example.com/mac-arm64.tar.gz".to_string(),
                size: 300,
            },
            ReleaseAsset {
                name: "SHA256SUMS.txt".to_string(),
                browser_download_url: "https://example.com/SHA256SUMS.txt".to_string(),
                size: 50,
            },
        ];

        let win = platform_asset_spec_for("windows", "x86_64").unwrap();
        assert_eq!(
            select_platform_asset(&assets, win).unwrap().name,
            "smt-level-editor-v1.3.0-windows-x86_64.zip"
        );

        let linux = platform_asset_spec_for("linux", "x86_64").unwrap();
        assert_eq!(
            select_platform_asset(&assets, linux).unwrap().name,
            "smt-level-editor-v1.3.0-linux-x86_64.tar.gz"
        );

        let mac_arm = platform_asset_spec_for("macos", "aarch64").unwrap();
        assert_eq!(
            select_platform_asset(&assets, mac_arm).unwrap().name,
            "smt-level-editor-v1.3.0-macos-arm64.tar.gz"
        );

        let win_arm = platform_asset_spec_for("windows", "aarch64").unwrap();
        assert!(select_platform_asset(&assets, win_arm).is_none());
    }

    #[test]
    fn sha256sums_parsing() {
        let hash_a = "a".repeat(64);
        let hash_b = "B".repeat(64);
        let hash_c = "c".repeat(64);
        let text = format!(
            "# comment\n{hash_a}  smt-level-editor-v1.3.0-windows-x86_64.zip\n{hash_b} *smt-level-editor-v1.3.0-linux-x86_64.tar.gz\n{hash_c} ./smt-level-editor-v1.3.0-macos-arm64.tar.gz\n"
        );

        assert_eq!(
            parse_sha256sums(&text, "smt-level-editor-v1.3.0-windows-x86_64.zip"),
            Some(hash_a)
        );
        assert_eq!(
            parse_sha256sums(&text, "smt-level-editor-v1.3.0-linux-x86_64.tar.gz"),
            Some("b".repeat(64))
        );
        assert_eq!(
            parse_sha256sums(&text, "smt-level-editor-v1.3.0-macos-arm64.tar.gz"),
            Some(hash_c)
        );
        assert_eq!(parse_sha256sums(&text, "missing.zip"), None);
    }

    #[test]
    fn extract_zip_binary_roundtrip() {
        let dir = std::env::temp_dir().join("smt_updater_zip_test");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let zip_path = dir.join("release.zip");
        let dest_path = dir.join("smt-level-editor.exe");
        let payload = b"fake-windows-binary-bytes";

        {
            let file = File::create(&zip_path).unwrap();
            let mut writer = zip::ZipWriter::new(file);
            writer
                .start_file(
                    "smt-level-editor-v1.3.0-windows-x86_64/smt-level-editor.exe",
                    SimpleFileOptions::default(),
                )
                .unwrap();
            writer.write_all(payload).unwrap();
            writer.finish().unwrap();
        }

        extract_binary_from_zip(&zip_path, "smt-level-editor.exe", &dest_path).unwrap();
        assert_eq!(fs::read(&dest_path).unwrap(), payload);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn extract_tar_gz_binary_roundtrip() {
        let dir = std::env::temp_dir().join("smt_updater_targz_test");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let tar_gz_path = dir.join("release.tar.gz");
        let dest_path = dir.join("smt-level-editor");
        let payload = b"fake-unix-binary-bytes";

        {
            let file = File::create(&tar_gz_path).unwrap();
            let encoder = GzEncoder::new(file, Compression::default());
            let mut builder = tar::Builder::new(encoder);
            let mut header = tar::Header::new_gnu();
            header.set_size(payload.len() as u64);
            header.set_mode(0o755);
            header.set_cksum();
            builder
                .append_data(
                    &mut header,
                    "smt-level-editor-v1.3.0-linux-x86_64/smt-level-editor",
                    &payload[..],
                )
                .unwrap();
            builder.finish().unwrap();
        }

        extract_binary_from_tar_gz(&tar_gz_path, "smt-level-editor", &dest_path).unwrap();
        assert_eq!(fs::read(&dest_path).unwrap(), payload);

        let _ = fs::remove_dir_all(&dir);
    }
}
