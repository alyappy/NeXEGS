use thiserror::Error;

#[derive(Debug, Error)]
pub enum AssetError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("Invalid PAC archive ({0}): {1}")]
    InvalidPac(String, String),
    #[error("Decompression failed ({0}): {1}")]
    Decompress(String, String),
    #[error("Invalid binary format ({0}): {1}")]
    InvalidFormat(String, String),
    #[error("Asset not found: {0}")]
    NotFound(String),
}

pub type Result<T> = std::result::Result<T, AssetError>;
