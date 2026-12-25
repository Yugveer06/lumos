//! What Lumos and a running plugin say to each other: one JSON document per
//! line, on the standard input and output of the plugin's process.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::io::{self, BufRead, Write};

/// The first line, before any [`Request`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Start {
    pub folder: String,
    /// Where the plugin keeps what it wants to remember.
    pub storage_file: String,
    pub permissions: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Request {
    pub id: u64,
    /// Values of the plugin's own settings.
    pub settings: Map<String, Value>,
    pub call: Call,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Call {
    /// Items of a page. Replaces a search of the same command that still runs.
    Search {
        command: String,
        query: String,
        /// Id of the chosen filter, if the command has any.
        filter: Option<String>,
    },
    /// A command without a page.
    Run { command: String },
    /// An action whose effect is [`Effect::Call`], of an item from an earlier search.
    Act {
        search: u64,
        item: usize,
        action: usize,
    },
    /// The function that the outcome of an earlier request offers.
    Next { run: u64 },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Response {
    /// The request this answers.
    pub id: u64,
    pub reply: Reply,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Reply {
    Items(Vec<Item>),
    Done(Effect),
    Told(Told),
    Failed(String),
    /// Of a command or action that goes on.
    Progress {
        text: String,
        part: Option<f32>,
    },
    /// Printed by the plugin while it worked on the request.
    Printed(String),
}

/// What came of a command or action, in words.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Told {
    pub text: String,
    pub is_failure: bool,
    /// Runs with [`Call::Next`] if its effect is [`Effect::Call`].
    pub next: Option<Action>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Item {
    /// What it is recognized by in another search.
    pub id: Option<String>,
    pub title: String,
    pub subtitle: String,
    pub kind: String,
    pub icon: Option<String>,
    pub section: Option<String>,
    /// Longer text for the side pane.
    pub text: Option<String>,
    pub facts: Vec<Fact>,
    pub actions: Vec<Action>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fact {
    pub label: String,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Action {
    pub title: String,
    pub shortcut: Option<String>,
    /// A question to answer before it runs.
    pub confirm: Option<String>,
    pub effect: Effect,
}

/// What Lumos does for the plugin.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Effect {
    Close,
    /// Keep the page open and search again.
    Reload,
    OpenUrl(String),
    Copy(String),
    Paste(String),
    /// Show a file or folder in the file manager.
    Reveal(String),
    Launch {
        program: String,
        arguments: Vec<String>,
    },
    /// Ask the plugin what to do, with [`Call::Act`] or [`Call::Next`].
    Call,
}

pub fn write_line(out: &mut impl Write, message: &impl Serialize) -> io::Result<()> {
    let mut line = serde_json::to_vec(message)?;
    line.push(b'\n');
    out.write_all(&line)?;
    out.flush()
}

/// `None` once the other side is gone.
pub fn read_line<T: for<'a> Deserialize<'a>>(input: &mut impl BufRead) -> io::Result<Option<T>> {
    let mut line = String::new();
    if input.read_line(&mut line)? == 0 {
        return Ok(None);
    }
    Ok(Some(serde_json::from_str(&line)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_survive_the_trip() {
        let request = Request {
            id: 7,
            settings: Map::new(),
            call: Call::Search {
                command: "search".into(),
                query: "two\nlines \u{1F525}".into(),
                filter: Some("new".into()),
            },
        };
        let mut wire = Vec::new();
        write_line(&mut wire, &request).unwrap();
        write_line(&mut wire, &request).unwrap();
        assert_eq!(String::from_utf8(wire.clone()).unwrap().lines().count(), 2);
        let mut input = wire.as_slice();
        assert_eq!(read_line(&mut input).unwrap(), Some(request.clone()));
        assert_eq!(read_line(&mut input).unwrap(), Some(request));
        assert_eq!(read_line::<Request>(&mut input).unwrap(), None);
    }
}
