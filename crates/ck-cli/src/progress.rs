use ck_common::{CancelToken, LogLevel, ProgressSink};
use std::sync::Mutex;
use std::time::{Duration, Instant};

struct ProgressState {
    last_bucket: Option<i32>,
    last_message: String,
    last_emit: Option<Instant>,
}

/// Stderr-backed progress and logging sink for headless CLI operations.
pub struct CliProgressSink {
    token: CancelToken,
    quiet: bool,
    state: Mutex<ProgressState>,
}

impl CliProgressSink {
    pub fn new(token: CancelToken, quiet: bool) -> Self {
        Self {
            token,
            quiet,
            state: Mutex::new(ProgressState {
                last_bucket: None,
                last_message: String::new(),
                last_emit: None,
            }),
        }
    }
}

impl ProgressSink for CliProgressSink {
    fn log(&self, level: LogLevel, message: &str) {
        match level {
            LogLevel::Debug => {}
            LogLevel::Info => {
                if !self.quiet {
                    eprintln!("[info] {message}");
                }
            }
            LogLevel::Warn => {
                if !self.quiet {
                    eprintln!("[warn] {message}");
                }
            }
            LogLevel::Error => {
                eprintln!("[error] {message}");
            }
        }
    }

    fn progress(&self, percent: Option<f32>, message: &str) {
        if self.quiet {
            return;
        }
        let now = Instant::now();
        let mut guard = match self.state.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };

        let bucket = percent.map(|p| p.clamp(0.0, 100.0).round() as i32);
        let msg_changed = guard.last_message != message;
        let boundary = matches!(bucket, Some(0) | Some(100)) && guard.last_bucket != bucket;
        let stepped = match (bucket, guard.last_bucket) {
            (Some(curr), Some(prev)) => {
                (curr - prev).abs() >= 5
                    && guard
                        .last_emit
                        .is_none_or(|t| now.duration_since(t) >= Duration::from_millis(100))
            }
            (Some(_), None) => true,
            (None, _) => {
                msg_changed
                    || guard
                        .last_emit
                        .is_none_or(|t| now.duration_since(t) >= Duration::from_millis(250))
            }
        };

        if msg_changed || boundary || stepped {
            match percent {
                Some(pct) => eprintln!("[progress] {:5.1}% {message}", pct.clamp(0.0, 100.0)),
                None => eprintln!("[progress] {message}"),
            }
            guard.last_bucket = bucket;
            guard.last_message.clear();
            guard.last_message.push_str(message);
            guard.last_emit = Some(now);
        }
    }

    fn cancel_token(&self) -> &CancelToken {
        &self.token
    }
}
