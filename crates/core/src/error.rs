#[derive(Debug, thiserror::Error)]
pub enum CoreError {
    #[error("item not found: {0}")]
    ItemNotFound(String),
    #[error("provider error: {0}")]
    Provider(String),
}
