//! How an entry is kept in files: one that describes it, and for a picture two
//! more. The describing one is written last, so what lacks it is a leftover.

use super::history::{Content, Entry, Picture, PictureData, kind_of};
use api::{ApiError, SecretFilesApi};
use jiff::ZonedDateTime;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

const ENTRY: &str = "entry";
const PICTURE: &str = "picture";
const THUMBNAIL: &str = "thumbnail";

#[derive(Serialize, Deserialize)]
struct Saved {
    content: SavedContent,
    source: Option<String>,
    copied_at: String,
    is_pinned: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum SavedContent {
    Text(String),
    Files(Vec<String>),
    Image {
        width: u32,
        height: u32,
        size: usize,
        digest: u64,
    },
}

fn name(id: u64, part: &str) -> String {
    format!("{id}.{part}")
}

fn id_of(name: &str) -> Option<u64> {
    name.split_once('.')?.0.parse().ok()
}

pub fn last_id(files: &dyn SecretFilesApi) -> u64 {
    let names = files.names();
    names
        .iter()
        .filter_map(|name| id_of(name))
        .max()
        .unwrap_or(0)
}

pub fn save(files: &dyn SecretFilesApi, entry: &Entry) -> Result<(), ApiError> {
    let content = match &entry.content {
        Content::Text(text) => SavedContent::Text(text.clone()),
        Content::Files(paths) => SavedContent::Files(paths.clone()),
        Content::Image(picture) => {
            if let Some(data) = &picture.data {
                files.save(&name(entry.id, PICTURE), &data.png)?;
                files.save(&name(entry.id, THUMBNAIL), &data.thumbnail)?;
            }
            SavedContent::Image {
                width: picture.width,
                height: picture.height,
                size: picture.size,
                digest: picture.digest,
            }
        }
    };
    let saved = Saved {
        content,
        source: entry.source.clone(),
        copied_at: entry.copied_at.to_string(),
        is_pinned: entry.is_pinned,
    };
    let bytes = serde_json::to_vec(&saved).map_err(|e| ApiError::Platform(e.to_string()))?;
    files.save(&name(entry.id, ENTRY), &bytes)
}

pub fn remove(files: &dyn SecretFilesApi, id: u64) -> Result<(), ApiError> {
    for part in [ENTRY, PICTURE, THUMBNAIL] {
        files.remove(&name(id, part))?;
    }
    Ok(())
}

/// Removes all but those of `kept`, also what cannot be read any more.
pub fn remove_others(files: &dyn SecretFilesApi, kept: &HashSet<u64>) -> Result<(), ApiError> {
    let names = files.names().into_iter();
    let mut others = names.filter(|name| id_of(name).is_none_or(|id| !kept.contains(&id)));
    others.try_for_each(|name| files.remove(&name))
}

/// Newest first.
pub fn load(files: &dyn SecretFilesApi) -> Vec<Entry> {
    let names = files.names();
    let ids: HashSet<u64> = names
        .iter()
        .filter(|name| name.ends_with(ENTRY))
        .filter_map(|name| id_of(name))
        .collect();
    let leftovers = names.iter().filter(|name| {
        let is_part = [ENTRY, PICTURE, THUMBNAIL]
            .iter()
            .any(|part| name.ends_with(part));
        !is_part || id_of(name).is_none_or(|id| !ids.contains(&id))
    });
    for name in leftovers {
        let _ = files.remove(name);
    }
    let mut entries: Vec<Entry> = ids.into_iter().filter_map(|id| entry(files, id)).collect();
    entries.sort_by_key(|entry| std::cmp::Reverse(entry.id));
    entries
}

fn entry(files: &dyn SecretFilesApi, id: u64) -> Option<Entry> {
    let bytes = files.load(&name(id, ENTRY))?;
    let saved: Saved = serde_json::from_slice(&bytes)
        .inspect_err(|e| eprintln!("Clipboard entry {id} is unreadable: {e}"))
        .ok()?;
    let content = match saved.content {
        SavedContent::Text(text) => Content::Text(text),
        SavedContent::Files(paths) => Content::Files(paths),
        SavedContent::Image {
            width,
            height,
            size,
            digest,
        } => Content::Image(Picture {
            width,
            height,
            size,
            digest,
            data: None,
        }),
    };
    Some(Entry {
        id,
        kind: kind_of(&content),
        content,
        source: saved.source,
        copied_at: saved.copied_at.parse().ok()?,
        is_pinned: saved.is_pinned,
        is_saved: true,
    })
}

pub fn thumbnail(files: &dyn SecretFilesApi, id: u64) -> Option<Vec<u8>> {
    files.load(&name(id, THUMBNAIL))
}

pub fn picture(files: &dyn SecretFilesApi, id: u64) -> Option<PictureData> {
    Some(PictureData {
        png: files.load(&name(id, PICTURE))?.into(),
        thumbnail: thumbnail(files, id)?.into(),
    })
}

pub fn is_older(entry: &Entry, days: u32, now: &ZonedDateTime) -> bool {
    let age = now.timestamp().as_second() - entry.copied_at.timestamp().as_second();
    age > i64::from(days) * 24 * 60 * 60
}
