//! Copied contents, newest first. They are written to files that only the user
//! can read, as the clipboard carries passwords and private messages.

use super::{pinned, saved};
use crate::settings::PluginSettings;
use api::{ApiError, ClipboardContent, ClipboardImage, SecretFilesApi, StorageApi};
use jiff::ZonedDateTime;
use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

const DEFAULT_MAX_ENTRIES: usize = 200;
const MAX_BYTES_IN_MEMORY: usize = 32 * 1024 * 1024;
const MAX_BYTES_OF_PICTURES: usize = 256 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Text,
    Link,
    Color(u32),
    Image,
    Files,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Content {
    Text(String),
    Files(Vec<String>),
    Image(Picture),
}

#[derive(Debug, Clone)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub size: usize,
    /// Tells pictures apart without reading them.
    pub digest: u64,
    /// `None` once it is in files, as many of these would fill the memory.
    pub data: Option<PictureData>,
}

impl PartialEq for Picture {
    fn eq(&self, other: &Self) -> bool {
        (self.digest, self.size) == (other.digest, other.size)
    }
}

impl Eq for Picture {}

#[derive(Debug, Clone)]
pub struct PictureData {
    pub png: Arc<[u8]>,
    pub thumbnail: Arc<[u8]>,
}

impl From<ClipboardContent> for Content {
    fn from(content: ClipboardContent) -> Self {
        match content {
            ClipboardContent::Text(text) => Self::Text(text),
            ClipboardContent::Files(files) => Self::Files(files),
            ClipboardContent::Image(image) => {
                let mut hasher = DefaultHasher::new();
                image.png.hash(&mut hasher);
                Self::Image(Picture {
                    width: image.width,
                    height: image.height,
                    size: image.png.len(),
                    digest: hasher.finish(),
                    data: Some(PictureData {
                        png: image.png,
                        thumbnail: image.thumbnail,
                    }),
                })
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct Entry {
    pub id: u64,
    pub content: Content,
    pub kind: Kind,
    pub source: Option<String>,
    pub copied_at: ZonedDateTime,
    pub is_pinned: bool,
    pub is_saved: bool,
}

/// How much of the history stays, apart from what is pinned.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// `None` keeps it only until Lumos closes.
    pub days: Option<u32>,
    pub entries: usize,
}

impl Limits {
    #[must_use]
    pub fn of(settings: &PluginSettings) -> Self {
        let entries = settings.text("max_entries").parse();
        Self {
            days: settings.text("keep_for").parse().ok(),
            entries: entries.unwrap_or(DEFAULT_MAX_ENTRIES),
        }
    }
}

struct Entries {
    newest_first: Vec<Entry>,
    last_id: u64,
    limits: Limits,
}

pub struct ClipboardHistory {
    entries: Mutex<Entries>,
    files: Arc<dyn SecretFilesApi>,
}

impl ClipboardHistory {
    #[must_use]
    pub fn new(files: Arc<dyn SecretFilesApi>, limits: Limits) -> Self {
        Self {
            entries: Mutex::new(Entries {
                newest_first: Vec::new(),
                last_id: 0,
                limits,
            }),
            files,
        }
    }

    /// Reads what was kept. Until that is done, all else waits.
    pub fn load(&self, storage: &dyn StorageApi, started: impl FnOnce()) {
        let mut entries = self.lock();
        started();
        entries.last_id = saved::last_id(self.files.as_ref());
        entries.newest_first = saved::load(self.files.as_ref());
        if entries.limits.days.is_none() {
            report(self.drop_unpinned(&mut entries));
        }
        report(self.take_over_pinned(&mut entries, storage));
        self.apply(&mut entries, &ZonedDateTime::now());
    }

    /// All of them or none: one that is deleted here would come back as long as
    /// the former document has it.
    fn take_over_pinned(
        &self,
        entries: &mut Entries,
        storage: &dyn StorageApi,
    ) -> Result<(), ApiError> {
        let former = pinned::load(storage);
        if former.is_empty() {
            return Ok(());
        }
        let mut added = Vec::new();
        for pinned in former.into_iter().rev() {
            let content = Content::from(pinned.content);
            let list = &entries.newest_first;
            if list
                .iter()
                .any(|entry| entry.is_pinned && entry.content == content)
            {
                continue;
            }
            entries.last_id += 1;
            added.push(Entry {
                id: entries.last_id,
                kind: kind_of(&content),
                content,
                source: pinned.source,
                copied_at: pinned.copied_at,
                is_pinned: true,
                is_saved: false,
            });
        }
        let saved = added.iter_mut().try_for_each(|entry| self.save(entry));
        if let Err(e) = saved.and_then(|()| pinned::forget(storage)) {
            for entry in added {
                report(saved::remove(self.files.as_ref(), entry.id));
            }
            return Err(e);
        }
        added.reverse();
        added.append(&mut entries.newest_first);
        entries.newest_first = added;
        Ok(())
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
    ) {
        let content = Content::from(content);
        if is_blank(&content) || size(&content) > MAX_BYTES_IN_MEMORY {
            return;
        }
        let mut entries = self.lock();
        let mut list = entries.newest_first.iter_mut();
        if let Some(entry) = list.find(|entry| entry.is_pinned && entry.content == content) {
            entry.source = source;
            entry.copied_at = copied_at;
            report(self.save(entry));
            return;
        }
        let list = entries.newest_first.iter();
        let former = list.filter(|entry| entry.content == content);
        for id in former.map(|entry| entry.id).collect::<Vec<_>>() {
            report(self.take_out(&mut entries, id));
        }
        entries.last_id += 1;
        let entry = Entry {
            id: entries.last_id,
            kind: kind_of(&content),
            content,
            source,
            copied_at: copied_at.clone(),
            is_pinned: false,
            is_saved: false,
        };
        entries.newest_first.insert(0, entry);
        self.apply(&mut entries, &copied_at);
    }

    pub fn follow(&self, limits: Limits) {
        self.lock().limits = limits;
        self.tidy();
    }

    /// Takes out what has become too old.
    pub fn tidy(&self) {
        self.apply(&mut self.lock(), &ZonedDateTime::now());
    }

    fn apply(&self, entries: &mut Entries, now: &ZonedDateTime) {
        let limits = entries.limits;
        let list = &mut entries.newest_first;
        if limits.days.is_some() {
            let mut unsaved = list.iter_mut().filter(|entry| !entry.is_saved);
            // With a full disk, trying the others would only take time.
            report(unsaved.try_for_each(|entry| self.save(entry)));
        }

        let (mut count, mut in_memory, mut in_pictures) = (0, 0, 0);
        let is_kept = |entry: &Entry| {
            if entry.is_pinned {
                return true;
            }
            if limits
                .days
                .is_some_and(|days| saved::is_older(entry, days, now))
            {
                return false;
            }
            count += 1;
            let is_in_files = limits.days.is_some()
                && matches!(&entry.content, Content::Image(image) if image.data.is_none());
            if is_in_files {
                in_pictures += size(&entry.content);
            } else {
                in_memory += size(&entry.content);
            }
            count <= limits.entries
                && in_memory <= MAX_BYTES_IN_MEMORY
                && in_pictures <= MAX_BYTES_OF_PICTURES
        };
        let (kept, gone): (Vec<Entry>, Vec<Entry>) =
            std::mem::take(list).into_iter().partition(is_kept);
        *list = kept;
        for entry in gone.iter().filter(|entry| entry.is_saved) {
            report(saved::remove(self.files.as_ref(), entry.id));
        }

        if limits.days.is_none() {
            let saved = list.iter_mut().filter(|entry| entry.is_saved);
            let saved = saved.filter(|entry| !entry.is_pinned);
            report(saved::first_error(saved.map(|entry| self.unsave(entry))));
        }
    }

    fn save(&self, entry: &mut Entry) -> Result<(), ApiError> {
        saved::save(self.files.as_ref(), entry)?;
        entry.is_saved = true;
        if let Content::Image(picture) = &mut entry.content {
            picture.data = None;
        }
        Ok(())
    }

    fn unsave(&self, entry: &mut Entry) -> Result<(), ApiError> {
        if let Content::Image(picture) = &mut entry.content {
            let data = saved::picture(self.files.as_ref(), entry.id);
            picture.data = Some(data.ok_or_else(unreadable)?);
        }
        saved::remove(self.files.as_ref(), entry.id)?;
        entry.is_saved = false;
        Ok(())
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

    /// What was copied, as a whole.
    pub fn content(&self, entry: &Entry) -> Result<ClipboardContent, ApiError> {
        Ok(match &entry.content {
            Content::Text(text) => ClipboardContent::Text(text.clone()),
            Content::Files(files) => ClipboardContent::Files(files.clone()),
            Content::Image(picture) => {
                let data = picture.data.clone();
                let data = data.or_else(|| saved::picture(self.files.as_ref(), entry.id));
                let data = data.ok_or_else(unreadable)?;
                ClipboardContent::Image(ClipboardImage {
                    png: data.png,
                    thumbnail: data.thumbnail,
                    width: picture.width,
                    height: picture.height,
                })
            }
        })
    }

    pub fn thumbnail(&self, entry: &Entry) -> Option<Arc<[u8]>> {
        let Content::Image(picture) = &entry.content else {
            return None;
        };
        match &picture.data {
            Some(data) => Some(data.thumbnail.clone()),
            None => saved::thumbnail(self.files.as_ref(), entry.id).map(Arc::from),
        }
    }

    /// Changes nothing if that cannot be saved.
    pub fn set_pinned(&self, id: u64, is_pinned: bool) -> Result<(), ApiError> {
        let mut entries = self.lock();
        let mut list = entries.newest_first.iter_mut();
        if let Some(entry) = list.find(|entry| entry.id == id) {
            let mut changed = Entry {
                is_pinned,
                ..entry.clone()
            };
            self.save(&mut changed)?;
            *entry = changed;
        }
        self.apply(&mut entries, &ZonedDateTime::now());
        Ok(())
    }

    pub fn remove(&self, id: u64) -> Result<(), ApiError> {
        self.take_out(&mut self.lock(), id)
    }

    fn take_out(&self, entries: &mut Entries, id: u64) -> Result<(), ApiError> {
        saved::remove(self.files.as_ref(), id)?;
        entries.newest_first.retain(|entry| entry.id != id);
        Ok(())
    }

    /// Removes everything that is not pinned.
    pub fn clear(&self) -> Result<(), ApiError> {
        self.drop_unpinned(&mut self.lock())
    }

    fn drop_unpinned(&self, entries: &mut Entries) -> Result<(), ApiError> {
        entries.newest_first.retain(|entry| entry.is_pinned);
        saved::remove_unpinned(self.files.as_ref())
    }
}

fn unreadable() -> ApiError {
    ApiError::Platform("The picture cannot be read".to_string())
}

fn report(outcome: Result<(), ApiError>) {
    if let Err(e) = outcome {
        eprintln!("Could not keep the clipboard history: {e}");
    }
}

fn contains_all(entry: &Entry, words: &[String]) -> bool {
    if words.is_empty() {
        return true;
    }
    let mut haystack = match &entry.content {
        Content::Text(text) => text.to_lowercase(),
        Content::Files(files) => files.join("\n").to_lowercase(),
        Content::Image(_) => "image".to_string(),
    };
    if let Some(source) = &entry.source {
        haystack.push('\n');
        haystack.push_str(&source.to_lowercase());
    }
    words.iter().all(|word| haystack.contains(word))
}

fn is_blank(content: &Content) -> bool {
    match content {
        Content::Text(text) => text.trim().is_empty(),
        Content::Files(files) => files.is_empty(),
        Content::Image(_) => false,
    }
}

fn size(content: &Content) -> usize {
    match content {
        Content::Text(text) => text.len(),
        Content::Files(files) => files.iter().map(String::len).sum(),
        Content::Image(picture) => picture.size,
    }
}

pub fn kind_of(content: &Content) -> Kind {
    match content {
        Content::Image(_) => Kind::Image,
        Content::Files(_) => Kind::Files,
        Content::Text(text) => {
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
    use crate::test_support::{MemorySecretFiles, MemoryStorage};
    use jiff::ToSpan as _;
    use serde_json::json;

    const LIMITS: Limits = Limits {
        days: Some(7),
        entries: DEFAULT_MAX_ENTRIES,
    };
    const UNTIL_CLOSED: Limits = Limits {
        days: None,
        ..LIMITS
    };

    fn history() -> ClipboardHistory {
        ClipboardHistory::new(Arc::new(MemorySecretFiles::default()), LIMITS)
    }

    fn reopened(files: &Arc<MemorySecretFiles>, limits: Limits) -> ClipboardHistory {
        let history = ClipboardHistory::new(files.clone(), limits);
        history.load(&MemoryStorage::default(), || {});
        history
    }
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
        history.record(content, Some("Notes".into()), ZonedDateTime::now());
    }

    fn contents(history: &ClipboardHistory, query: &str) -> Vec<ClipboardContent> {
        let entries = history.matching(query, |_| true, usize::MAX);
        let contents = entries.iter().map(|entry| history.content(entry));
        contents.collect::<Result<_, _>>().unwrap()
    }

    #[test]
    fn copying_again_moves_an_entry_to_the_top() {
        let history = history();
        for content in ["one", "two", "one", "  \n"] {
            record(&history, text(content));
        }
        assert_eq!(contents(&history, ""), [text("one"), text("two")]);
    }

    #[test]
    fn searches_every_word_in_content_and_source() {
        let history = history();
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
        let history = history();
        for number in 0..=DEFAULT_MAX_ENTRIES {
            record(&history, text(&number.to_string()));
        }
        let kept = contents(&history, "");
        assert_eq!(kept.len(), DEFAULT_MAX_ENTRIES);
        assert_eq!(kept.last(), Some(&text("1")));

        let copy = |content, limits| {
            history.follow(limits);
            history.record(content, None, ZonedDateTime::now());
        };
        copy(image(MAX_BYTES_IN_MEMORY - "200".len()), UNTIL_CLOSED);
        assert_eq!(contents(&history, "").len(), 2);
        copy(image(MAX_BYTES_IN_MEMORY + 1), UNTIL_CLOSED);
        assert_eq!(contents(&history, "").len(), 2);

        // Pictures in files have more room.
        copy(image(MAX_BYTES_IN_MEMORY), LIMITS);
        copy(text("after"), LIMITS);
        assert_eq!(contents(&history, "").len(), 4);
    }

    #[test]
    fn removes_one_or_all() {
        let history = history();
        record(&history, text("keep"));
        record(&history, text("secret"));
        let id = history.matching("secret", |_| true, 1)[0].id;
        history.remove(id).unwrap();
        assert!(history.get(id).is_none());
        assert_eq!(contents(&history, ""), [text("keep")]);
        history.clear().unwrap();
        assert!(contents(&history, "").is_empty());
    }

    fn sample() -> [ClipboardContent; 3] {
        [
            text("address"),
            ClipboardContent::Files(vec!["C:\\a".into()]),
            image(3),
        ]
    }

    fn pin_all(history: &ClipboardHistory) {
        for entry in history.matching("", |_| true, usize::MAX) {
            history.set_pinned(entry.id, true).unwrap();
        }
    }

    #[test]
    fn all_is_there_again_after_a_restart() {
        let files = Arc::default();
        let history = reopened(&files, LIMITS);
        for content in sample() {
            record(&history, content);
        }
        let entries = history.matching("", |_| true, 9);
        let holds_picture =
            |entry: &Entry| matches!(&entry.content, Content::Image(image) if image.data.is_some());
        assert!(!entries.iter().any(holds_picture));

        let again = reopened(&files, LIMITS);
        let mut expected = sample();
        expected.reverse();
        assert_eq!(contents(&again, ""), expected);
        assert_eq!(
            again.matching("", |_| true, 9)[0].source.as_deref(),
            Some("Notes")
        );
        record(&again, image(3));
        record(&again, text("new"));
        assert_eq!(contents(&again, "").len(), 4);
        let id = again.matching("new", |_| true, 1)[0].id;
        assert!(entries.iter().all(|entry| entry.id < id));

        again.remove(id).unwrap();
        assert_eq!(contents(&reopened(&files, LIMITS), "").len(), 3);
        again.clear().unwrap();
        assert!(files.names().is_empty());
    }

    #[test]
    fn what_is_too_old_leaves_unless_it_is_pinned() {
        let files = Arc::default();
        let history = reopened(&files, LIMITS);
        let now = ZonedDateTime::now();
        for (name, days) in [("pinned", 30), ("old", 8), ("recent", 6)] {
            let copied_at = now.checked_sub(days.days()).unwrap();
            history.record(text(name), None, copied_at);
            if name == "pinned" {
                pin_all(&history);
            }
        }
        assert_eq!(contents(&reopened(&files, LIMITS), "").len(), 2);
        let day = Limits {
            days: Some(1),
            ..LIMITS
        };
        history.follow(day);
        assert_eq!(contents(&history, ""), [text("pinned")]);
        assert_eq!(files.names().len(), 1);
    }

    #[test]
    fn without_keeping_only_pinned_entries_are_in_files() {
        let files = Arc::default();
        let history = reopened(&files, LIMITS);
        record(&history, text("pinned"));
        pin_all(&history);
        for content in sample() {
            record(&history, content);
        }
        let all = contents(&history, "");
        history.follow(UNTIL_CLOSED);
        assert_eq!(contents(&history, ""), all);
        assert_eq!(files.names().len(), 1);
        assert_eq!(contents(&reopened(&files, LIMITS), ""), [text("pinned")]);

        history.follow(LIMITS);
        assert_eq!(contents(&reopened(&files, LIMITS), ""), all);
        assert_eq!(
            contents(&reopened(&files, UNTIL_CLOSED), ""),
            [text("pinned")]
        );
        assert_eq!(files.names().len(), 1);
        let pinned = history.matching("", |_| true, 1)[0].id;
        history.follow(UNTIL_CLOSED);
        history.set_pinned(pinned, false).unwrap();
        assert!(files.names().is_empty());
    }

    #[test]
    fn a_full_disk_costs_nothing_that_is_in_memory() {
        let files: Arc<MemorySecretFiles> = Arc::default();
        let history = reopened(&files, LIMITS);
        files.fail(true);
        for content in sample() {
            record(&history, content);
        }
        assert_eq!(contents(&history, "").len(), 3);
        let id = history.matching("", |_| true, 1)[0].id;
        assert!(history.set_pinned(id, true).is_err());
        assert!(!history.get(id).unwrap().is_pinned);
        files.fail(false);
        history.follow(LIMITS);
        assert_eq!(contents(&reopened(&files, LIMITS), "").len(), 3);
    }

    #[test]
    fn leftovers_go_and_what_cannot_be_read_waits_until_all_is_cleared() {
        let files: Arc<MemorySecretFiles> = Arc::default();
        files.save("5.picture", b"half of an entry").unwrap();
        files.save("6.entry.tmp", b"half of a file").unwrap();
        files.save("6.entry", b"not readable").unwrap();
        let history = reopened(&files, LIMITS);
        assert_eq!(files.names(), ["6.entry"]);
        record(&history, text("new"));
        assert_eq!(history.matching("", |_| true, 1)[0].id, 7);
        history.clear().unwrap();
        assert!(files.names().is_empty());
    }

    #[test]
    fn pinned_entries_stay_and_move_out_of_the_former_document() {
        let storage = MemoryStorage::default();
        let former = json!([
            {"content": {"image": {"png": "0a0b", "thumbnail": "0c", "width": 1, "height": 2}},
             "source": null, "copied_at": "2026-01-02T03:04:05+01:00[Europe/Berlin]"},
            {"content": {"text": "address"}, "source": "Notes", "copied_at": "unknown"},
        ]);
        storage
            .save("pinned-clipboard", &former.to_string())
            .unwrap();
        let files: Arc<MemorySecretFiles> = Arc::default();
        let open = || {
            let history = ClipboardHistory::new(files.clone(), UNTIL_CLOSED);
            history.load(&storage, || {});
            history
        };
        files.fail(true);
        assert!(contents(&open(), "").is_empty());
        assert!(files.names().is_empty());
        assert_ne!(storage.load("pinned-clipboard").as_deref(), Some("[]"));
        files.fail(false);
        open();
        assert_eq!(storage.load("pinned-clipboard").as_deref(), Some("[]"));

        let history = open();
        let picture = ClipboardContent::Image(ClipboardImage {
            png: vec![10, 11].into(),
            thumbnail: vec![12].into(),
            width: 1,
            height: 2,
        });
        assert_eq!(contents(&history, ""), [picture, text("address")]);
        for number in 0..=DEFAULT_MAX_ENTRIES {
            record(&history, text(&number.to_string()));
        }
        record(&history, text("address"));
        assert_eq!(contents(&history, "").len(), DEFAULT_MAX_ENTRIES + 2);
        history.clear().unwrap();
        assert_eq!(contents(&open(), "").len(), 2);
    }

    #[test]
    fn what_cannot_be_read_now_is_not_lost() {
        let files: Arc<MemorySecretFiles> = Arc::default();
        let history = reopened(&files, LIMITS);
        record(&history, text("pinned"));
        pin_all(&history);
        record(&history, image(3));
        record(&history, text("other"));

        files.hide(true);
        history.follow(UNTIL_CLOSED);
        assert!(files.names().iter().any(|name| name == "2.picture"));
        assert!(!files.names().iter().any(|name| name == "3.entry"));
        let blind = reopened(&files, UNTIL_CLOSED);
        blind.clear().unwrap();
        assert_eq!(files.names(), ["1.pinned"]);
        files.hide(false);
        assert_eq!(contents(&reopened(&files, LIMITS), ""), [text("pinned")]);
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
            assert_eq!(kind_of(&Content::from(text(content))), kind, "{content}");
        }
    }
}
