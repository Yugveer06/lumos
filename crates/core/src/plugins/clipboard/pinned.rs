//! The one document that held pinned entries until 0.8, not encrypted.

use crate::stored;
use api::{ApiError, ClipboardContent, ClipboardImage, StorageApi};
use jiff::ZonedDateTime;
use serde::Deserialize;

const STORAGE_KEY: &str = "pinned-clipboard";

#[derive(Deserialize)]
struct Saved {
    content: SavedContent,
    source: Option<String>,
    copied_at: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
enum SavedContent {
    Text(String),
    Files(Vec<String>),
    /// Bytes are hexadecimal.
    Image {
        png: String,
        thumbnail: String,
        width: u32,
        height: u32,
    },
}

pub struct Pinned {
    pub content: ClipboardContent,
    pub source: Option<String>,
    pub copied_at: ZonedDateTime,
}

/// Newest first.
pub fn load(storage: &dyn StorageApi) -> Vec<Pinned> {
    let saved: Vec<Saved> = stored::load(storage, STORAGE_KEY).unwrap_or_default();
    let entries = saved.into_iter().filter_map(|saved| {
        let content = match saved.content {
            SavedContent::Text(text) => ClipboardContent::Text(text),
            SavedContent::Files(files) => ClipboardContent::Files(files),
            SavedContent::Image {
                png,
                thumbnail,
                width,
                height,
            } => ClipboardContent::Image(ClipboardImage {
                png: from_hex(&png)?.into(),
                thumbnail: from_hex(&thumbnail)?.into(),
                width,
                height,
            }),
        };
        Some(Pinned {
            content,
            source: saved.source,
            copied_at: saved
                .copied_at
                .parse()
                .unwrap_or_else(|_| ZonedDateTime::now()),
        })
    });
    entries.collect()
}

pub fn forget(storage: &dyn StorageApi) -> Result<(), ApiError> {
    storage.save(STORAGE_KEY, "[]")
}

fn from_hex(text: &str) -> Option<Vec<u8>> {
    let digits = text.as_bytes().chunks(2);
    digits
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok())
        .collect()
}
