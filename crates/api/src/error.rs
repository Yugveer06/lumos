#[derive(Debug, thiserror::Error)]
pub enum ApiError {
    #[error("item not found: {0}")]
    ItemNotFound(String),
    #[error("platform error: {0}")]
    Platform(String),
    /// What a plugin or its script said.
    #[error("{0}")]
    Plugin(String),
}
