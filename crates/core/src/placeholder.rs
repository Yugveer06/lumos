//! Placeholder substitution for web searches, quicklinks, snippets.
//! Single resolver per `docs/plugin-system.md §9`.

use jiff::ZonedDateTime;
use std::collections::hash_map::RandomState;
use std::fmt::Write as _;
use std::hash::{BuildHasher as _, Hasher as _};

const TEXT_NAMES: [&str; 6] = ["clipboard", "date", "time", "datetime", "uuid", "argument"];
const TRANSFORMS: [&str; 4] = ["uppercase", "lowercase", "trim", "percent-encode"];

/// What happens to braces that hold no placeholder.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Braces {
    /// `{{` stands for one brace, and unknown names vanish.
    Escaped,
    Verbatim,
}

/// Context whose fields fill `{Token}` placeholders.
#[derive(Debug, Clone, Default)]
pub struct PlaceholderContext {
    pub query: Option<String>,
    pub clipboard: Option<String>,
    pub date: Option<String>,
    pub time: Option<String>,
    pub datetime: Option<String>,
    pub uuid: Option<String>,
    pub arguments: Vec<String>,
}

/// Shared resolver for `{Query}`, `{Clipboard}`, `{Date}`, `{Time}`, `{UUID}`,
/// `{Argument}` and pipe-chained transforms.
pub struct PlaceholderResolver;

impl PlaceholderResolver {
    /// Resolve `template` by substituting every `{...}` token using `ctx`.
    ///
    /// Token names are ASCII case-insensitive (`{Query}` ≡ `{query}`); values
    /// keep their original case. Unknown tokens resolve to empty.
    ///
    /// Supported tokens (context-dependent):
    /// - `{Query}` — `ctx.query`
    /// - `{Clipboard}` — `ctx.clipboard`
    /// - `{Date}` — `ctx.date` or current date fallback
    /// - `{Time}` — `ctx.time`
    /// - `{Datetime}` — `ctx.datetime`
    /// - `{UUID}` — `ctx.uuid` or a new random one
    /// - `{Argument}` / `{Argument:0}` — `ctx.arguments[0]` (or empty)
    ///
    /// Transform modifiers (piped after `|`) apply to snippet contexts:
    /// `uppercase`, `lowercase`, `trim`, `percent-encode`. Chained left to right.
    #[must_use]
    pub fn resolve(template: &str, ctx: &PlaceholderContext) -> String {
        Self::substitute(template, Braces::Escaped, |token| {
            Some(Self::resolve_token(token, ctx))
        })
    }

    /// Like [`Self::resolve`], but keeps `{{`, `}}` and braces around anything
    /// else as they are, because texts can contain code.
    #[must_use]
    pub fn resolve_text(text: &str, ctx: &PlaceholderContext) -> String {
        Self::substitute(text, Braces::Verbatim, |token| {
            let mut parts = token.split('|').map(|part| part.trim().to_lowercase());
            let is_known = parts
                .next()
                .is_some_and(|name| TEXT_NAMES.contains(&name.as_str()))
                && parts.all(|transform| TRANSFORMS.contains(&transform.as_str()));
            is_known.then(|| Self::resolve_token(token, ctx))
        })
    }

    /// What stands between each pair of braces, in lower case.
    #[must_use]
    pub fn tokens(template: &str) -> Vec<String> {
        let mut tokens = Vec::new();
        Self::substitute(template, Braces::Escaped, |token| {
            tokens.push(token.trim().to_lowercase());
            None
        });
        tokens
    }

