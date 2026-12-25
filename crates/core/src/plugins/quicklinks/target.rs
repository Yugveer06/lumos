//! What a quicklink points to: an address with a scheme, or a path.

use crate::placeholder::PlaceholderResolver;
use std::path::Path;

const PLACEHOLDERS: [&str; 4] = ["query", "clipboard", "date", "time"];

/// Turns what the user typed into something Windows can open.
pub fn parse(text: &str) -> Result<String, String> {
    // Explorer's "Copy as path" adds quotes.
    let text = text.trim().trim_matches('"');
    if text.is_empty() {
        return Err("Enter a web address, folder or file".to_string());
    }
    let tokens = PlaceholderResolver::tokens(text);
    if let Some(unknown) = tokens
        .iter()
        .find(|token| !PLACEHOLDERS.contains(&token.as_str()))
    {
        return Err(format!(
            "{{{unknown}}} is not a placeholder. Write {{{{ and }}}} for plain braces"
        ));
    }
    if is_path(text) {
        // Asking about a network share can take many seconds.
        let is_checkable = tokens.is_empty() && !text.starts_with("\\\\");
        if is_checkable && !Path::new(&resolved_braces(text)).exists() {
            return Err("There is nothing at this path".to_string());
        }
        return Ok(text.to_string());
    }
    if has_scheme(text) {
        return Ok(text.to_string());
    }
    let host = text.split(['/', '?', '#']).next().unwrap_or_default();
    // Names without a dot are on the own network, where few have certificates.
    if host == "localhost" || (has_port(host) && !host.contains('.')) {
        return Ok(format!("http://{text}"));
    }
    if host.contains('.') && !host.contains([' ', '{', '\\']) && !host.starts_with('.') {
        return Ok(format!("https://{text}"));
    }
    Err("Enter a web address or a full path such as C:\\Projects".to_string())
}

pub fn is_path(link: &str) -> bool {
    let bytes = link.as_bytes();
    let has_drive = bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'\\' | b'/');
    has_drive || link.starts_with("\\\\")
}

/// Where the result's icon comes from. Empty when that depends on what is
/// filled in.
pub fn shown(link: &str) -> String {
    let is_web = link.starts_with("https://") || link.starts_with("http://");
    let is_fixed_path = is_path(link) && PlaceholderResolver::tokens(link).is_empty();
    if is_web {
        link.to_string()
    } else if is_fixed_path {
        resolved_braces(link)
    } else {
        String::new()
    }
}

fn resolved_braces(link: &str) -> String {
    PlaceholderResolver::resolve(link, &crate::PlaceholderContext::default())
}

fn has_port(host: &str) -> bool {
    host.split_once(':').is_some_and(|(name, port)| {
        !name.is_empty() && !port.is_empty() && port.bytes().all(|c| c.is_ascii_digit())
    })
}

/// `host:port` looks like a scheme too.
fn has_scheme(link: &str) -> bool {
    let host = link.split(['/', '?', '#']).next().unwrap_or_default();
    // Only phone numbers follow a scheme as mere digits.
    let is_number = ["tel:", "sms:"]
        .iter()
        .any(|scheme| host.starts_with(scheme));
    if has_port(host) && !is_number {
        return false;
    }
    link.split_once(':').is_some_and(|(scheme, _)| {
        scheme.len() > 1
            && scheme.starts_with(|c: char| c.is_ascii_alphabetic())
            && scheme
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-'))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn completes_addresses() {
        for (typed, link) in [
            ("https://a.example/{Query}", "https://a.example/{Query}"),
            (" github.com/rust-lang ", "https://github.com/rust-lang"),
            ("a.example:8080/x", "https://a.example:8080/x"),
            ("localhost:3000", "http://localhost:3000"),
            ("nas:5000", "http://nas:5000"),
            ("devbox:8080/admin?a=b", "http://devbox:8080/admin?a=b"),
            ("tel:112", "tel:112"),
            ("mailto:a@b.example", "mailto:a@b.example"),
            ("ms-settings:display", "ms-settings:display"),
            ("\\\\server\\share", "\\\\server\\share"),
            ("Z:\\missing\\{Query}", "Z:\\missing\\{Query}"),
        ] {
            assert_eq!(parse(typed).as_deref(), Ok(link));
        }
    }

    #[test]
    fn rejects_what_cannot_be_opened() {
        for typed in [
            "",
            "\"\"",
            "notes",
            "two words.txt",
            "{Query}.com",
            "https://a.example/{Uuid}",
            "https://a.example/{Query|trim}",
            "Z:\\certainly\\missing",
        ] {
            assert!(parse(typed).is_err(), "{typed}");
        }
    }

    #[test]
    fn only_fixed_targets_have_an_icon() {
        assert_eq!(shown("C:\\a{{b}}"), "C:\\a{b}");
        assert_eq!(shown("C:\\{Query}"), "");
        assert_eq!(shown("mailto:a@b.example"), "");
        assert_eq!(
            shown("https://a.example/{Query}"),
            "https://a.example/{Query}"
        );
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn accepts_existing_paths_with_quotes() {
        let folder = std::env::temp_dir();
        let folder = folder.to_string_lossy();
        assert_eq!(parse(&format!("\"{folder}\"")).as_deref(), Ok(&*folder));
    }
}
