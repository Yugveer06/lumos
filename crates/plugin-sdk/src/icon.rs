//! Icon re-exports for plugin authors. Types live in `api::icon` (single
//! source of truth, `wasm32-wasip1`-compatible); this module re-exports
//! them so plugin crates only depend on `plugin-sdk`.

pub use api::icon::{Icon, IconSource, ImageFormat};