    fn substitute(
        template: &str,
        braces: Braces,
        mut resolve: impl FnMut(&str) -> Option<String>,
    ) -> String {
        let mut out = String::with_capacity(template.len());
        let mut chars = template.chars().peekable();
        while let Some(ch) = chars.next() {
            if ch == '{' {
                if chars.peek() == Some(&'{') {
                    chars.next();
                    out.push_str(if braces == Braces::Escaped { "{" } else { "{{" });
                    continue;
                }
                let mut token = String::new();
                let mut closed = false;
                while let Some(&c) = chars.peek() {
                    if c == '}' {
                        chars.next();
                        closed = true;
                        break;
                    }
                    if c == '{' {
                        // Encountered a new `{` before closing the previous one.
                        // Break to emit the unclosed segment and start a new token.
                        break;
                    }
                    token.push(c);
                    chars.next();
                }
                if closed {
                    match resolve(&token) {
                        Some(value) => out.push_str(&value),
                        None => {
                            let _ = write!(out, "{{{token}}}");
                        }
                    }
                } else {
                    out.push('{');
                    out.push_str(&token);
                }
            } else if ch == '}' && chars.peek() == Some(&'}') {
                chars.next();
                out.push_str(if braces == Braces::Escaped { "}" } else { "}}" });
            } else {
                out.push(ch);
            }
        }
        out
    }

    fn resolve_token(raw: &str, ctx: &PlaceholderContext) -> String {
        let mut parts = raw.split('|').map(str::trim);
        let base = parts.next().unwrap_or("");
        let mut value = Self::resolve_base(base, ctx);

        for t in parts {
            value = match t.to_ascii_lowercase().as_str() {
                "uppercase" => value.to_uppercase(),
                "lowercase" => value.to_lowercase(),
                "trim" => value.trim().to_string(),
                "percent-encode" => Self::percent_encode(&value),
                _ => value,
            };
        }
        value
    }

    fn resolve_base(base: &str, ctx: &PlaceholderContext) -> String {
        let trimmed = base.trim();
        let lower = trimmed.to_ascii_lowercase();

        if lower == "argument" {
            return ctx.arguments.first().cloned().unwrap_or_default();
        }
        if let Some(rest) = lower.strip_prefix("argument:") {
            if let Ok(idx) = rest.trim().parse::<usize>() {
                return ctx.arguments.get(idx).cloned().unwrap_or_default();
            }
            return String::new();
        }
        if let Some(rest) = lower.strip_prefix("argument :") {
            if let Ok(idx) = rest.trim().parse::<usize>() {
                return ctx.arguments.get(idx).cloned().unwrap_or_default();
            }
            return String::new();
        }

        match lower.as_str() {
            "query" => ctx.query.clone().unwrap_or_default(),
            "clipboard" => ctx.clipboard.clone().unwrap_or_default(),
            "date" => ctx.date.clone().unwrap_or_else(|| Self::now("%Y-%m-%d")),
            "time" => ctx.time.clone().unwrap_or_else(|| Self::now("%H:%M:%S")),
            "datetime" => ctx
                .datetime
                .clone()
                .unwrap_or_else(|| Self::now("%Y-%m-%dT%H:%M:%S")),
            "uuid" => ctx.uuid.clone().unwrap_or_else(Self::generate_uuid),
            _ => String::new(),
        }
    }

    fn now(format: &str) -> String {
        ZonedDateTime::now().strftime(format).to_string()
    }

    fn generate_uuid() -> String {
        // Each `RandomState` has its own random keys.
        let random = || u128::from(RandomState::new().build_hasher().finish());
        let bits = random() << 64 | random();
        let version_4 = bits & !(0xF << 76) | 4 << 76;
        let uuid = version_4 & !(0b11 << 62) | 0b10 << 62;
        let hex = format!("{uuid:032x}");
        format!(
            "{}-{}-{}-{}-{}",
            &hex[0..8],
            &hex[8..12],
            &hex[12..16],
            &hex[16..20],
            &hex[20..32]
        )
    }

