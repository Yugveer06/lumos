//! Auto-update client: polls update index, downloads releases,
//! and hands off to the platform updater on restart (Zed-style design).

/// GitHub repository (owner/name) that publishes Lumos releases.
pub const REPOSITORY: &str = "Yugveer06/lumos";

pub mod channel;
pub mod checker;
pub mod error;
pub mod github;
pub mod http;

pub use channel::Channel;
pub use checker::{UpdateChecker, newer_stage};
pub use error::UpdaterError;
