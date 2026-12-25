//! Clipboard contents in host-neutral form.

use crate::error::ApiError;
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClipboardContent {
    Text(String),
    Image(ClipboardImage),
    Files(Vec<String>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClipboardImage {
    pub png: Arc<[u8]>,
    /// The same picture, small enough to show in a preview.
    pub thumbnail: Arc<[u8]>,
    pub width: u32,
    pub height: u32,
}

pub trait ClipboardApi {
    fn set_content(&self, content: &ClipboardContent) -> Result<(), ApiError>;

    /// `None` when something other than text was copied.
    fn text(&self) -> Option<String>;

    fn set_text(&self, text: &str) -> Result<(), ApiError> {
        self.set_content(&ClipboardContent::Text(text.to_string()))
    }
}
