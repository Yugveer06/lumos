//! Plugin SDK: icon system and type re-exports for Lumos plugins.

pub mod icon;

// Re-export core API types so plugin authors only need one dependency.
pub use api::{AppInfo, ApplicationsApi, Command, CommandProvider};
