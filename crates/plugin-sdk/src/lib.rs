//! Plugin SDK: ergonomic wrappers and re-exports for Lumos plugins.
//! Wasm-compatible (`wasm32-wasip1`).

pub mod icon;

// Re-export core API types so plugin authors only need one dependency.
pub use api::{
    ActionTarget, ApiError, AppInfo, ApplicationsApi, Capability, Command, CommandAccessory,
    CommandManifest, CommandMode, CommandProvider, FileInfo, FileSearchApi, FormField, Icon,
    IconSource, ImageFormat, KeyModifier, KeyboardShortcut, LauncherSystemApi, MetadataItem,
    PluginManifest, PluginSource, SelectOption, SettingsField, SettingsFieldType, SettingsSchema,
    ToolManifest, ViewDescriptor, WidgetAction, WidgetDescriptor, WidgetLayout, WidgetManifest,
    WidgetMode, WidgetProvider,
};
