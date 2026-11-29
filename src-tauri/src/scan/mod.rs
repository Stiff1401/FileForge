//! Scan orchestration: runs the walker for each selected root on a background
//! thread, streams `scan://progress` events and stores the result.
//!
//! Only one scan runs at a time. Pause and cancel are atomic flags the walker
//! checks between entries. A cancelled or failed root keeps its previous index.

pub mod store;
pub mod walker;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{AppHandle, Emitter};

use crate::db::roots::{self, Root};
use crate::db::Database;
use crate::error::{AppError, AppResult};
use crate::jobs::JobLock;
use crate::paths::{normalize_root_path, walk_path};
use walker::{Control, WalkOutcome};

pub const EVENT_PROGRESS: &str = "scan://progress";
pub const EVENT_FINISHED: &str = "scan://finished";

const PROGRESS_INTERVAL: Duration = Duration::from_millis(150);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum ScanPhase {
    Walking,
    Saving,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanProgress {
    pub phase: ScanPhase,
    pub paused: bool,
    pub root_id: i64,
    pub root_name: String,
    /// 1-based position of the current root and the number of roots.
    pub root_index: usize,
    pub root_count: usize,
    pub files_scanned: u64,
    pub dirs_scanned: u64,
    pub bytes_scanned: u64,
    pub errors: u64,
    pub current_path: String,
    pub elapsed_ms: u64,
    /// Remaining time, when a size estimate exists (previous scan of the
    /// root, or used space when the root is a whole drive).
    pub eta_ms: Option<u64>,
    /// 0..=1 for the current root, when an estimate exists.
    pub fraction: Option<f64>,
    /// Rows written during the saving phase.
    pub rows_saved: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum RootScanStatus {
    Completed,
    Cancelled,
    Failed,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RootScanSummary {
    pub root_id: i64,
    pub root_name: String,
    pub status: RootScanStatus,
    pub files: u64,
    pub dirs: u64,
    pub bytes: u64,
    pub errors: u64,
    pub duration_ms: u64,
    pub message: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanFinished {
    pub cancelled: bool,
    pub roots: Vec<RootScanSummary>,
    pub duration_ms: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanStatus {
    pub running: bool,
    pub paused: bool,
    pub last_progress: Option<ScanProgress>,
}

pub struct ScanManager {
    jobs: Arc<JobLock>,
    running: AtomicBool,
    paused: AtomicBool,
    cancel: AtomicBool,
    last_progress: Mutex<Option<ScanProgress>>,
}

impl ScanManager {
    pub fn new(jobs: Arc<JobLock>) -> Self {
        Self {
            jobs,
            running: AtomicBool::new(false),
            paused: AtomicBool::new(false),
            cancel: AtomicBool::new(false),
            last_progress: Mutex::new(None),
        }
    }

    pub fn status(&self) -> ScanStatus {
        ScanStatus {
            running: self.running.load(Ordering::SeqCst),
            paused: self.paused.load(Ordering::SeqCst),
            last_progress: self.last_progress.lock().ok().and_then(|p| p.clone()),
        }
    }

    pub fn set_paused(&self, paused: bool) -> AppResult<()> {
        if !self.running.load(Ordering::SeqCst) {
            return Err(AppError::Validation("Es läuft gerade kein Scan.".into()));
        }
        self.paused.store(paused, Ordering::SeqCst);
        Ok(())
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::SeqCst);
        self.paused.store(false, Ordering::SeqCst);
    }

    fn remember(&self, p: &ScanProgress) {
        if let Ok(mut guard) = self.last_progress.lock() {
            *guard = Some(p.clone());
        }
    }

    /// Starts scanning `root_ids` (all roots when `None`) in priority order:
    /// sources first, then the target vault. Returns immediately.
    pub fn start(self: &Arc<Self>, app: AppHandle, db: Arc<Database>, root_ids: Option<Vec<i64>>) -> AppResult<Vec<Root>> {
        let all = db.with_conn(|c| roots::list_roots(c))?;
        let selected: Vec<Root> = match &root_ids {
            None => all,
            Some(ids) => all.into_iter().filter(|r| ids.contains(&r.id)).collect(),
        };
        if selected.is_empty() {
            return Err(AppError::Validation("Keine Quelle oder kein Ziel zum Scannen hinterlegt.".into()));
        }
        if self
            .running
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return Err(AppError::Validation("Es läuft bereits ein Scan.".into()));
        }
        let guard = match self.jobs.try_begin("Scan") {
            Ok(g) => g,
            Err(e) => {
                self.running.store(false, Ordering::SeqCst);
                return Err(e);
            }
        };
        self.cancel.store(false, Ordering::SeqCst);
        self.paused.store(false, Ordering::SeqCst);
        if let Ok(mut g) = self.last_progress.lock() {
            *g = None;
        }

        let manager = Arc::clone(self);
        let roots_for_thread = selected.clone();
        std::thread::Builder::new()
            .name("fileforge-scan".into())
            .spawn(move || {
                let finished = manager.run(&app, &db, &roots_for_thread);
                manager.running.store(false, Ordering::SeqCst);
                manager.paused.store(false, Ordering::SeqCst);
                drop(guard);
                let _ = app.emit(EVENT_FINISHED, finished);
            })
            .map_err(|e| {
                self.running.store(false, Ordering::SeqCst);
                AppError::Internal(format!("Scan-Thread konnte nicht gestartet werden: {e}"))
            })?;
        Ok(selected)
    }

    fn run(&self, app: &AppHandle, db: &Database, roots: &[Root]) -> ScanFinished {
        let started = Instant::now();
        let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).clamp(2, 16);
        let mut summaries = Vec::new();
        let mut cancelled = false;

        for (i, root) in roots.iter().enumerate() {
            if self.cancel.load(Ordering::SeqCst) {
                cancelled = true;
                break;
            }
            let summary = self.scan_root(app, db, root, i + 1, roots.len(), threads);
            if summary.status == RootScanStatus::Cancelled {
                cancelled = true;
            }
            summaries.push(summary);
            if cancelled {
                break;
            }
        }

        ScanFinished {
            cancelled,
            roots: summaries,
            duration_ms: started.elapsed().as_millis() as u64,
        }
    }

    fn scan_root(&self, app: &AppHandle, db: &Database, root: &Root, index: usize, count: usize, threads: usize) -> RootScanSummary {
        let started = Instant::now();
        let fail = |message: String| RootScanSummary {
            root_id: root.id,
            root_name: root.display_name.clone(),
            status: RootScanStatus::Failed,
            files: 0,
            dirs: 0,
            bytes: 0,
            errors: 1,
            duration_ms: started.elapsed().as_millis() as u64,
            message: Some(message),
        };

        let normalized = match normalize_root_path(&root.path) {
            Ok(n) => n,
            Err(e) => return fail(e.to_string()),
        };
        let os_root = walk_path(&normalized);
        let estimate = estimate_bytes(db, root, &os_root);

        let base = ScanProgress {
            phase: ScanPhase::Walking,
            paused: false,
            root_id: root.id,
            root_name: root.display_name.clone(),
            root_index: index,
            root_count: count,
            files_scanned: 0,
            dirs_scanned: 0,
            bytes_scanned: 0,
            errors: 0,
            current_path: root.path.clone(),
            elapsed_ms: 0,
            eta_ms: None,
            fraction: None,
            rows_saved: 0,
        };
        self.emit_progress(app, &base);

        let outcome = walker::walk(
            &os_root,
            threads,
            Control {
                cancel: &self.cancel,
                pause: &self.paused,
            },
            PROGRESS_INTERVAL,
            |p| {
                let elapsed = started.elapsed();
                let (fraction, eta_ms) = eta(estimate, p.bytes, elapsed);
                let progress = ScanProgress {
                    files_scanned: p.files,
                    dirs_scanned: p.dirs,
                    bytes_scanned: p.bytes,
                    errors: p.errors,
                    current_path: p.current_path.clone(),
                    elapsed_ms: elapsed.as_millis() as u64,
                    eta_ms,
                    fraction,
                    paused: self.paused.load(Ordering::Relaxed),
                    ..base.clone()
                };
                self.emit_progress(app, &progress);
            },
        );

        let result = match outcome {
            WalkOutcome::Cancelled => {
                return RootScanSummary {
                    status: RootScanStatus::Cancelled,
                    message: Some("Abgebrochen. Der bisherige Index bleibt erhalten.".into()),
                    errors: 0,
                    ..fail(String::new())
                }
            }
            WalkOutcome::Completed(r) => r,
        };

        if result.dirs.is_empty() {
            let msg = result
                .errors
                .first()
                .map(|e| format!("{}: {}", e.path, e.message))
                .unwrap_or_else(|| "Stammpfad konnte nicht gelesen werden.".into());
            return fail(msg);
        }

        let walk_ms = started.elapsed().as_millis() as u64;
        let saving = ScanProgress {
            phase: ScanPhase::Saving,
            files_scanned: result.files.len() as u64,
            dirs_scanned: result.dirs.len() as u64,
            bytes_scanned: result.total_bytes,
            errors: result.error_count,
            elapsed_ms: walk_ms,
            eta_ms: None,
            fraction: Some(1.0),
            current_path: root.path.clone(),
            ..base.clone()
        };
        self.emit_progress(app, &saving);

        let total_rows = (result.dirs.len() + result.files.len()) as u64;
        let saved = db.with_conn(|c| {
            store::replace_root_index(c, root.id, &result, walk_ms, |rows| {
                if rows < total_rows {
                    self.emit_progress(
                        app,
                        &ScanProgress {
                            rows_saved: rows,
                            elapsed_ms: started.elapsed().as_millis() as u64,
                            ..saving.clone()
                        },
                    );
                }
            })
        });

        match saved {
            Ok(()) => RootScanSummary {
                root_id: root.id,
                root_name: root.display_name.clone(),
                status: RootScanStatus::Completed,
                files: result.files.len() as u64,
                dirs: result.dirs.len() as u64,
                bytes: result.total_bytes,
                errors: result.error_count,
                duration_ms: started.elapsed().as_millis() as u64,
                message: None,
            },
            Err(e) => fail(format!("Speichern fehlgeschlagen: {e}")),
        }
    }

    fn emit_progress(&self, app: &AppHandle, p: &ScanProgress) {
        self.remember(p);
        let _ = app.emit(EVENT_PROGRESS, p);
    }
}

/// Expected bytes of a root: the previous scan if there was one, otherwise the
/// used space of the volume (exact only when the root is the whole drive, an
/// upper bound otherwise).
fn estimate_bytes(db: &Database, root: &Root, os_root: &std::path::Path) -> Option<u64> {
    let previous: Option<i64> = db
        .with_conn(|c| {
            Ok(c.query_row("SELECT last_scan_bytes FROM roots WHERE id = ?1", [root.id], |r| r.get(0))?)
        })
        .ok()
        .flatten();
    if let Some(prev) = previous.filter(|b| *b > 0) {
        return Some(prev as u64);
    }
    let stats = fs4::statvfs(os_root).ok()?;
    let used = stats.total_space().saturating_sub(stats.free_space());
    (used > 0).then_some(used)
}

fn eta(estimate: Option<u64>, done: u64, elapsed: Duration) -> (Option<f64>, Option<u64>) {
    let Some(total) = estimate else { return (None, None) };
    if total == 0 {
        return (None, None);
    }
    let fraction = (done as f64 / total as f64).min(0.99);
    if done == 0 || elapsed.as_millis() < 1500 {
        return (Some(fraction), None);
    }
    let rate = done as f64 / elapsed.as_secs_f64();
    let remaining = total.saturating_sub(done) as f64 / rate;
    (Some(fraction), Some((remaining * 1000.0) as u64))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eta_math() {
        assert_eq!(eta(None, 10, Duration::from_secs(5)), (None, None));
        let (f, e) = eta(Some(1000), 250, Duration::from_secs(10));
        assert!((f.unwrap() - 0.25).abs() < 1e-9);
        assert_eq!(e, Some(30_000));
        // Overshoot (estimate too small) never reports 100 % before the end.
        assert_eq!(eta(Some(100), 500, Duration::from_secs(2)).0, Some(0.99));
    }
}
