use std::path::PathBuf;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum CkError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("invalid binary format ({context}): {detail}")]
    InvalidFormat {
        context: &'static str,
        detail: String,
    },

    #[error("integrity verification failed: {0}")]
    Integrity(String),

    #[error("unsupported format or feature: {0}")]
    Unsupported(String),

    #[error("path traversal or invalid path rejected: {0}")]
    InvalidPath(PathBuf),

    #[error("resource not found: {0}")]
    NotFound(String),

    #[error("external tool '{tool}' failed (exit={code:?}): {detail}")]
    ExternalTool {
        tool: String,
        code: Option<i32>,
        detail: String,
    },

    #[error("operation canceled by user")]
    Canceled,

    #[error("invalid argument: {0}")]
    InvalidArgument(String),

    #[error("serialization error: {0}")]
    Serde(#[from] serde_json::Error),

    #[error("{0}")]
    Other(String),
}

pub type CkResult<T> = Result<T, CkError>;

impl CkError {
    pub fn invalid_format(context: &'static str, detail: impl Into<String>) -> Self {
        Self::InvalidFormat {
            context,
            detail: detail.into(),
        }
    }
}
