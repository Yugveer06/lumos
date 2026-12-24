//! Copied contents, newest first. Only what the user pins is written to disk:
//! the clipboard carries passwords and private messages.

use super::pinned;
use api::{ApiError, ClipboardContent, StorageApi};
use jiff::ZonedDateTime;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

pub(super) const DEFAULT_MAX_ENTRIES: usize = 200;
const MAX_TOTAL_BYTES: usize = 32 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Text,
    Link,
    Color(u32),
    Image,
    Files,
}

#[derive(Debug, Clone)]
pub struct Entry {
    pub id: u64,
    pub content: ClipboardContent,
    pub kind: Kind,
    pub source: Option<String>,
    pub copied_at: ZonedDateTime,
    pub is_pinned: bool,
}

#[derive(Default)]
struct Entries {
    newest_first: Vec<Entry>,
    last_id: u64,
}

#[derive(Default)]
pub struct ClipboardHistory {
    entries: Mutex<Entries>,
    storage: Option<Arc<dyn StorageApi>>,
}

impl ClipboardHistory {
    /// Starts with the entries that were pinned earlier.
    #[must_use]
    pub fn open(storage: Arc<dyn StorageApi>) -> Self {
        let newest_first = pinned::load(storage.as_ref());
        let last_id = newest_first.iter().map(|entry| entry.id).max();
        Self {
            entries: Mutex::new(Entries {
                newest_first,
                last_id: last_id.unwrap_or(0),
            }),
            storage: Some(storage),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Entries> {
        self.entries.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Copying something again moves it to the top.
    pub fn record(
        &self,
        content: ClipboardContent,
        source: Option<String>,
        copied_at: ZonedDateTime,
        max_entries: usize,
    ) {
        let size = byte_size(&content);
        if is_blank(&content) || size > MAX_TOTAL_BYTES {
            return;
        }
        let mut entries = self.lock();
        let mut list = entries.newest_first.iter_mut();
        if let Some(entry) = list.find(|entry| entry.is_pinned && entry.content == content) {
            entry.source = source;
            entry.copied_at = copied_at;
            return;
        }
        entries.last_id += 1;
        let id = entries.last_id;
        let list = &mut entries.newest_first;
        list.retain(|entry| entry.content != content);
        list.insert(
            0,
            Entry {
                id,
                kind: kind_of(&content),
                content,
                source,
                copied_at,
                is_pinned: false,
            },
        );
        let (mut count, mut total) = (0, 0);
        list.retain(|entry| {
            if entry.is_pinned {
                return true;
            }
            count += 1;
            total += byte_size(&entry.content);
            count <= max_entries && total <= MAX_TOTAL_BYTES
        });
    }

    /// Pinned entries come first.
    pub fn matching(&self, text: &str, filter: impl Fn(Kind) -> bool, max: usize) -> Vec<Entry> {
        let words: Vec<String> = text.split_whitespace().map(str::to_lowercase).collect();
        let entries = self.lock();
        let list = &entries.newest_first;
        let pinned = list.iter().filter(|entry| entry.is_pinned);
        pinned
            .chain(list.iter().filter(|entry| !entry.is_pinned))
            .filter(|entry| filter(entry.kind) && contains_all(entry, &words))
            .take(max)
            .cloned()
            .collect()
    }

    pub fn get(&self, id: u64) -> Option<Entry> {
        let entries = self.lock();
        entries.newest_first.iter().find(|e| e.id == id).cloned()
    }

    pub fn set_pinned(&self, id: u64, is_pinned: bool) -> Result<(), ApiError> {
        self.change(|list| {
            if let Some(entry) = list.iter_mut().find(|entry| entry.id == id) {
                entry.is_pinned = is_pinned;
            }
        })
    }

    pub fn remove(&self, id: u64) -> Result<(), ApiError> {
        self.change(|list| list.retain(|entry| entry.id != id))
    }

    /// Removes everything that is not pinned.
    pub fn clear(&self) {
        self.lock().newest_first.retain(|entry| entry.is_pinned);
    }

    /// Changes nothing if the pinned entries cannot be saved.
    fn change(&self, change: impl FnOnce(&mut Vec<Entry>)) -> Result<(), ApiError> {
        let mut entries = self.lock();
        let mut changed = entries.newest_first.clone();
        change(&mut changed);
        let pinned_ids = |list: &[Entry]| -> Vec<u64> {
            let pinned = list.iter().filter(|entry| entry.is_pinned);
            pinned.map(|entry| entry.id).collect()
        };
        if let Some(storage) = &self.storage
            && pinned_ids(&changed) != pinned_ids(&entries.newest_first)
        {
            let pinned = changed.iter().filter(|entry| entry.is_pinned);
            pinned::save(storage.as_ref(), pinned)?;
        }
        entries.newest_first = changed;
        Ok(())
    }
}

fn contains_all(entry: &Entry, words: &[String]) -> bool {
    if words.is_empty() {
        return true;
    }
    let mut haystack = match &entry.content {
        ClipboardContent::Text(text) => text.to_lowercase(),
        ClipboardContent::Files(files) => files.join("\n").to_lowercase(),
        ClipboardContent::Image(_) => "image".to_string(),
    };
    if let Some(source) = &entry.source {
        haystack.push('\n');
        haystack.push_str(&source.to_lowercase());
    }
    words.iter().all(|word| haystack.contains(word))
}

fn is_blank(content: &ClipboardContent) -> bool {
    match content {
        ClipboardContent::Text(text) => text.trim().is_empty(),
        ClipboardContent::Files(files) => files.is_empty(),
        ClipboardContent::Image(_) => false,
    }
}

fn byte_size(content: &ClipboardContent) -> usize {
    match content {
        ClipboardContent::Text(text) => text.len(),
        ClipboardContent::Files(files) => files.iter().map(String::len).sum(),
        ClipboardContent::Image(image) => image.png.len() + image.thumbnail.len(),
    }
}

pub(super) fn kind_of(content: &ClipboardContent) -> Kind {
    match content {
        ClipboardContent::Image(_) => Kind::Image,
        ClipboardContent::Files(_) => Kind::Files,
        ClipboardContent::Text(text) => {
            let text = text.trim();
            if let Some(color) = hex_color(text) {
                Kind::Color(color)
            } else if is_link(text) {
                Kind::Link
            } else {
                Kind::Text
            }
        }
    }
}

fn is_link(text: &str) -> bool {
    let address = text
        .strip_prefix("https://")
        .or_else(|| text.strip_prefix("http://"));
    address.is_some_and(|rest| !rest.is_empty() && !rest.contains(char::is_whitespace))
}

fn hex_color(text: &str) -> Option<u32> {
    let digits = text.strip_prefix('#')?;
    if !digits.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let value = u32::from_str_radix(digits, 16).ok()?;
    match digits.len() {
        3 => {
            let (red, green, blue) = (value >> 8, value >> 4 & 0xF, value & 0xF);
            Some((red << 16 | green << 8 | blue) * 0x11)
        }
        6 => Some(value),
        8 => Some(value >> 8),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::MemoryStorage;
    use api::ClipboardImage;

    fn text(text: &str) -> ClipboardContent {
        ClipboardContent::Text(text.into())
    }

    fn image(bytes: usize) -> ClipboardContent {
        ClipboardContent::Image(ClipboardImage {
            png: vec![0; bytes].into(),
            thumbnail: Vec::new().into(),
            width: 1,
            height: 1,
        })
    }

    fn record(history: &ClipboardHistory, content: ClipboardContent) {
        history.record(
            content,
            Some("Notes".into()),
            ZonedDateTime::now(),
            DEFAULT_MAX_ENTRIES,
        );
    }

    fn contents(history: &ClipboardHistory, query: &str) -> Vec<ClipboardContent> {
        let entries = history.matching(query, |_| true, usize::MAX);
        entries.into_iter().map(|entry| entry.content).collect()
    }

    #[test]
    fn copying_again_moves_an_entry_to_the_top() {
        let history = ClipboardHistory::default();
        for content in ["one", "two", "one", "  \n"] {
            record(&history, text(content));
        }
        assert_eq!(contents(&history, ""), [text("one"), text("two")]);
    }

    #[test]
    fn searches_every_word_in_content_and_source() {
        let history = ClipboardHistory::default();
        record(&history, text("Hello wide World"));
        record(
            &history,
            ClipboardContent::Files(vec!["C:\\report.pdf".into()]),
        );
        assert_eq!(
            contents(&history, "world HELLO"),
            [text("Hello wide World")]
        );
        assert_eq!(contents(&history, "report").len(), 1);
        assert_eq!(contents(&history, "notes").len(), 2);
        assert!(contents(&history, "hello report").is_empty());
    }

    #[test]
    fn drops_the_oldest_beyond_the_limits() {
        let history = ClipboardHistory::default();
        for number in 0..=DEFAULT_MAX_ENTRIES {
            record(&history, text(&number.to_string()));
        }
        let kept = contents(&history, "");
        assert_eq!(kept.len(), DEFAULT_MAX_ENTRIES);
        assert_eq!(kept.last(), Some(&text("1")));

        record(&history, image(MAX_TOTAL_BYTES - "200".len()));
        assert_eq!(contents(&history, "").len(), 2);
        record(&history, image(MAX_TOTAL_BYTES + 1));
        assert_eq!(contents(&history, "").len(), 2);
    }

    #[test]
    fn removes_one_or_all() {
        let history = ClipboardHistory::default();
        record(&history, text("keep"));
        record(&history, text("secret"));
        let id = history.matching("secret", |_| true, 1)[0].id;
        history.remove(id).unwrap();
        assert!(history.get(id).is_none());
        assert_eq!(contents(&history, ""), [text("keep")]);
        history.clear();
        assert!(contents(&history, "").is_empty());
    }

    #[test]
    fn pinned_entries_stay_and_survive_reopening() {
        let storage = Arc::new(MemoryStorage::default());
        let history = ClipboardHistory::open(storage.clone());
        let pins = [
            text("address"),
            ClipboardContent::Files(vec!["C:\\a".into()]),
            image(3),
        ];
        for content in &pins {
            record(&history, content.clone());
            history
                .set_pinned(
                    history
                        .matching("", |_| true, 9)
                        .iter()
                        .find(|e| !e.is_pinned)
                        .unwrap()
                        .id,
                    true,
                )
                .unwrap();
        }
        for number in 0..=DEFAULT_MAX_ENTRIES {
            record(&history, text(&number.to_string()));
        }
        record(&history, pins[0].clone());
        let kept = contents(&history, "");
        assert_eq!(kept.len(), DEFAULT_MAX_ENTRIES + pins.len());
        let newest_first = [pins[2].clone(), pins[1].clone(), pins[0].clone()];
        assert_eq!(kept[..3], newest_first);

        history.clear();
        assert_eq!(contents(&history, ""), newest_first);
        let reopened = ClipboardHistory::open(storage.clone());
        assert_eq!(contents(&reopened, ""), newest_first);
        record(&reopened, text("new"));
        let entries = reopened.matching("", |_| true, 9);
        assert!(entries[..3].iter().all(|entry| entry.id != entries[3].id));

        let id = |index: usize| entries[index].id;
        reopened.set_pinned(id(0), false).unwrap();
        reopened.remove(id(1)).unwrap();
        let reopened = ClipboardHistory::open(storage);
        assert_eq!(contents(&reopened, ""), pins[..1]);
    }

    #[test]
    fn recognizes_links_and_colors() {
        for (content, kind) in [
            ("https://example.com/a?b=c", Kind::Link),
            (" http://example.com\n", Kind::Link),
            ("see https://example.com", Kind::Text),
            ("https:// nothing", Kind::Text),
            ("https://", Kind::Text),
            ("#fa0", Kind::Color(0x00FF_AA00)),
            ("#102030", Kind::Color(0x0010_2030)),
            ("#10203080", Kind::Color(0x0010_2030)),
            ("#1234", Kind::Text),
            ("#+12345", Kind::Text),
            ("#heading", Kind::Text),
        ] {
            assert_eq!(kind_of(&text(content)), kind, "{content}");
        }
    }
}