    pub(crate) fn percent_encode(input: &str) -> String {
        let mut out = String::with_capacity(input.len() * 3);
        for b in input.bytes() {
            let c = b as char;
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '~') {
                out.push(c);
            } else {
                out.push('%');
                let _ = write!(out, "{b:02X}");
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_query() {
        let ctx = PlaceholderContext {
            query: Some("rust ownership".into()),
            ..Default::default()
        };
        assert_eq!(
            PlaceholderResolver::resolve("https://google.com/search?q={Query}", &ctx),
            "https://google.com/search?q=rust ownership"
        );
        // Case-insensitive token
        assert_eq!(
            PlaceholderResolver::resolve("https://google.com/search?q={query}", &ctx),
            "https://google.com/search?q=rust ownership"
        );
    }

    #[test]
    fn brace_recovery_and_escaping() {
        let ctx = PlaceholderContext {
            query: Some("val".into()),
            ..Default::default()
        };
        // Escaped braces
        assert_eq!(
            PlaceholderResolver::resolve("{{escaped}} and {query}", &ctx),
            "{escaped} and val"
        );
        // Unclosed brace before valid token
        assert_eq!(
            PlaceholderResolver::resolve("{ unclosed {query}", &ctx),
            "{ unclosed val"
        );
    }

    #[test]
    fn lists_tokens() {
        assert_eq!(
            PlaceholderResolver::tokens("{{a}} {Query} { b { Date | trim } {c"),
            ["query", "date | trim"]
        );
    }

    #[test]
    fn text_keeps_braces_that_hold_no_placeholder() {
        let ctx = PlaceholderContext {
            date: Some("today".into()),
            ..Default::default()
        };
        for (text, resolved) in [
            ("fn a() { b(); }", "fn a() { b(); }"),
            ("{{ name }} {{Date}}", "{{ name }} {{Date}}"),
            ("{Date|shout} {Query} {} {", "{Date|shout} {Query} {} {"),
            ("{ x: { y: {date | UPPERCASE} } }", "{ x: { y: TODAY } }"),
        ] {
            assert_eq!(PlaceholderResolver::resolve_text(text, &ctx), resolved);
        }
    }

    #[test]
    fn uuids_are_random_and_say_so() {
        let context = PlaceholderContext::default();
        let uuid = || PlaceholderResolver::resolve("{UUID}", &context);
        let (one, other) = (uuid(), uuid());
        for uuid in [&one, &other] {
            let lengths: Vec<_> = uuid.split('-').map(str::len).collect();
            assert_eq!(lengths, [8, 4, 4, 4, 12], "{uuid}");
            assert!(uuid[14..].starts_with('4'), "{uuid}");
            assert!(uuid[19..].starts_with(['8', '9', 'a', 'b']), "{uuid}");
        }
        assert_ne!(one[..8], other[..8]);
    }

    #[test]
    fn percent_encode_transform() {
        let ctx = PlaceholderContext {
            query: Some("hello world".into()),
            clipboard: Some("  hello  ".into()),
            ..Default::default()
        };
        assert_eq!(
            PlaceholderResolver::resolve("{Query|percent-encode}", &ctx),
            "hello%20world"
        );
        assert_eq!(
            PlaceholderResolver::resolve("{Clipboard|trim|uppercase}", &ctx),
            "HELLO"
        );
    }

    #[test]
    fn argument_index() {
        let ctx = PlaceholderContext {
            arguments: vec!["first".into(), "second".into()],
            ..Default::default()
        };
        assert_eq!(
            PlaceholderResolver::resolve("{Argument} {argument:1}", &ctx),
            "first second"
        );
    }

    #[test]
    fn unknown_token_empty() {
        let ctx = PlaceholderContext::default();
        assert_eq!(PlaceholderResolver::resolve("a {Unknown} b", &ctx), "a  b");
    }

    #[test]
    fn date_token_is_iso() {
        let ctx = PlaceholderContext::default();
        let resolved = PlaceholderResolver::resolve("{Date}", &ctx);
        assert!(
            resolved.len() == 10
                && resolved.as_bytes()[4] == b'-'
                && resolved.as_bytes()[7] == b'-',
            "expected YYYY-MM-DD, got '{resolved}'"
        );
        assert!(!resolved.starts_with('0'), "year must be 4 digits");
    }
}
