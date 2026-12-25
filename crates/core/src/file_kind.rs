//! What to call a file, and which icon it gets, going by its extension.

use std::path::Path;

const KINDS: [(&str, &str, &str); 52] = [
    ("txt", "text-file", "Text"),
    ("md", "text-file", "Text"),
    ("log", "text-file", "Log"),
    ("doc", "text-file", "Document"),
    ("docx", "text-file", "Document"),
    ("odt", "text-file", "Document"),
    ("rtf", "text-file", "Document"),
    ("pdf", "pdf", "PDF"),
    ("xls", "sheet", "Spreadsheet"),
    ("xlsx", "sheet", "Spreadsheet"),
    ("ods", "sheet", "Spreadsheet"),
    ("csv", "sheet", "CSV"),
    ("ppt", "slides", "Presentation"),
    ("pptx", "slides", "Presentation"),
    ("odp", "slides", "Presentation"),
    ("png", "image", "Image"),
    ("jpg", "image", "Image"),
    ("jpeg", "image", "Image"),
    ("gif", "image", "Image"),
    ("webp", "image", "Image"),
    ("svg", "image", "Image"),
    ("bmp", "image", "Image"),
    ("psd", "image", "Photoshop"),
    ("mp4", "video", "Video"),
    ("mkv", "video", "Video"),
    ("mov", "video", "Video"),
    ("webm", "video", "Video"),
    ("mp3", "audio", "Audio"),
    ("wav", "audio", "Audio"),
    ("flac", "audio", "Audio"),
    ("ogg", "audio", "Audio"),
    ("zip", "archive", "Archive"),
    ("rar", "archive", "Archive"),
    ("7z", "archive", "Archive"),
    ("rs", "code", "Rust"),
    ("js", "code", "JavaScript"),
    ("ts", "code", "TypeScript"),
    ("tsx", "code", "TypeScript"),
    ("jsx", "code", "JavaScript"),
    ("py", "code", "Python"),
    ("html", "code", "HTML"),
    ("css", "code", "CSS"),
    ("json", "code", "JSON"),
    ("toml", "code", "TOML"),
    ("yaml", "code", "YAML"),
    ("yml", "code", "YAML"),
    ("xml", "code", "XML"),
    ("c", "code", "C"),
    ("cpp", "code", "C++"),
    ("cs", "code", "C#"),
    ("go", "code", "Go"),
    ("sh", "code", "Script"),
];

/// Icon name and label.
pub fn describe(file_name: &str) -> (&'static str, String) {
    let extension = Path::new(file_name).extension();
    let extension = extension.map(|e| e.to_string_lossy().to_lowercase());
    let Some(extension) = extension else {
        return ("file", "File".to_string());
    };
    KINDS
        .iter()
        .find(|(known, ..)| *known == extension)
        .map_or_else(
            || ("file", extension.to_uppercase()),
            |(_, icon, label)| (*icon, (*label).to_string()),
        )
}

/// The folder a file is in, without the part that is the same for all of the
/// user's files.
pub fn shown_folder(path: &str) -> String {
    let folder = path
        .rsplit_once(['\\', '/'])
        .map_or("", |(folder, _)| folder);
    let home = std::env::var("USERPROFILE").unwrap_or_default();
    let below_home = folder
        .strip_prefix(&home)
        .and_then(|rest| rest.strip_prefix('\\'))
        .filter(|rest| !home.is_empty() && !rest.is_empty());
    below_home.unwrap_or(folder).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn describes_files() {
        assert_eq!(describe("a.b.RS"), ("code", "Rust".into()));
        assert_eq!(describe("save.sii"), ("file", "SII".into()));
        assert_eq!(describe("Makefile"), ("file", "File".into()));
        assert_eq!(shown_folder("Q:\\x\\a.txt"), "Q:\\x");
    }
}
