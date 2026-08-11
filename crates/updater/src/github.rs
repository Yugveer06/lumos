use crate::error::UpdaterError;
use semver::Version;
use serde::{Deserialize, Serialize};

/// GitHub release asset descriptor.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GitHubAsset {
    pub name: String,
    pub browser_download_url: String,
}

/// GitHub release payload descriptor.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GitHubRelease {
    pub tag_name: String,
    pub prerelease: bool,
    pub assets: Vec<GitHubAsset>,
}

impl GitHubRelease {
    /// Parse semver version from release tag name.
    /// Handles prefixes such as `lumos-v1.0.0`, `v1.0.0`, `1.0.0`.
    pub fn parse_version(&self) -> Result<Version, UpdaterError> {
        let tag = self.tag_name.as_str();
        let cleaned = tag
            .strip_prefix("lumos-v")
            .or_else(|| tag.strip_prefix("lumos-"))
            .or_else(|| tag.strip_prefix('v'))
            .unwrap_or(tag);

        Version::parse(cleaned).map_err(|e| UpdaterError::Semver(self.tag_name.clone(), e))
    }
}

/// Fetch list of releases from GitHub repository REST API.
pub fn fetch_github_releases(repo: &str) -> Result<Vec<GitHubRelease>, UpdaterError> {
    let url = format!("https://api.github.com/repos/{repo}/releases?per_page=100");
    let bytes = crate::http::fetch_url(&url)?;
    let releases: Vec<GitHubRelease> = serde_json::from_slice(&bytes)?;
    Ok(releases)
}

/// Windows archive asset name published by the release workflow
/// (see `docs/auto-update-design.md` and `.github/workflows/release.yml`).
const WINDOWS_ARCHIVE: &str = "lumos-windows-x86_64.zip";

/// Find the Windows archive asset and its name-correlated `.sha256` sidecar.
///
/// The archive is matched by exact artifact name: a release may publish
/// several per-platform archives (e.g. arm64 alongside `x86_64`), and a
/// `contains("windows")` sweep would pick whichever the API lists first. The
/// checksum must be matched by exact file name (`<archive>.sha256`), never by
/// "first asset with a `.sha256` extension": unrelated sidecars may be added
/// to a release in any order.
pub(crate) fn find_windows_archive(
    assets: &[GitHubAsset],
) -> Option<(&GitHubAsset, Option<&GitHubAsset>)> {
    let archive = assets.iter().find(|a| a.name == WINDOWS_ARCHIVE)?;
    let checksum_name = format!("{}.sha256", archive.name);
    let checksum = assets.iter().find(|a| a.name == checksum_name);
    Some((archive, checksum))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_version() {
        let release = GitHubRelease {
            tag_name: "lumos-v0.6.1".to_string(),
            prerelease: false,
            assets: vec![],
        };
        let ver = release.parse_version().unwrap();
        assert_eq!(ver, Version::new(0, 6, 1));

        let prerelease = GitHubRelease {
            tag_name: "lumos-v0.6.1-pre.3".to_string(),
            prerelease: true,
            assets: vec![],
        };
        let ver_pre = prerelease.parse_version().unwrap();
        assert_eq!(ver_pre.to_string(), "0.6.1-pre.3");
    }

    #[test]
    fn test_deserialize_github_release() {
        let json = r#"[
            {
                "tag_name": "lumos-v0.1.0",
                "prerelease": false,
                "assets": [
                    {
                        "name": "lumos-windows-x86_64.zip",
                        "browser_download_url": "https://example.com/asset.zip"
                    }
                ]
            }
        ]"#;

        let releases: Vec<GitHubRelease> = serde_json::from_str(json).unwrap();
        assert_eq!(releases.len(), 1);
        assert_eq!(releases[0].tag_name, "lumos-v0.1.0");
        assert_eq!(releases[0].assets.len(), 1);
    }

    #[test]
    fn test_find_windows_archive_with_decoy_sidecar() {
        let assets = vec![
            GitHubAsset {
                name: "lumos.exe.sha256".to_string(),
                browser_download_url: "https://example.com/lumos.exe.sha256".to_string(),
            },
            GitHubAsset {
                name: "lumos-windows-x86_64.zip".to_string(),
                browser_download_url: "https://example.com/asset.zip".to_string(),
            },
            GitHubAsset {
                name: "lumos-windows-x86_64.zip.sha256".to_string(),
                browser_download_url: "https://example.com/asset.zip.sha256".to_string(),
            },
        ];

        let (archive, checksum) = find_windows_archive(&assets).unwrap();
        assert_eq!(archive.name, "lumos-windows-x86_64.zip");
        assert_eq!(checksum.unwrap().name, "lumos-windows-x86_64.zip.sha256");
    }

    #[test]
    fn test_find_windows_archive_missing_checksum() {
        let assets = vec![GitHubAsset {
            name: "lumos-windows-x86_64.zip".to_string(),
            browser_download_url: "https://example.com/asset.zip".to_string(),
        }];

        let (archive, checksum) = find_windows_archive(&assets).unwrap();
        assert_eq!(archive.name, "lumos-windows-x86_64.zip");
        assert!(checksum.is_none());
    }

    #[test]
    fn test_find_windows_archive_rejects_other_arches() {
        let assets = vec![GitHubAsset {
            name: "lumos-windows-arm64.zip".to_string(),
            browser_download_url: "https://example.com/arm.zip".to_string(),
        }];

        // Only the x86_64 artifact matches: a broad "windows" sweep would
        // stage an incompatible archive the day arm64 ships.
        assert!(find_windows_archive(&assets).is_none());
    }
}
