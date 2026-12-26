//! What a `ListView` page can show and do beyond its rows.

use crate::navigation::{FormField, MetadataItem};
use std::sync::Arc;

/// The first action of an item runs on Enter.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PageAction {
    pub id: String,
    pub title: String,
    /// Key names separated by spaces, such as `Ctrl Shift X`.
    pub shortcut: String,
    /// A question to answer before it runs.
    pub confirm: Option<String>,
}

/// What the host does after an action ran.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AfterAction {
    Close,
    /// Close, then paste the clipboard into the program that had focus.
    Paste,
    /// Close, then paste this text and leave the clipboard as it was.
    PasteText(String),
    /// Keep the page open and reload it.
    Reload,
    /// Open the form of the item.
    Edit,
    /// Open an empty form.
    Create,
    /// Go back to the root search with this text.
    Search(String),
    /// Change nothing.
    Stay,
    /// Change nothing yet. The rest arrives as [`RunNews`] of this run.
    Wait(u64),
    Say(Outcome),
}

/// What came of an action, in words.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Outcome {
    pub text: String,
    pub is_failure: bool,
    pub next: Option<NextAction>,
}

/// What can be done after an action, which `run_next` does.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NextAction {
    pub title: String,
    /// A question to answer before it runs.
    pub confirm: Option<String>,
}

/// How far an action has come.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Progress {
    /// What it is doing; may be empty.
    pub text: String,
    /// From 0 to 1, if that is known.
    pub part: Option<f32>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum RunNews {
    Progress(Progress),
    Ended(AfterAction),
}

/// Whether a page shows all there is to show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PageStatus {
    Ready,
    Loading,
    Failed(String),
}

/// A page of inputs. Submitting it creates an item or changes an existing one.
#[derive(Debug, Clone)]
pub struct Form {
    pub title: String,
    pub submit_title: String,
    pub fields: Vec<FormField>,
}

/// Why a form was not accepted, shown at the field to correct.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormError {
    pub field_id: String,
    pub message: String,
}

#[derive(Debug, Clone)]
pub struct ItemDetail {
    pub preview: Preview,
    pub metadata: Vec<MetadataItem>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Preview {
    /// The icon of the item.
    Icon,
    Text(String),
    Png(Arc<[u8]>),
    /// `0xRRGGBB`
    Color(u32),
}
