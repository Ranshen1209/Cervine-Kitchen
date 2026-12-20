use crate::models::{JobInfo, JobStatus, KitchenEvent};
use chrono::Utc;
use ck_common::{CancelToken, CkError, CkResult, LogLevel, ProgressSink};
use parking_lot::RwLock;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;
use tokio::sync::broadcast;
use uuid::Uuid;

const EVENT_BUS_CAPACITY: usize = 512;
const MAX_JOB_HISTORY: usize = 200;

fn prune_history(jobs: &mut Vec<JobInfo>) {
    let mut overflow = jobs.len().saturating_sub(MAX_JOB_HISTORY);
    if overflow == 0 {
        return;
    }
    jobs.retain(|job| {
        if overflow > 0
            && matches!(
                job.status,
                JobStatus::Completed | JobStatus::Failed | JobStatus::Canceled
            )
        {
            overflow -= 1;
            false
        } else {
            true
        }
    });
}

/// Progress sink backed by `JobManager`'s broadcast channel and job registry.
#[derive(Clone)]
pub struct JobProgressSink {
    job_id: String,
    tx: broadcast::Sender<KitchenEvent>,
    jobs: Arc<RwLock<Vec<JobInfo>>>,
    cancel: CancelToken,
}

impl JobProgressSink {
    pub fn job_id(&self) -> &str {
        &self.job_id
    }

    /// Emits a progress event carrying optional step counters (`step` / `totalSteps`).
    pub fn step_progress(
        &self,
        percent: Option<f32>,
        message: &str,
        step: usize,
        total_steps: usize,
    ) {
        self.update_job_progress(percent, message);
        let _ = self.tx.send(KitchenEvent::JobProgress {
            job_id: self.job_id.clone(),
            percent,
            message: message.to_string(),
            step: Some(step),
            total_steps: Some(total_steps),
        });
    }

    fn update_job_progress(&self, percent: Option<f32>, message: &str) {
        let mut guard = self.jobs.write();
        if let Some(job) = guard.iter_mut().find(|j| j.job_id == self.job_id) {
            if percent.is_some() {
                job.percent = percent;
            }
            job.message = message.to_string();
        }
    }
}

impl ProgressSink for JobProgressSink {
    fn log(&self, level: LogLevel, message: &str) {
        let _ = self.tx.send(KitchenEvent::JobLog {
            job_id: Some(self.job_id.clone()),
            level,
            message: message.to_string(),
            timestamp: Utc::now().to_rfc3339(),
        });
    }

    fn progress(&self, percent: Option<f32>, message: &str) {
        self.update_job_progress(percent, message);
        let _ = self.tx.send(KitchenEvent::JobProgress {
            job_id: self.job_id.clone(),
            percent,
            message: message.to_string(),
            step: None,
            total_steps: None,
        });
    }

    fn cancel_token(&self) -> &CancelToken {
        &self.cancel
    }
}

/// Async job scheduler and broadcast event bus.
#[derive(Clone)]
pub struct JobManager {
    tx: broadcast::Sender<KitchenEvent>,
    jobs: Arc<RwLock<Vec<JobInfo>>>,
    active: Arc<RwLock<HashMap<String, CancelToken>>>,
}

impl Default for JobManager {
    fn default() -> Self {
        Self::new()
    }
}

