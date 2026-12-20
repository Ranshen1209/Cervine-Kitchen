use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LogLevel {
    Debug,
    Info,
    Warn,
    Error,
}

#[derive(Debug, Clone, Default)]
pub struct CancelToken {
    canceled: Arc<AtomicBool>,
}

impl CancelToken {
    pub fn new() -> Self {
        Self {
            canceled: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn cancel(&self) {
        self.canceled.store(true, Ordering::SeqCst);
    }

    pub fn is_canceled(&self) -> bool {
        self.canceled.load(Ordering::SeqCst)
    }

    pub fn check(&self) -> crate::CkResult<()> {
        if self.is_canceled() {
            Err(crate::CkError::Canceled)
        } else {
            Ok(())
        }
    }
}

pub trait ProgressSink: Send + Sync {
    fn log(&self, level: LogLevel, message: &str);
    fn progress(&self, percent: Option<f32>, message: &str);
    fn cancel_token(&self) -> &CancelToken;

    fn info(&self, message: &str) {
        self.log(LogLevel::Info, message);
    }

    fn warn(&self, message: &str) {
        self.log(LogLevel::Warn, message);
    }

    fn error(&self, message: &str) {
        self.log(LogLevel::Error, message);
    }

    fn check_canceled(&self) -> crate::CkResult<()> {
        self.cancel_token().check()
    }
}

#[derive(Debug, Default)]
pub struct NoopSink {
    token: CancelToken,
}

impl NoopSink {
    pub fn new() -> Self {
        Self {
            token: CancelToken::new(),
        }
    }

    pub fn with_token(token: CancelToken) -> Self {
        Self { token }
    }
}

impl ProgressSink for NoopSink {
    fn log(&self, _level: LogLevel, _message: &str) {}
    fn progress(&self, _percent: Option<f32>, _message: &str) {}
    fn cancel_token(&self) -> &CancelToken {
        &self.token
    }
}
