//! What the user lets a plugin do, as written in its `plugin.toml`.

use std::path::{Component, Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
enum Permission {
    /// A host name; `*.` in front stands for everything below it.
    Network(String),
    /// Paths, in which `*` stands for anything.
    Read(String),
    See,
    Run(String),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Permissions(Vec<Permission>);

impl Permissions {
    pub fn parse(names: &[String]) -> Result<Self, String> {
        let parsed: Result<_, String> = names.iter().map(|name| parse_one(name)).collect();
        parsed.map(Self)
    }

    /// One sentence for each, for the user to decide on.
    #[must_use]
    pub fn descriptions(&self) -> Vec<String> {
        let describe = |permission: &Permission| match permission {
            Permission::Network(host) if host == "*" => "Connect to any website".to_string(),
            Permission::Network(host) => match host.strip_prefix("*.") {
                Some(domain) => format!("Connect to {domain} and everything below it"),
                None => format!("Connect to {host}"),
            },
            Permission::Read(path) if is_everything(path) => "Read all your files".to_string(),
            Permission::Read(path) => format!("Read {}", described(path)),
            Permission::See => "See which files and folders exist".to_string(),
            Permission::Run(path) if is_everything(path) => "Start any program".to_string(),
            Permission::Run(path) => format!("Start {}", described(path)),
        };
        self.0.iter().map(describe).collect()
    }

    #[must_use]
    pub fn allows_host(&self, host: &str) -> bool {
        let host = host.to_ascii_lowercase();
        self.0.iter().any(|permission| match permission {
            Permission::Network(allowed) => {
                allowed == "*"
                    || *allowed == host
                    || allowed
                        .strip_prefix('*')
                        .is_some_and(|domain| host.ends_with(domain))
            }
            _ => false,
        })
    }

    /// The path to read, if that is allowed.
    pub fn readable(&self, path: &str) -> Result<PathBuf, String> {
        let full = full_path(path)?;
        let is_allowed = self.0.iter().any(|permission| {
            matches!(permission, Permission::Read(pattern) if matches_path(pattern, &full))
        });
        if is_allowed {
            Ok(full)
        } else {
            Err(missing(&format!("files.read:{path}")))
        }
    }

    pub fn visible(&self, path: &str) -> Result<PathBuf, String> {
        if self.0.contains(&Permission::See) {
            full_path(path)
        } else {
            self.readable(path).map_err(|_| missing("files.see"))
        }
    }

    pub fn runnable(&self, program: &str) -> Result<PathBuf, String> {
        let full = full_path(program)?;
        let is_allowed = self.0.iter().any(|permission| {
            matches!(permission, Permission::Run(pattern) if matches_path(pattern, &full))
        });
        if is_allowed {
            Ok(full)
        } else {
            Err(missing(&format!("run:{program}")))
        }
    }
}

pub fn missing(permission: &str) -> String {
    format!("this needs the permission \"{permission}\" in plugin.toml")
}

fn parse_one(name: &str) -> Result<Permission, String> {
    let unknown = || format!("unknown permission \"{name}\"");
    if name == "files.see" {
        return Ok(Permission::See);
    }
    let (kind, target) = name.split_once(':').ok_or_else(unknown)?;
    if target.trim().is_empty() {
        return Err(format!("\"{name}\" does not say what for"));
    }
    match kind {
        "network" if is_host_pattern(target) => {
            Ok(Permission::Network(target.to_ascii_lowercase()))
        }
        "network" => Err(format!(
            "\"{name}\" must name a host, such as example.com or *.example.com"
        )),
        "files.read" => Ok(Permission::Read(with_folders(target)?)),
        "run" => Ok(Permission::Run(with_folders(target)?)),
        _ => Err(unknown()),
    }
}

fn is_host_pattern(target: &str) -> bool {
    let host = target.strip_prefix("*.").unwrap_or(target);
    let is_plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-');
    target == "*" || (host.starts_with(|c: char| c != '.') && host.chars().all(is_plain))
}

fn is_everything(pattern: &str) -> bool {
    pattern.trim_matches(['*', '\\']).is_empty()
}

/// Folders that are somewhere else for every user, by the name plugins use.
#[must_use]
pub fn known_folders() -> Vec<(&'static str, String)> {
    [
        ("home", "USERPROFILE"),
        ("localAppData", "LOCALAPPDATA"),
        ("appData", "APPDATA"),
        ("programFiles", "ProgramFiles"),
        ("windows", "SystemRoot"),
    ]
    .into_iter()
    .filter_map(|(name, variable)| Some((name, std::env::var(variable).ok()?)))
    .collect()
}

/// A pattern as someone would say it, without what is the same for all of the
/// user's files.
fn described(pattern: &str) -> String {
    let home = known_folders()
        .into_iter()
        .find_map(|(name, folder)| (name == "home").then_some(folder))
        .unwrap_or_default();
    let below_home = pattern
        .strip_prefix(&home)
        .and_then(|rest| rest.strip_prefix('\\'))
        .filter(|rest| !home.is_empty() && !is_everything(rest));
    let path = below_home.unwrap_or(pattern).trim_end_matches('\\');
    match path.strip_prefix("*\\") {
        Some(rest) => format!("{rest} in any folder"),
        None => path.to_string(),
    }
}

fn with_folders(pattern: &str) -> Result<String, String> {
    let mut path = pattern.replace('/', "\\");
    for (name, folder) in known_folders() {
        path = path.replace(&format!("{{{name}}}"), &folder);
    }
    if path.contains('{') {
        return Err(format!("\"{pattern}\" names an unknown folder"));
    }
    Ok(path)
}

/// Without a way to leave an allowed folder again.
pub fn full_path(path: &str) -> Result<PathBuf, String> {
    let path = PathBuf::from(path.replace('/', "\\"));
    let is_plain = path
        .components()
        .all(|part| !matches!(part, Component::ParentDir | Component::CurDir));
    // Only drive letters: other prefixes reach devices and network shares.
    let starts_at_drive = matches!(
        path.components().next(),
        Some(Component::Prefix(prefix)) if matches!(prefix.kind(), std::path::Prefix::Disk(_))
    );
    if is_plain && starts_at_drive && path.is_absolute() {
        Ok(path)
    } else {
        Err(format!("{} is not a full path", path.display()))
    }
}

fn matches_path(pattern: &str, path: &Path) -> bool {
    let path = path.to_string_lossy().to_lowercase();
    let mut pattern = pattern.to_lowercase();
    // A folder stands for everything in it.
    if pattern.ends_with('\\') {
        pattern.push('*');
    }
    matches_pattern(&pattern, &path)
}

fn matches_pattern(pattern: &str, text: &str) -> bool {
    let mut parts = pattern.split('*');
    let first = parts.next().unwrap_or_default();
    let Some(mut rest) = text.strip_prefix(first) else {
        return false;
    };
    let mut parts: Vec<&str> = parts.collect();
    let Some(last) = parts.pop() else {
        return rest.is_empty();
    };
    for part in parts {
        let Some(found) = rest.find(part) else {
            return false;
        };
        rest = &rest[found + part.len()..];
    }
    rest.ends_with(last)
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    fn permissions(names: &[&str]) -> Permissions {
        let names: Vec<String> = names.iter().map(ToString::to_string).collect();
        Permissions::parse(&names).unwrap()
    }

    #[test]
    fn hosts_are_matched_whole() {
        let allowed = permissions(&["network:api.github.com", "network:*.example.org"]);
        for host in ["api.github.com", "API.GitHub.com", "a.b.example.org"] {
            assert!(allowed.allows_host(host), "{host}");
        }
        for host in [
            "github.com",
            "api.github.com.evil.net",
            "notexample.org",
            "example.org",
            "",
        ] {
            assert!(!allowed.allows_host(host), "{host}");
        }
        assert!(permissions(&["network:*"]).allows_host("any.where"));
        assert!(!Permissions::default().allows_host("api.github.com"));
        for name in ["*example.org", "*.", "a.*", "https://a.org", "a.org:80"] {
            let name = format!("network:{name}");
            assert!(
                Permissions::parse(std::slice::from_ref(&name)).is_err(),
                "{name}"
            );
        }
    }

    #[test]
    fn paths_cannot_leave_what_is_allowed() {
        let allowed = permissions(&["files.read:C:/Data/", "files.read:*/.git/HEAD"]);
        for path in [
            "C:\\Data\\a.txt",
            "c:/data/deep/b.txt",
            "D:\\code\\x\\.git\\HEAD",
        ] {
            assert!(allowed.readable(path).is_ok(), "{path}");
        }
        for path in [
            "C:\\Database\\a.txt",
            "C:\\Data\\..\\secret.txt",
            "C:\\other.txt",
            "D:\\code\\x\\.git\\config",
            "Data\\a.txt",
            "\\\\server\\share\\.git\\HEAD",
            "\\\\?\\C:\\Data\\a.txt",
        ] {
            assert!(allowed.readable(path).is_err(), "{path}");
        }
        assert!(allowed.visible("C:\\Data\\a.txt").is_ok());
        assert!(allowed.visible("C:\\other.txt").is_err());
        assert!(permissions(&["files.see"]).visible("C:\\other.txt").is_ok());
        assert!(allowed.runnable("C:\\Data\\a.exe").is_err());

        let folders = permissions(&["files.read:*/.git/", "files.read:C:/App*/"]);
        for path in ["D:\\x\\.git\\refs\\a", "C:\\App 2\\a.txt"] {
            assert!(folders.readable(path).is_ok(), "{path}");
        }
        for path in ["D:\\x\\.gitignore", "D:\\x\\.git", "C:\\Apps.txt"] {
            assert!(folders.readable(path).is_err(), "{path}");
        }
    }

    #[test]
    fn folders_are_filled_in_and_mistakes_are_named() {
        let local = std::env::var("LOCALAPPDATA").unwrap();
        let allowed = permissions(&["run:{localAppData}/Zed/*.exe"]);
        assert!(
            allowed
                .runnable(&format!("{local}\\Zed\\bin\\zed.exe"))
                .is_ok()
        );
        assert_eq!(allowed.descriptions(), ["Start AppData\\Local\\Zed\\*.exe"]);
        assert_eq!(
            permissions(&["files.read:*/.git/HEAD", "files.read:{home}/Notes/"]).descriptions(),
            ["Read .git\\HEAD in any folder", "Read Notes"]
        );
        let home = std::env::var("USERPROFILE").unwrap();
        for (name, description) in [
            ("files.read:{home}/", format!("Read {home}")),
            ("run:{home}/*", format!("Start {home}\\*")),
            ("files.read:*/", "Read all your files".to_string()),
            ("run:*", "Start any program".to_string()),
        ] {
            assert_eq!(permissions(&[name]).descriptions(), [description]);
        }
        for name in ["everything", "network:", "files.write:C:/", "run:{nope}/a"] {
            assert!(Permissions::parse(&[name.to_string()]).is_err(), "{name}");
        }
    }
}
