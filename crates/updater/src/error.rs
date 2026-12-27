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
        use io::ErrorKind::{InvalidData, InvalidInput, UnexpectedEof};
        match error {
            // What unpacking says about a damaged archive.
            ZipError::Io(error)
                if matches!(error.kind(), InvalidData | InvalidInput | UnexpectedEof) =>
            {
                Self::Zip(error.to_string())
            }
            ZipError::Io(error) => Self::Io(error),
            error => Self::Zip(error.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Cursor, Read, Write};
    use zip::write::SimpleFileOptions;
    use zip::{CompressionMethod, ZipArchive, ZipWriter};

    fn unpacking_damaged(method: CompressionMethod) -> UpdaterError {
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        let options = SimpleFileOptions::default().compression_method(method);
        writer.start_file("lumos.exe", options).unwrap();
        writer.write_all(&[7; 4096]).unwrap();
        let mut bytes = writer.finish().unwrap().into_inner();
        let content = 30 + "lumos.exe".len();
        bytes[content..content + 4].fill(0xFF);
        let mut archive = ZipArchive::new(Cursor::new(bytes)).unwrap();
        let mut file = archive.by_index(0).unwrap();
        let error = file.read_to_end(&mut Vec::new()).unwrap_err();
        ZipError::Io(error).into()
    }

    #[test]
    fn a_damaged_archive_is_no_problem_of_the_disk() {
        for method in [CompressionMethod::Stored, CompressionMethod::Deflated] {
            let error = unpacking_damaged(method);
            assert!(matches!(error, UpdaterError::Zip(_)), "{method}: {error:?}");
        }
        let full = io::Error::from(io::ErrorKind::StorageFull);
        assert!(matches!(ZipError::Io(full).into(), UpdaterError::Io(_)));
    }
}
