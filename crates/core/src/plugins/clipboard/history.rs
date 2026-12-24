//! Copied contents, newest first. Kept in memory only: the clipboard carries
//! passwords and private messages that must not end up on disk.

use api::ClipboardContent;
use jiff::ZonedDateTime;
use std::sync::{Mutex, MutexGuard, PoisonError};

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
}

#[derive(Default)]
struct Entries {
    newest_first: Vec<Entry>,
    last_id: u64,
}

#[derive(Default)]
pub struct ClipboardHistory(Mutex<Entries>);

impl ClipboardHistory {
    fn lock(&self) -> MutexGuard<'_, Entries> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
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
            },
        );
        list.truncate(max_entries);
        let mut total = 0;
        list.retain(|entry| {
            total += byte_size(&entry.content);
            total <= MAX_TOTAL_BYTES
        });
    }

    pub fn matching(&self, text: &str, filter: impl Fn(Kind) -> bool, max: usize) -> Vec<Entry> {
        let words: Vec<String> = text.split_whitespace().map(str::to_lowercase).collect();
        self.lock()
            .newest_first
            .iter()
            .filter(|entry| filter(entry.kind) && contains_all(entry, &words))
            .take(max)
            .cloned()
            .collect()
    }

    pub fn get(&self, id: u64) -> Option<Entry> {
        let entries = self.lock();
        entries.newest_first.iter().find(|e| e.id == id).cloned()
    }

    pub fn remove(&self, id: u64) {
        self.lock().newest_first.retain(|entry| entry.id != id);
    }

    pub fn clear(&self) {
        self.lock().newest_first.clear();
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

fn kind_of(content: &ClipboardContent) -> Kind {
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
        history.remove(id);
        assert!(history.get(id).is_none());
        assert_eq!(contents(&history, ""), [text("keep")]);
        history.clear();
        assert!(contents(&history, "").is_empty());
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
