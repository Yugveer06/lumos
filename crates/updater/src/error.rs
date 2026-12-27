use std::io;
use thiserror::Error;
use zip::result::ZipError;

#[derive(Debug, Error)]
pub enum UpdaterError {
    #[error("HTTP request failed: {0}")]
    Http(String),

    #[error("HTTP status {0}")]
    Status(u32),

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

    #[error("System error: {0}")]
    System(String),
}

impl From<ZipError> for UpdaterError {
    fn from(error: ZipError) -> Self {
        match error {
            ZipError::Io(error) if error.kind() != io::ErrorKind::UnexpectedEof => Self::Io(error),
            error => Self::Zip(error.to_string()),
        }
    }
}
