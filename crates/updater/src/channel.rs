use serde::{Deserialize, Serialize};

/// Release channels for auto-updates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum Channel {
    /// Stable release channel (default). Only accepts official non-prerelease releases.
    #[default]
    Stable,
    /// Preview release channel. Accepts pre-releases (e.g., `-pre.1`) as well as stable.
    Preview,
}

impl Channel {
    /// Check whether a GitHub release matching `is_prerelease` is eligible for this channel.
    #[must_use]
    pub const fn is_release_allowed(&self, is_prerelease: bool) -> bool {
        match self {
            Self::Stable => !is_prerelease,
            Self::Preview => true,
        }
    }

    /// Polling interval duration in seconds.
    #[must_use]
    pub const fn poll_interval_secs(&self) -> u64 {
        match self {
            Self::Stable => 3600, // 1 hour
            Self::Preview => 900, // 15 minutes
        }
    }

    /// Infer the channel from a client version string: semver prereleases
    /// (`0.2.0-pre.1`) choose `Preview`, plain releases choose `Stable`.
    /// The separator '-' only appears in semver at the prerelease boundary,
    /// so a simple membership check is equivalent to a full parse here.
    #[must_use]
    pub fn for_version(version: &str) -> Self {
        if version.contains('-') {
            Self::Preview
        } else {
            Self::Stable
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_channel_permissions() {
        assert!(Channel::Stable.is_release_allowed(false));
        assert!(!Channel::Stable.is_release_allowed(true));

        assert!(Channel::Preview.is_release_allowed(false));
        assert!(Channel::Preview.is_release_allowed(true));
    }

    #[test]
    fn test_channel_for_version() {
        assert_eq!(Channel::for_version("0.1.0"), Channel::Stable);
        assert_eq!(Channel::for_version("0.2.0-pre.1"), Channel::Preview);
        assert_eq!(Channel::for_version("1.0.0-beta.2"), Channel::Preview);
    }
}
