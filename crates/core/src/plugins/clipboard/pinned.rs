//! Stored form of pinned entries, which outlive the rest of the history.

use super::history::{Entry, kind_of};
use crate::stored;
use api::{ApiError, ClipboardContent, ClipboardImage, StorageApi};
use jiff::ZonedDateTime;
use serde::{Deserialize, Serialize};
use std::fmt::Write as _;

const STORAGE_KEY: &str = "pinned-clipboard";

#[derive(Serialize, Deserialize)]
struct Saved {
    content: SavedContent,
    source: Option<String>,
    copied_at: String,
}

#[derive(Serialize, Deserialize)]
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

pub fn save<'a>(
    storage: &dyn StorageApi,
    entries: impl Iterator<Item = &'a Entry>,
) -> Result<(), ApiError> {
    let saved: Vec<Saved> = entries
        .map(|entry| Saved {
            content: match &entry.content {
                ClipboardContent::Text(text) => SavedContent::Text(text.clone()),
                ClipboardContent::Files(files) => SavedContent::Files(files.clone()),
                ClipboardContent::Image(image) => SavedContent::Image {
                    png: to_hex(&image.png),
                    thumbnail: to_hex(&image.thumbnail),
                    width: image.width,
                    height: image.height,
                },
            },
            source: entry.source.clone(),
            copied_at: entry.copied_at.to_string(),
        })
        .collect();
    let text = serde_json::to_string(&saved).map_err(|e| ApiError::Platform(e.to_string()))?;
    storage.save(STORAGE_KEY, &text)
}

pub fn load(storage: &dyn StorageApi) -> Vec<Entry> {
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
        Some((content, saved.source, saved.copied_at))
    });
    entries
        .zip(1..)
        .map(|((content, source, copied_at), id)| Entry {
            id,
            kind: kind_of(&content),
            content,
            source,
            copied_at: copied_at.parse().unwrap_or_else(|_| ZonedDateTime::now()),
            is_pinned: true,
        })
        .collect()
}

fn to_hex(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(text, "{byte:02x}");
    }
    text
}

fn from_hex(text: &str) -> Option<Vec<u8>> {
    let digits = text.as_bytes().chunks(2);
    digits
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok())
        .collect()
}
