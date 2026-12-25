use crate::channel::Channel;
use crate::error::UpdaterError;
use crate::github::{fetch_github_releases, find_windows_archive};
use crate::http::{download_to_file, fetch_url};
use semver::Version;
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};
use zip::ZipArchive;

/// Metadata describing an available release update.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseInfo {
    pub tag_name: String,
    pub version: Version,
    pub archive_url: String,
    pub checksum_url: Option<String>,
}

/// Current state of the update checker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateState {
    Idle,
    UpdateAvailable(ReleaseInfo),
    Downloading,
    ReadyToInstall {
        staged_dir: PathBuf,
        new_version: String,
    },
    UpToDate,
    Error(String),
}

/// Auto-update client manager.
#[derive(Debug, Clone)]
pub struct UpdateChecker {
    channel: Channel,
    current_version: Version,
}

impl UpdateChecker {
    pub fn new(channel: Channel, current_version: &str) -> Result<Self, UpdaterError> {
        let current_version = Version::parse(current_version)
            .map_err(|e| UpdaterError::Semver(current_version.to_string(), e))?;
        Ok(Self {
            channel,
            current_version,
        })
    }

    /// Check GitHub Releases for updates newer than `current_version`.
    pub fn check_for_updates(&self) -> Result<Option<ReleaseInfo>, UpdaterError> {
        let releases = fetch_github_releases(crate::REPOSITORY)?;

        for release in releases {
            if !self.channel.is_release_allowed(release.prerelease) {
                continue;
            }

            let Ok(release_ver) = release.parse_version() else {
                continue;
            };

            if release_ver > self.current_version
                && let Some((archive_asset, checksum_asset)) = find_windows_archive(&release.assets)
            {
                return Ok(Some(ReleaseInfo {
                    tag_name: release.tag_name,
                    version: release_ver,
                    archive_url: archive_asset.browser_download_url.clone(),
                    checksum_url: checksum_asset.map(|a| a.browser_download_url.clone()),
                }));
            }
        }

        Ok(None)
    }

    /// Download update archive, verify SHA-256 checksum, and extract to target staged directory.
    ///
    /// The archive is streamed to disk (never fully buffered in RAM) and
    /// stream-extracted from that file. A previously downloaded archive is
    /// reused when it still matches the checksum. Extraction happens into
    /// `install.tmp` first and is only moved to `install/` once fully
    /// complete, so the install directory never holds a partial extraction
    /// (see the exit-time swap in `app`). If a complete staged update for
    /// `release.version` already exists, it is reused instead of
    /// re-downloading; a stage missing either swap binary is not reused.
    pub fn download_and_stage(
        &self,
        release: &ReleaseInfo,
        base_updates_dir: &Path,
    ) -> Result<PathBuf, UpdaterError> {
        let downloads_dir = base_updates_dir.join("downloads");
        let staged_install_dir = base_updates_dir.join("install");
        let staging_tmp_dir = base_updates_dir.join("install.tmp");

        if staged_ready(&staged_install_dir, &release.version, self.channel) {
            return Ok(staged_install_dir);
        }

        fs::create_dir_all(&downloads_dir)?;

        // The checksum sidecar is fetched (and parsed) before the archive is
        // downloaded. A missing or unparsable sidecar is a hard error:
        // staging an unverified archive is worse than skipping the update,
        // and the next poll will simply retry.
        let checksum_url = release
            .checksum_url
            .as_deref()
            .ok_or(UpdaterError::ChecksumMissing)?;
        let checksum_bytes = fetch_url(checksum_url)?;
        let checksum_str = String::from_utf8_lossy(&checksum_bytes);
        let expected_hash = parse_checksum(&checksum_str)?;

        // Reuse a previously downloaded archive when it still verifies;
        // otherwise stream the download to a `.part` file and only publish it
        // under the final name once the digest computed while writing matches.
        let archive_path = downloads_dir.join("update.zip");
        let archive_verified = if archive_path.exists() {
            let mut hasher = Sha256::new();
            std::io::copy(&mut fs::File::open(&archive_path)?, &mut hasher)?;
            format!("{:x}", hasher.finalize()) == expected_hash
        } else {
            false
        };

        if !archive_verified {
            let part_path = downloads_dir.join("update.zip.part");
            let digest = download_to_file(&release.archive_url, &part_path)?;
            let digest_hex = format!("{digest:x}");
            if digest_hex != expected_hash {
                return Err(UpdaterError::ChecksumMismatch {
                    expected: expected_hash,
                    calculated: digest_hex,
                });
            }
            fs::rename(&part_path, &archive_path)?;
        }

        // Stream-extract into the temporary directory first.
        if staging_tmp_dir.exists() {
            fs::remove_dir_all(&staging_tmp_dir)?;
        }

        let archive_file = fs::File::open(&archive_path)?;
        let mut zip =
            ZipArchive::new(archive_file).map_err(|e| UpdaterError::Zip(e.to_string()))?;

        zip.extract(&staging_tmp_dir)
            .map_err(|e| UpdaterError::Zip(e.to_string()))?;

        // Publish the complete extraction. The install dir is briefly absent
        // between remove and rename; on a crash the exit hook finds no
        // complete stage and no swap happens.
        if staged_install_dir.exists() {
            fs::remove_dir_all(&staged_install_dir)?;
        }
        fs::rename(&staging_tmp_dir, &staged_install_dir)?;
        fs::write(
            staged_install_dir.join("version.txt"),
            release.version.to_string(),
        )?;

        // Drop the downloaded archive now that the update is staged.
        let _ = fs::remove_dir_all(&downloads_dir);

        Ok(staged_install_dir)
    }
}

