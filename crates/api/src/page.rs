//! What a `ListView` page can show and do beyond its rows.

use crate::navigation::MetadataItem;
use std::sync::Arc;

/// The first action of an item runs on Enter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageAction {
    pub id: String,
    pub title: String,
    /// Key names separated by spaces, such as `Ctrl Shift X`.
    pub shortcut: String,
}

/// What the host does after an action ran.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AfterAction {
    Close,
    /// Close, then paste the clipboard into the program that had focus.
    Paste,
    /// Keep the page open and reload it.
    Reload,
}

#[derive(Debug, Clone)]
pub struct ItemDetail {
    pub preview: Preview,
    pub metadata: Vec<MetadataItem>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Preview {
    Text(String),
    Png(Arc<[u8]>),
    /// `0xRRGGBB`
    Color(u32),
}
