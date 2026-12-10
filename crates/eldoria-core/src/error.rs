//! Error type shared by core operations.

/// Errors produced by `eldoria-core`.
#[derive(Debug, thiserror::Error)]
pub enum CoreError {
    #[error("unknown block id {0}")]
    UnknownBlock(u16),
    #[error("unknown item id {0}")]
    UnknownItem(u16),
    #[error("position out of world bounds: y={0}")]
    OutOfBounds(i32),
}
