//! Background analysis worker thread with live progress telemetry and cooperative cancellation
//!.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Instant;

use eframe::egui;
use parking_lot::Mutex;
use ss2d_core::Project;
use ss2d_optimizer::{run_analysis, AnalysisResults, OptimizerError, SearchStatus};

/// State of an asynchronous analysis job.
pub struct AnalysisWorker {
    running: Arc<AtomicBool>,
    cancelled: Arc<AtomicBool>,
    status: Arc<Mutex<Option<SearchStatus>>>,
    finished: Arc<Mutex<Option<Result<AnalysisResults, String>>>>,
    started_at: Arc<Mutex<Option<Instant>>>,
}

impl Default for AnalysisWorker {
    fn default() -> Self {
        Self::new()
    }
}

impl AnalysisWorker {
    pub fn new() -> Self {
        Self {
            running: Arc::new(AtomicBool::new(false)),
            cancelled: Arc::new(AtomicBool::new(false)),
            status: Arc::new(Mutex::new(None)),
            finished: Arc::new(Mutex::new(None)),
            started_at: Arc::new(Mutex::new(None)),
        }
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::Acquire)
    }

    /// Wall-clock time since the current job started, if one is running.
    pub fn elapsed_secs(&self) -> Option<f64> {
        self.started_at
            .lock()
            .map(|started| started.elapsed().as_secs_f64())
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
    }

    pub fn latest_status(&self) -> Option<SearchStatus> {
        self.status.lock().clone()
    }

    /// Take the finished result if the background job has completed.
    pub fn take_result(&self) -> Option<Result<AnalysisResults, String>> {
        self.finished.lock().take()
    }

    /// Spawn a background analysis thread for `project`.
    pub fn start(&self, project: Project, ctx: egui::Context) {
        if self.running.swap(true, Ordering::AcqRel) {
            return;
        }
        self.cancelled.store(false, Ordering::Release);
        *self.status.lock() = None;
        *self.finished.lock() = None;
        *self.started_at.lock() = Some(Instant::now());

        let running = Arc::clone(&self.running);
        let cancelled = Arc::clone(&self.cancelled);
        let status_slot = Arc::clone(&self.status);
        let finished_slot = Arc::clone(&self.finished);
        let started_slot = Arc::clone(&self.started_at);

        thread::spawn(move || {
            let mut cb = |st: &SearchStatus| -> bool {
                *status_slot.lock() = Some(st.clone());
                ctx.request_repaint();
                cancelled.load(Ordering::Acquire)
            };

            let outcome = catch_panic(|| match run_analysis(&project, Some(&mut cb)) {
                Ok(res) => Ok(res),
                Err(OptimizerError::Cancelled) => Err("Analysis cancelled by user.".to_string()),
                Err(err) => Err(err.to_string()),
            });

            *finished_slot.lock() = Some(outcome);
            *started_slot.lock() = None;
            running.store(false, Ordering::Release);
            ctx.request_repaint();
        });
    }
}

/// Turn a panic in `job` into an error, so that a failed analysis ends the job instead of leaving
/// the application in the "computing" state.
fn catch_panic<T>(job: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    catch_unwind(AssertUnwindSafe(job)).unwrap_or_else(|payload| {
        let detail = payload
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| payload.downcast_ref::<&str>().copied())
            .unwrap_or("no details");
        Err(format!("internal error ({detail})"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_panicking_job_is_reported_as_an_error() {
        let err = catch_panic::<()>(|| panic!("boom {}", 1)).unwrap_err();
        assert!(err.contains("boom 1"), "{err}");
        assert_eq!(catch_panic(|| Ok(3)), Ok(3));
    }
}
