use std::io;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum UpdaterError {
    #[error("HTTP request failed: {0}")]
    Http(String),

    #[error("Failed to parse JSON response: {0}")]
    Json(#[from] serde_json::Error),

    #[error("Invalid semver tag '{0}': {1}")]
    Semver(String, semver::Error),

    #[error("IO error: {0}")]
    Io(#[from] io::Error),

    #[error("Checksum mismatch: expected {expected}, calculated {calculated}")]
    ChecksumMismatch {
        expected: String,
        calculated: String,
    },

    #[error("Checksum sidecar missing for release")]
    ChecksumMissing,

    #[error("Checksum sidecar is empty or malformed")]
    ChecksumEmpty,

    #[error("Zip extraction error: {0}")]
    Zip(String),

    #[error("No release asset found matching target platform")]
    AssetNotFound,

    #[error("System error: {0}")]
    System(String),
}