impl JobManager {
    pub fn new() -> Self {
        let (tx, _) = broadcast::channel(EVENT_BUS_CAPACITY);
        Self {
            tx,
            jobs: Arc::new(RwLock::new(Vec::new())),
            active: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<KitchenEvent> {
        self.tx.subscribe()
    }

    pub fn list_jobs(&self) -> Vec<JobInfo> {
        let guard = self.jobs.read();
        let mut out = guard.clone();
        out.reverse();
        out
    }

    pub fn get_job(&self, id: &str) -> Option<JobInfo> {
        self.jobs.read().iter().find(|j| j.job_id == id).cloned()
    }

    pub fn cancel_job(&self, id: &str) -> bool {
        let token = self.active.read().get(id).cloned();
        if let Some(tok) = token {
            tok.cancel();
            self.emit_log(
                Some(id.to_string()),
                LogLevel::Warn,
                "Cancellation requested by user",
            );
            true
        } else {
            false
        }
    }

    pub fn emit_log(&self, job_id: Option<String>, level: LogLevel, message: impl Into<String>) {
        let _ = self.tx.send(KitchenEvent::JobLog {
            job_id,
            level,
            message: message.into(),
            timestamp: Utc::now().to_rfc3339(),
        });
    }

    pub fn emit_workspace_changed(&self, project: Option<String>) {
        let _ = self.tx.send(KitchenEvent::WorkspaceChanged { project });
    }

    /// Spawns a cancellable blocking job on Tokio's blocking thread pool, broadcasting
    /// lifecycle, progress, log, and workspace change events.
    pub fn spawn_blocking_job<F>(
        &self,
        title: impl Into<String>,
        project: Option<String>,
        f: F,
    ) -> String
    where
        F: FnOnce(&JobProgressSink) -> CkResult<()> + Send + 'static,
    {
        let job_id = Uuid::new_v4().to_string();
        let title_str = title.into();
        let started_at = Utc::now().to_rfc3339();
        let cancel = CancelToken::new();

        {
            let mut jobs = self.jobs.write();
            jobs.push(JobInfo {
                job_id: job_id.clone(),
                title: title_str.clone(),
                project: project.clone(),
                status: JobStatus::Running,
                percent: Some(0.0),
                message: "Starting...".to_string(),
                started_at: started_at.clone(),
                finished_at: None,
                duration_ms: None,
                error: None,
            });
            self.active.write().insert(job_id.clone(), cancel.clone());
            prune_history(&mut jobs);
        }

        let _ = self.tx.send(KitchenEvent::JobStarted {
            job_id: job_id.clone(),
            title: title_str,
            started_at,
        });

        let sink = JobProgressSink {
            job_id: job_id.clone(),
            tx: self.tx.clone(),
            jobs: Arc::clone(&self.jobs),
            cancel: cancel.clone(),
        };

        let tx = self.tx.clone();
        let jobs = Arc::clone(&self.jobs);
        let active = Arc::clone(&self.active);
        let jid = job_id.clone();

        tokio::task::spawn_blocking(move || {
            let started = Instant::now();
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(&sink)));
            let duration_ms = started.elapsed().as_millis() as u64;
            let finished_at = Utc::now().to_rfc3339();

            let (status, error_msg) = match outcome {
                Ok(Ok(())) => (JobStatus::Completed, None),
                Ok(Err(CkError::Canceled)) => (JobStatus::Canceled, None),
                Ok(Err(err)) => {
                    let msg = err.to_string();
                    sink.error(&msg);
                    (JobStatus::Failed, Some(msg))
                }
                Err(_) => {
                    let msg = "internal worker panic".to_string();
                    sink.error(&msg);
                    (JobStatus::Failed, Some(msg))
                }
            };

            {
                let mut guard = jobs.write();
                if let Some(job) = guard.iter_mut().find(|j| j.job_id == jid) {
                    job.status = status;
                    job.finished_at = Some(finished_at);
                    job.duration_ms = Some(duration_ms);
                    job.error = error_msg.clone();
                    match status {
                        JobStatus::Completed => {
                            job.percent = Some(100.0);
                            job.message = "Completed".to_string();
                        }
                        JobStatus::Canceled => {
                            job.message = "Canceled".to_string();
                        }
                        JobStatus::Failed => {
                            job.message = error_msg.clone().unwrap_or_else(|| "Failed".to_string());
                        }
                        JobStatus::Running => {}
                    }
                }
                active.write().remove(&jid);
                prune_history(&mut guard);
            }

            let _ = tx.send(KitchenEvent::JobFinished {
                job_id: jid,
                status,
                duration_ms,
                error: error_msg,
            });

            if project.is_some() || status == JobStatus::Completed {
                let _ = tx.send(KitchenEvent::WorkspaceChanged { project });
            }
        });

        job_id
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn history_pressure_keeps_active_job_visible_and_cancelable() {
        let manager = JobManager::new();
        let (release, wait) = std::sync::mpsc::channel();
        let id = manager.spawn_blocking_job("held", None, move |sink| {
            let _ = wait.recv();
            sink.check_canceled()
        });
        {
            let mut jobs = manager.jobs.write();
            let mut job = jobs[0].clone();
            for n in 1..=MAX_JOB_HISTORY {
                job.job_id = format!("other-{n}");
                jobs.push(job.clone());
            }
            prune_history(&mut jobs);
            assert_eq!(jobs.len(), MAX_JOB_HISTORY + 1);
            jobs[1].status = JobStatus::Failed;
            jobs[2].status = JobStatus::Completed;
            prune_history(&mut jobs);
            assert_eq!(jobs.len(), MAX_JOB_HISTORY);
            assert_eq!(jobs[1].job_id, "other-2");
        }
        assert_eq!(manager.get_job(&id).unwrap().status, JobStatus::Running);
        assert!(manager.cancel_job(&id));
        let mut events = manager.subscribe();
        release.send(()).unwrap();
        let event = tokio::time::timeout(std::time::Duration::from_secs(5), events.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(
            event,
            KitchenEvent::JobFinished {
                status: JobStatus::Canceled,
                ..
            }
        ));
        assert!(!manager.cancel_job(&id));
    }
}
