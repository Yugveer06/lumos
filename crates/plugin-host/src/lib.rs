//! Plugins written by others: each runs its script in a process of its own.

mod engine;
mod http;
mod items;
mod outside;
mod permissions;
mod plugin;
mod process;
mod speed;
mod sqlite;
mod worker;

pub use permissions::Permissions;
pub use plugin::{HostActions, ScriptPlugin};
pub use worker::run as run_worker;

/// Starts Lumos as the process of a plugin instead.
pub const WORKER_ARGUMENT: &str = "--plugin-worker";