/// Parse a `sha256sum`-style sidecar into a lowercase 64-char hex digest.
fn parse_checksum(text: &str) -> Result<String, UpdaterError> {
    let digest = text
        .split_whitespace()
        .next()
        .ok_or(UpdaterError::ChecksumEmpty)?
        .to_lowercase();
    if digest.len() != 64 || !digest.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err(UpdaterError::ChecksumEmpty);
    }
    Ok(digest)
}

/// Read the version recorded in a completely staged update directory.
fn staged_version(staged_install_dir: &Path) -> Option<Version> {
    let contents = fs::read_to_string(staged_install_dir.join("version.txt")).ok()?;
    Version::parse(contents.trim()).ok()
}

/// Whether a staged update directory is complete enough to reuse: it must
/// record a version of this channel at or above `version` and contain the two binaries the
/// exit-time swap needs. A stage missing either binary (deleted by the user
/// or quarantined by antivirus) must not short-circuit a fresh download.
fn staged_ready(staged_install_dir: &Path, version: &Version, channel: Channel) -> bool {
    staged_version(staged_install_dir).is_some_and(|staged| {
        staged >= *version && channel.is_release_allowed(!staged.pre.is_empty())
    }) && staged_install_dir.join("lumos.exe").is_file()
        && staged_install_dir.join("auto-update-helper.exe").is_file()
}

/// Whether a complete update beyond the version `current` waits to be installed.
pub fn has_newer_stage(staged_install_dir: &Path, current: &str) -> bool {
    let channel = Channel::for_version(current);
    let (Some(staged), Ok(current)) = (staged_version(staged_install_dir), Version::parse(current))
    else {
        return false;
    };
    staged > current && staged_ready(staged_install_dir, &staged, channel)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_staged_version_roundtrip() {
        let dir = std::env::temp_dir().join("lumos-staged-version-test");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("version.txt"), "0.2.0-pre.1\n").unwrap();
        assert_eq!(
            staged_version(&dir),
            Some(Version::parse("0.2.0-pre.1").unwrap())
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_staged_version_missing() {
        let dir = std::env::temp_dir().join("lumos-staged-version-test-missing");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        assert_eq!(staged_version(&dir), None);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_staged_ready_requires_binaries() {
        let dir = std::env::temp_dir().join("lumos-staged-ready-test");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let version = Version::new(0, 2, 0);

        fs::write(dir.join("version.txt"), "0.2.0\n").unwrap();
        assert!(!staged_ready(&dir, &version, Channel::Stable));

        fs::write(dir.join("lumos.exe"), b"").unwrap();
        assert!(!staged_ready(&dir, &version, Channel::Stable));

        fs::write(dir.join("auto-update-helper.exe"), b"").unwrap();
        assert!(staged_ready(&dir, &version, Channel::Stable));
        assert!(has_newer_stage(&dir, "0.1.9"));
        assert!(!has_newer_stage(&dir, "0.2.0"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_stable_version_ignores_a_staged_preview() {
        let dir = std::env::temp_dir().join("lumos-staged-preview-test");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        for (file, content) in [
            ("version.txt", "2.0.0-pre.1"),
            ("lumos.exe", ""),
            ("auto-update-helper.exe", ""),
        ] {
            fs::write(dir.join(file), content).unwrap();
        }
        assert!(!has_newer_stage(&dir, "1.0.0"));
        assert!(has_newer_stage(&dir, "1.0.0-pre.1"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_parse_checksum_ok() {
        let sidecar =
            "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef  update.zip\n";
        assert_eq!(
            parse_checksum(sidecar).unwrap(),
            "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
        );
    }

    #[test]
    fn test_parse_checksum_rejects_malformed() {
        assert!(matches!(
            parse_checksum(""),
            Err(UpdaterError::ChecksumEmpty)
        ));
        assert!(matches!(
            parse_checksum("abc  update.zip"),
            Err(UpdaterError::ChecksumEmpty)
        ));
        assert!(matches!(
            parse_checksum(
                "zz23456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef update.zip"
            ),
            Err(UpdaterError::ChecksumEmpty)
        ));
    }
}
