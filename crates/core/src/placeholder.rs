//! Placeholder substitution for web searches, quicklinks, snippets.
//! Single resolver per `docs/plugin-system.md §9`.

use std::fmt::Write as _;
use std::time::{SystemTime, UNIX_EPOCH};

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
/// `{Argument}`, `{Calculator: expr}` and pipe-chained transforms.
pub struct PlaceholderResolver;

impl PlaceholderResolver {
    /// Resolve `template` by substituting every `{...}` token using `ctx`.
    ///
    /// Supported tokens (context-dependent):
    /// - `{Query}` — `ctx.query`
    /// - `{Clipboard}` — `ctx.clipboard`
    /// - `{Date}` — `ctx.date` or current date fallback
    /// - `{Time}` — `ctx.time`
    /// - `{Datetime}` — `ctx.datetime`
    /// - `{UUID}` — `ctx.uuid` or generated pseudo-UUID
    /// - `{Argument}` / `{Argument:0}` — `ctx.arguments[0]` (or empty)
    /// - `{Calculator: expr}` — left empty (Phase 5 calculator dependency)
    ///
    /// Transform modifiers (piped after `|`) apply to snippet contexts:
    /// `uppercase`, `lowercase`, `trim`, `percent-encode`. Chained left to right.
    #[must_use]
    pub fn resolve(template: &str, ctx: &PlaceholderContext) -> String {
        let mut out = String::with_capacity(template.len());
        let mut chars = template.chars().peekable();
        while let Some(ch) = chars.next() {
            if ch == '{' {
                let mut token = String::new();
                let mut closed = false;
                for c in chars.by_ref() {
                    if c == '}' {
                        closed = true;
                        break;
                    }
                    token.push(c);
                }
                if closed {
                    out.push_str(&Self::resolve_token(&token, ctx));
                } else {
                    // Unclosed brace — emit literally.
                    out.push('{');
                    out.push_str(&token);
                }
            } else {
                out.push(ch);
            }
        }
        out
    }

    fn resolve_token(raw: &str, ctx: &PlaceholderContext) -> String {
        // Split on `|` for transforms: first segment is the base token,
        // remaining segments are transform names.
        let mut parts = raw.split('|').map(str::trim);
        let base = parts.next().unwrap_or("").trim();
        let transforms: Vec<&str> = parts.collect();

        let mut value = Self::resolve_base(base, ctx);

        for t in transforms {
            value = match t.to_ascii_lowercase().as_str() {
                "uppercase" => value.to_uppercase(),
                "lowercase" => value.to_lowercase(),
                "trim" => value.trim().to_string(),
                "percent-encode" | "percent_encode" | "url-encode" | "url_encode" => {
                    Self::percent_encode(&value)
                }
                _ => value,
            };
        }
        value
    }

    fn resolve_base(base: &str, ctx: &PlaceholderContext) -> String {
        // Handle `Calculator: expr` — not yet implemented, return empty.
        if base.starts_with("Calculator:") || base.starts_with("Calculator :") {
            return String::new();
        }

        // Handle `Argument` with optional index.
        if base == "Argument" {
            return ctx.arguments.first().cloned().unwrap_or_default();
        }
        if let Some(rest) = base.strip_prefix("Argument:") {
            if let Ok(idx) = rest.trim().parse::<usize>() {
                return ctx.arguments.get(idx).cloned().unwrap_or_default();
            }
            return String::new();
        }
        if let Some(rest) = base.strip_prefix("Argument :") {
            if let Ok(idx) = rest.trim().parse::<usize>() {
                return ctx.arguments.get(idx).cloned().unwrap_or_default();
            }
            return String::new();
        }

        match base {
            "Query" => ctx.query.clone().unwrap_or_default(),
            "Clipboard" => ctx.clipboard.clone().unwrap_or_default(),
            "Date" => ctx.date.clone().unwrap_or_else(Self::current_date),
            "Time" => ctx.time.clone().unwrap_or_else(Self::current_time),
            "Datetime" | "DateTime" => ctx.datetime.clone().unwrap_or_else(Self::current_datetime),
            "UUID" | "Uuid" | "uuid" => ctx.uuid.clone().unwrap_or_else(Self::generate_uuid),
            _ => String::new(),
        }
    }

    fn current_date() -> String {
        // Fallback uses SystemTime; without `chrono` we format as seconds since epoch.
        // Caller should provide formatted date via context for real UX.
        let secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        // Simple ISO-ish placeholder: epoch days.
        let days = secs / 86_400;
        format!("{days}")
    }

    fn current_time() -> String {
        let secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let secs_of_day = secs % 86_400;
        let h = secs_of_day / 3600;
        let m = (secs_of_day % 3600) / 60;
        let s = secs_of_day % 60;
        format!("{h:02}:{m:02}:{s:02}")
    }

    fn current_datetime() -> String {
        format!("{}T{}", Self::current_date(), Self::current_time())
    }

    fn generate_uuid() -> String {
        // Pseudo-UUID from time + process id; real `uuid` crate deferred to Phase 5.
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let pid = u128::from(std::process::id());
        let mixed = nanos ^ (pid << 64) ^ (pid * 0x9E37_79B9_7F4A_7C15);
        let hex = format!("{mixed:032x}");
        format!(
            "{}-{}-{}-{}-{}",
            &hex[0..8],
            &hex[8..12],
            &hex[12..16],
            &hex[16..20],
            &hex[20..32]
        )
    }

    fn percent_encode(input: &str) -> String {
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
    }

    #[test]
    fn percent_encode_transform() {
        let ctx = PlaceholderContext {
            query: Some("hello world".into()),
            ..Default::default()
        };
        assert_eq!(
            PlaceholderResolver::resolve("{Query|percent-encode}", &ctx),
            "hello%20world"
        );
    }

    #[test]
    fn uppercase_trim() {
        let ctx = PlaceholderContext {
            clipboard: Some("  hello  ".into()),
            ..Default::default()
        };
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
            PlaceholderResolver::resolve("{Argument} {Argument:1}", &ctx),
            "first second"
        );
    }

    #[test]
    fn unknown_token_empty() {
        let ctx = PlaceholderContext::default();
        assert_eq!(PlaceholderResolver::resolve("a {Unknown} b", &ctx), "a  b");
    }
}
