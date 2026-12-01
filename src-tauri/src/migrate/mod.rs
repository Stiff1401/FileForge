//! Module E, part 3: executes a dry-run plan (Copy & Verify) and rolls a run
//! back. Sources are only ever read. Every change on disk is written to
//! `transaction_log` before the item is marked done, and rollback deletes
//! only what that log lists, only below the target root, and only if size
//! and modification time are still the ones FileForge wrote.
//!
//! Copying is sequential: the target is a single drive and parallel writes
//! to one HDD only make it seek. Reading the next source while writing is
//! left to the OS read-ahead.

use std::fs::{self, File};
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Emitter};

use crate::db::migration::{self, path_key, with_suffix, ConflictPolicy};
use crate::db::Database;
use crate::error::{AppError, AppResult};
use crate::jobs::JobLock;
use crate::paths::open_path;

pub const EVENT_PROGRESS: &str = "migrate://progress";
pub const EVENT_FINISHED: &str = "migrate://finished";

const BUFFER: usize = 1024 * 1024;
const PROGRESS_INTERVAL: Duration = Duration::from_millis(250);
const TEMP_SUFFIX: &str = ".fileforge-part";

type Emit<'a> = &'a (dyn Fn(&MigrateProgress) + Sync);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum JobKind {
    Copy,
    Rollback,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MigrateProgress {
    pub kind: JobKind,
    pub run_id: i64,
    pub paused: bool,
    pub files_done: u64,
    pub files_total: u64,
    pub bytes_done: u64,
    pub bytes_total: u64,
    pub bytes_per_sec: u64,
    pub errors: u64,
    /// "Kopiere", "Prüfe", "Verknüpfe", "Lösche"
    pub phase: String,
    pub current_path: String,
    pub elapsed_ms: u64,
    pub eta_ms: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MigrateFinished {
    pub kind: JobKind,
    pub run_id: i64,
    pub status: String,
    pub cancelled: bool,
    pub failed: Option<String>,
    pub files_done: u64,
    pub bytes_done: u64,
    pub errors: u64,
    pub skipped: u64,
    pub duration_ms: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MigrateStatus {
    pub running: bool,
    pub paused: bool,
    pub last_progress: Option<MigrateProgress>,
}

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

fn mtime_secs(m: &fs::Metadata) -> Option<i64> {
    m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_secs() as i64)
}

/// True if the error means the target is full; then the run stops instead
/// of failing every following file.
fn is_disk_full(e: &std::io::Error) -> bool {
    // Windows ERROR_DISK_FULL (112), ERROR_HANDLE_DISK_FULL (39), POSIX ENOSPC (28).
    matches!(e.raw_os_error(), Some(112) | Some(39) | Some(28))
}

#[derive(Default)]
struct Counters {
    files: AtomicU64,
    bytes: AtomicU64,
    errors: AtomicU64,
    skipped: AtomicU64,
    phase: Mutex<String>,
    current: Mutex<String>,
}

impl Counters {
    fn set(&self, phase: &str, path: &str) {
        if let Ok(mut p) = self.phase.lock() {
            p.clear();
            p.push_str(phase);
        }
        if let Ok(mut c) = self.current.lock() {
            c.clear();
            c.push_str(path);
        }
    }
}

struct Item {
    id: i64,
    source_path: String,
    target_path: String,
    size: u64,
    modified_at: Option<i64>,
    action: String,
    link_to: Option<String>,
}

enum Outcome {
    Done { target: String, sha256: Option<String> },
    Skipped(String),
    Error(String),
    /// Stop the whole run (target full, cancelled mid-file).
    Abort(String),
    Cancelled,
}

pub struct MigrationManager {
    jobs: Arc<JobLock>,
    running: AtomicBool,
    paused: AtomicBool,
    cancel: AtomicBool,
    last_progress: Mutex<Option<MigrateProgress>>,
}

impl MigrationManager {
    pub fn new(jobs: Arc<JobLock>) -> Self {
        Self {
            jobs,
            running: AtomicBool::new(false),
            paused: AtomicBool::new(false),
            cancel: AtomicBool::new(false),
            last_progress: Mutex::new(None),
        }
    }

    pub fn status(&self) -> MigrateStatus {
        MigrateStatus {
            running: self.running.load(Ordering::SeqCst),
            paused: self.paused.load(Ordering::SeqCst),
            last_progress: self.last_progress.lock().ok().and_then(|p| p.clone()),
        }
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }

    pub fn set_paused(&self, paused: bool) -> AppResult<()> {
        if !self.is_running() {
            return Err(AppError::Validation("Es läuft gerade kein Kopiervorgang.".into()));
        }
        self.paused.store(paused, Ordering::SeqCst);
        Ok(())
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::SeqCst);
        self.paused.store(false, Ordering::SeqCst);
    }

    /// Starts (or resumes) copying run `run_id` in the background.
    pub fn start(self: &Arc<Self>, app: AppHandle, db: Arc<Database>, run_id: i64, kind: JobKind) -> AppResult<()> {
        let run = db.with_conn(|c| migration::get_run(c, run_id))?;
        match kind {
            JobKind::Copy => {
                let retry = run.status == "COMPLETED" && run.error_count > 0;
                if !retry && !matches!(run.status.as_str(), "SIMULATED" | "INTERRUPTED" | "FAILED") {
                    return Err(AppError::Validation(format!("Lauf #{run_id} kann nicht gestartet werden (Status {}).", run.status)));
                }
                let current_target = db.with_conn(|c| {
                    Ok(crate::db::roots::list_roots(c)?.into_iter().find(|r| r.role == crate::db::roots::RootRole::Target).map(|r| r.path))
                })?;
                if current_target.as_deref() != Some(run.target_root.as_str()) {
                    return Err(AppError::Validation("Der Ziel-Tresor wurde seit dem Dry-Run geändert. Bitte einen neuen Dry-Run erstellen.".into()));
                }
            }
            JobKind::Rollback => {
                if matches!(run.status.as_str(), "SIMULATED" | "ROLLED_BACK" | "RUNNING") {
                    return Err(AppError::Validation(format!("Lauf #{run_id} kann nicht rückgängig gemacht werden (Status {}).", run.status)));
                }
            }
        }
        let guard = self.jobs.try_begin(if kind == JobKind::Copy { "Kopieren" } else { "Rückgängig machen" })?;
        self.running.store(true, Ordering::SeqCst);
        self.cancel.store(false, Ordering::SeqCst);
        self.paused.store(false, Ordering::SeqCst);
        if let Ok(mut g) = self.last_progress.lock() {
            *g = None;
        }
        let manager = Arc::clone(self);
        std::thread::Builder::new()
            .name("fileforge-migrate".into())
            .spawn(move || {
                let emit = |p: &MigrateProgress| {
                    let _ = app.emit(EVENT_PROGRESS, p);
                };
                let finished = match kind {
                    JobKind::Copy => manager.run_copy(&emit, &db, run_id),
                    JobKind::Rollback => manager.run_rollback(&emit, &db, run_id),
                };
                manager.running.store(false, Ordering::SeqCst);
                manager.paused.store(false, Ordering::SeqCst);
                drop(guard);
                let _ = app.emit(EVENT_FINISHED, finished);
            })
            .map_err(|e| {
                self.running.store(false, Ordering::SeqCst);
                AppError::Internal(format!("Thread zum Kopieren konnte nicht gestartet werden: {e}"))
            })?;
        Ok(())
    }

    fn wait_while_paused(&self) {
        while self.paused.load(Ordering::Relaxed) && !self.cancel.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn progress(&self, kind: JobKind, run_id: i64, c: &Counters, files_total: u64, bytes_total: u64, started: Instant, active: Duration) -> MigrateProgress {
        let bytes = c.bytes.load(Ordering::Relaxed);
        let files = c.files.load(Ordering::Relaxed);
        let secs = active.as_secs_f64();
        let bytes_per_sec = if secs > 1.0 { (bytes as f64 / secs) as u64 } else { 0 };
        let eta_ms = if bytes_total > 0 && bytes_per_sec > 0 && bytes < bytes_total {
            Some(((bytes_total - bytes) as f64 / bytes_per_sec as f64 * 1000.0) as u64)
        } else if bytes_total == 0 && files > 0 && files < files_total && secs > 2.0 {
            Some(((files_total - files) as f64 * secs / files as f64 * 1000.0) as u64)
        } else {
            None
        };
        MigrateProgress {
            kind,
            run_id,
            paused: self.paused.load(Ordering::Relaxed),
            files_done: files,
            files_total,
            bytes_done: bytes,
            bytes_total,
            bytes_per_sec,
            errors: c.errors.load(Ordering::Relaxed),
            phase: c.phase.lock().map(|s| s.clone()).unwrap_or_default(),
            current_path: c.current.lock().map(|s| s.clone()).unwrap_or_default(),
            elapsed_ms: started.elapsed().as_millis() as u64,
            eta_ms,
        }
    }

    fn emit(&self, emit: Emit<'_>, p: MigrateProgress) {
        emit(&p);
        if let Ok(mut g) = self.last_progress.lock() {
            *g = Some(p);
        }
    }

    // -----------------------------------------------------------------------
    // Copy
    // -----------------------------------------------------------------------

    pub fn run_copy(&self, emit: Emit<'_>, db: &Database, run_id: i64) -> MigrateFinished {
        let started = Instant::now();
        let counters = Counters::default();
        let result = self.copy_inner(emit, db, run_id, &counters, started);
        let cancelled = self.cancel.load(Ordering::SeqCst);
        let (status, failed) = match &result {
            Err(e) => ("FAILED", Some(e.to_string())),
            Ok(Some(abort)) => ("FAILED", Some(abort.clone())),
            Ok(None) if cancelled => ("INTERRUPTED", None),
            Ok(None) => ("COMPLETED", None),
        };
        let message = match (status, &failed) {
            ("INTERRUPTED", _) => Some("Abgebrochen. Fortsetzen kopiert nur die restlichen Dateien.".to_string()),
            (_, Some(f)) => Some(f.clone()),
            _ => None,
        };
        let _ = db.with_conn(|c| {
            migration::refresh_run_counts(c, run_id)?;
            migration::set_run_status(c, run_id, status, message.as_deref())
        });
        MigrateFinished {
            kind: JobKind::Copy,
            run_id,
            status: status.into(),
            cancelled,
            failed,
            files_done: counters.files.load(Ordering::SeqCst),
            bytes_done: counters.bytes.load(Ordering::SeqCst),
            errors: counters.errors.load(Ordering::SeqCst),
            skipped: counters.skipped.load(Ordering::SeqCst),
            duration_ms: started.elapsed().as_millis() as u64,
        }
    }

    /// `Ok(Some(msg))` = stopped on purpose (e.g. target full).
    fn copy_inner(&self, emit: Emit<'_>, db: &Database, run_id: i64, counters: &Counters, started: Instant) -> AppResult<Option<String>> {
        let run = db.with_conn(|c| migration::get_run(c, run_id))?;
        let policy = ConflictPolicy::parse(&run.conflict_policy);
        let target_root = run.target_root.clone();
        let items: Vec<Item> = db.with_conn(|c| {
            migration::set_run_status(c, run_id, "RUNNING", None)?;
            // Everything that is not copied is settled right away.
            c.execute(
                "UPDATE migration_items SET status = 'SKIPPED' WHERE run_id = ?1 AND status = 'PENDING' AND action NOT IN ('COPY','HARDLINK')",
                [run_id],
            )?;
            // Retry earlier errors when resuming.
            c.execute(
                "UPDATE migration_items SET status = 'PENDING', message = NULL WHERE run_id = ?1 AND status = 'ERROR'",
                [run_id],
            )?;
            let mut st = c.prepare(
                "SELECT id, source_path, target_path, size_bytes, modified_at, action, link_to FROM migration_items
                 WHERE run_id = ?1 AND status = 'PENDING' ORDER BY action = 'HARDLINK', id",
            )?;
            let rows = st.query_map([run_id], |r| {
                Ok(Item {
                    id: r.get(0)?,
                    source_path: r.get(1)?,
                    target_path: r.get(2)?,
                    size: r.get::<_, i64>(3)? as u64,
                    modified_at: r.get(4)?,
                    action: r.get(5)?,
                    link_to: r.get(6)?,
                })
            })?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })?;
        let files_total = items.len() as u64;
        let bytes_total: u64 = items.iter().filter(|i| i.action == "COPY").map(|i| i.size).sum();
        let active = Mutex::new((Duration::ZERO, Instant::now()));
        let finished = AtomicBool::new(false);
        let mut buffer = vec![0u8; BUFFER];

        std::thread::scope(|s| -> AppResult<Option<String>> {
            s.spawn(|| {
                while !finished.load(Ordering::SeqCst) {
                    std::thread::sleep(PROGRESS_INTERVAL);
                    let act = active.lock().map(|a| a.0 + if self.paused.load(Ordering::Relaxed) { Duration::ZERO } else { a.1.elapsed() }).unwrap_or_default();
                    self.emit(emit, self.progress(JobKind::Copy, run_id, counters, files_total, bytes_total, started, act));
                }
            });
            let mut stop = None;
            for item in &items {
                if self.paused.load(Ordering::Relaxed) {
                    if let Ok(mut a) = active.lock() {
                        let ran = a.1.elapsed();
                        a.0 += ran;
                    }
                    self.wait_while_paused();
                    if let Ok(mut a) = active.lock() {
                        a.1 = Instant::now();
                    }
                }
                if self.cancel.load(Ordering::Relaxed) {
                    break;
                }
                let outcome = self.execute_item(db, run_id, item, &target_root, policy, run.verify, counters, &mut buffer);
                let (status, target, sha, message) = match outcome {
                    Outcome::Done { target, sha256 } => {
                        counters.files.fetch_add(1, Ordering::Relaxed);
                        ("DONE", target, sha256, None)
                    }
                    Outcome::Skipped(m) => {
                        counters.skipped.fetch_add(1, Ordering::Relaxed);
                        counters.files.fetch_add(1, Ordering::Relaxed);
                        counters.bytes.fetch_add(if item.action == "COPY" { item.size } else { 0 }, Ordering::Relaxed);
                        ("SKIPPED", item.target_path.clone(), None, Some(m))
                    }
                    Outcome::Error(m) => {
                        counters.errors.fetch_add(1, Ordering::Relaxed);
                        counters.files.fetch_add(1, Ordering::Relaxed);
                        counters.bytes.fetch_add(if item.action == "COPY" { item.size } else { 0 }, Ordering::Relaxed);
                        ("ERROR", item.target_path.clone(), None, Some(m))
                    }
                    Outcome::Abort(m) => {
                        db.with_conn(|c| {
                            c.execute("UPDATE migration_items SET status = 'ERROR', message = ?2 WHERE id = ?1", params![item.id, m])?;
                            Ok(())
                        })?;
                        stop = Some(m);
                        break;
                    }
                    Outcome::Cancelled => break,
                };
                db.with_conn(|c| {
                    c.execute(
                        "UPDATE migration_items SET status = ?2, target_path = ?3, sha256 = ?4, message = ?5 WHERE id = ?1",
                        params![item.id, status, target, sha, message],
                    )?;
                    Ok(())
                })?;
            }
            finished.store(true, Ordering::SeqCst);
            Ok(stop)
        })
        .inspect(|_| {
            let act = active.lock().map(|a| a.0 + a.1.elapsed()).unwrap_or_default();
            self.emit(emit, self.progress(JobKind::Copy, run_id, counters, files_total, bytes_total, started, act));
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn execute_item(
        &self,
        db: &Database,
        run_id: i64,
        item: &Item,
        target_root: &str,
        policy: ConflictPolicy,
        verify: bool,
        counters: &Counters,
        buffer: &mut [u8],
    ) -> Outcome {
        if !path_key(&item.target_path).starts_with(&path_key(target_root)) {
            return Outcome::Error("Zielpfad liegt außerhalb des Ziel-Tresors".into());
        }
        // Free name on disk (something may have appeared since the dry run).
        let mut target = item.target_path.clone();
        let mut n = 2;
        while open_path(&target).exists() {
            if policy == ConflictPolicy::Skip {
                return Outcome::Skipped("Existiert im Ziel bereits".into());
            }
            target = with_suffix(&item.target_path, n);
            n += 1;
        }
        if let Err(e) = ensure_dirs(db, run_id, item.id, target_root, &target) {
            return if is_disk_full(&e) {
                Outcome::Abort(format!("Ziel ist voll: {e}"))
            } else {
                Outcome::Error(format!("Ordner konnte nicht angelegt werden: {e}"))
            };
        }

        if item.action == "HARDLINK" {
            let Some(link_to) = &item.link_to else { return Outcome::Skipped("Keine Vorlage für den Hardlink".into()) };
            counters.set("Verknüpfe", &target);
            return match fs::hard_link(open_path(link_to), open_path(&target)) {
                Ok(()) => {
                    let meta = fs::metadata(open_path(&target)).ok();
                    let logged = db.with_conn(|c| {
                        log(c, run_id, Some(item.id), "HARDLINK", &target, meta.as_ref().map(|m| m.len() as i64), meta.as_ref().and_then(mtime_secs), None)
                    });
                    match logged {
                        Ok(()) => Outcome::Done { target, sha256: None },
                        Err(e) => Outcome::Abort(format!("Protokoll konnte nicht geschrieben werden: {e}")),
                    }
                }
                Err(e) => Outcome::Skipped(format!("Hardlink nicht möglich ({e}); Duplikat übersprungen")),
            };
        }

        // COPY
        let source = open_path(&item.source_path);
        counters.set("Kopiere", &item.source_path);
        if crate::dedupe::hash::is_cloud_placeholder(&source) {
            return Outcome::Skipped("Nur in der Cloud gespeichert, nicht kopiert".into());
        }
        let meta = match fs::metadata(&source) {
            Ok(m) => m,
            Err(e) if e.kind() == ErrorKind::NotFound => return Outcome::Error("Quelldatei existiert nicht mehr".into()),
            Err(e) => return Outcome::Error(format!("Quelle nicht lesbar: {e}")),
        };
        if meta.len() != item.size || (item.modified_at.is_some() && mtime_secs(&meta) != item.modified_at) {
            return Outcome::Error("Quelldatei hat sich seit dem Dry-Run geändert. Bitte neu scannen.".into());
        }
        let temp = format!("{target}{TEMP_SUFFIX}");
        let before = counters.bytes.load(Ordering::Relaxed);
        let copied = copy_hashed(&source, &open_path(&temp), meta.modified().ok(), buffer, &self.cancel, &self.paused, |n| {
            counters.bytes.fetch_add(n, Ordering::Relaxed);
        });
        let sha = match copied {
            Ok(Some(sha)) => sha,
            Ok(None) => {
                let _ = fs::remove_file(open_path(&temp));
                counters.bytes.store(before, Ordering::Relaxed);
                return Outcome::Cancelled;
            }
            Err(e) => {
                let _ = fs::remove_file(open_path(&temp));
                counters.bytes.store(before + item.size, Ordering::Relaxed);
                if is_disk_full(&e) {
                    return Outcome::Abort(format!("Ziel ist voll: {e}"));
                }
                return Outcome::Error(format!("Kopieren fehlgeschlagen: {e}"));
            }
        };
        if open_path(&target).exists() {
            let _ = fs::remove_file(open_path(&temp));
            return Outcome::Error("Ziel ist während des Kopierens entstanden; nicht überschrieben".into());
        }
        if let Err(e) = fs::rename(open_path(&temp), open_path(&target)) {
            let _ = fs::remove_file(open_path(&temp));
            return Outcome::Error(format!("Umbenennen der Zieldatei fehlgeschlagen: {e}"));
        }
        let written = fs::metadata(open_path(&target)).ok();
        // Log before verifying, so even a failed verification can be rolled back.
        if let Err(e) = db.with_conn(|c| log(c, run_id, Some(item.id), "COPY", &target, Some(item.size as i64), written.as_ref().and_then(mtime_secs), Some(&sha))) {
            return Outcome::Abort(format!("Protokoll konnte nicht geschrieben werden: {e}"));
        }
        if verify {
            counters.set("Prüfe", &target);
            match hash_file(&open_path(&target), buffer, &self.cancel) {
                Ok(Some(check)) if check == sha => {}
                Ok(Some(_)) => {
                    let _ = fs::remove_file(open_path(&target));
                    let _ = db.with_conn(|c| log(c, run_id, Some(item.id), "DELETE", &target, None, None, Some("Prüfsumme falsch")));
                    return Outcome::Error("Prüfsumme der Kopie stimmt nicht mit der Quelle überein; Kopie entfernt".into());
                }
                Ok(None) => return Outcome::Done { target, sha256: Some(sha) },
                Err(e) => return Outcome::Error(format!("Kopie konnte nicht geprüft werden: {e}")),
            }
        }
        Outcome::Done { target, sha256: Some(sha) }
    }

    // -----------------------------------------------------------------------
    // Rollback
    // -----------------------------------------------------------------------

    pub fn run_rollback(&self, emit: Emit<'_>, db: &Database, run_id: i64) -> MigrateFinished {
        let started = Instant::now();
        let counters = Counters::default();
        let result = self.rollback_inner(emit, db, run_id, &counters, started);
        let cancelled = self.cancel.load(Ordering::SeqCst);
        let skipped = counters.skipped.load(Ordering::SeqCst);
        let (status, failed) = match &result {
            Err(e) => ("FAILED", Some(e.to_string())),
            Ok(()) if cancelled => ("INTERRUPTED", None),
            Ok(()) => ("ROLLED_BACK", None),
        };
        let _ = db.with_conn(|c| {
            let msg = match (status, &failed) {
                ("ROLLED_BACK", _) if skipped > 0 => Some(format!("{skipped} Dateien wurden seit dem Kopieren verändert und deshalb nicht gelöscht")),
                ("INTERRUPTED", _) => Some("Rückgängig machen abgebrochen; erneut starten, um den Rest zu entfernen".to_string()),
                (_, Some(f)) => Some(f.clone()),
                _ => None,
            };
            migration::refresh_run_counts(c, run_id)?;
            migration::set_run_status(c, run_id, status, msg.as_deref())
        });
        MigrateFinished {
            kind: JobKind::Rollback,
            run_id,
            status: status.into(),
            cancelled,
            failed,
            files_done: counters.files.load(Ordering::SeqCst),
            bytes_done: counters.bytes.load(Ordering::SeqCst),
            errors: counters.errors.load(Ordering::SeqCst),
            skipped,
            duration_ms: started.elapsed().as_millis() as u64,
        }
    }

    fn rollback_inner(&self, emit: Emit<'_>, db: &Database, run_id: i64, counters: &Counters, started: Instant) -> AppResult<()> {
        let run = db.with_conn(|c| migration::get_run(c, run_id))?;
        let root_key = path_key(&run.target_root);
        struct Entry {
            id: i64,
            item_id: Option<i64>,
            op: String,
            path: String,
            size: Option<i64>,
            modified_at: Option<i64>,
        }
        // Files and folders this run created and that were not removed yet.
        let entries: Vec<Entry> = db.with_conn(|c| {
            let mut st = c.prepare(
                "SELECT l.id, l.item_id, l.op, l.path, l.size_bytes, l.modified_at FROM transaction_log l
                 WHERE l.run_id = ?1 AND l.op IN ('COPY','HARDLINK','MKDIR')
                   AND NOT EXISTS (SELECT 1 FROM transaction_log d WHERE d.run_id = l.run_id AND d.op IN ('DELETE','RMDIR') AND d.path = l.path AND d.id > l.id)
                 ORDER BY l.id DESC",
            )?;
            let rows = st.query_map([run_id], |r| {
                Ok(Entry { id: r.get(0)?, item_id: r.get(1)?, op: r.get(2)?, path: r.get(3)?, size: r.get(4)?, modified_at: r.get(5)? })
            })?;
            Ok(rows.collect::<Result<_, _>>()?)
        })?;
        let files_total = entries.iter().filter(|e| e.op != "MKDIR").count() as u64;
        let finished = AtomicBool::new(false);
        std::thread::scope(|s| -> AppResult<()> {
            s.spawn(|| {
                while !finished.load(Ordering::SeqCst) {
                    std::thread::sleep(PROGRESS_INTERVAL);
                    self.emit(emit, self.progress(JobKind::Rollback, run_id, counters, files_total, 0, started, started.elapsed()));
                }
            });
            let result = (|| -> AppResult<()> {
                for e in &entries {
                    self.wait_while_paused();
                    if self.cancel.load(Ordering::Relaxed) {
                        break;
                    }
                    // Never anything outside the target vault.
                    if !path_key(&e.path).starts_with(&root_key) {
                        counters.skipped.fetch_add(1, Ordering::Relaxed);
                        continue;
                    }
                    let p = open_path(&e.path);
                    if e.op == "MKDIR" {
                        // Only empty folders; anything the user put there stays.
                        if fs::remove_dir(&p).is_ok() {
                            db.with_conn(|c| log(c, run_id, None, "RMDIR", &e.path, None, None, None))?;
                        }
                        continue;
                    }
                    counters.set("Lösche", &e.path);
                    let outcome: Option<String> = match fs::symlink_metadata(&p) {
                        Err(err) if err.kind() == ErrorKind::NotFound => None,
                        Err(err) => Some(format!("nicht lesbar: {err}")),
                        Ok(m) => {
                            let same = Some(m.len() as i64) == e.size && (e.modified_at.is_none() || mtime_secs(&m) == e.modified_at);
                            if !same {
                                Some("seit dem Kopieren verändert, nicht gelöscht".into())
                            } else {
                                match fs::remove_file(&p) {
                                    Ok(()) => {
                                        counters.bytes.fetch_add(m.len(), Ordering::Relaxed);
                                        None
                                    }
                                    Err(err) => Some(format!("Löschen fehlgeschlagen: {err}")),
                                }
                            }
                        }
                    };
                    counters.files.fetch_add(1, Ordering::Relaxed);
                    db.with_conn(|c| {
                        let tx = c.transaction()?;
                        match &outcome {
                            None => {
                                log(&tx, run_id, e.item_id, "DELETE", &e.path, e.size, None, None)?;
                                if let Some(item) = e.item_id {
                                    tx.execute("UPDATE migration_items SET status = 'ROLLED_BACK', message = NULL WHERE id = ?1", [item])?;
                                }
                            }
                            Some(msg) => {
                                if let Some(item) = e.item_id {
                                    tx.execute("UPDATE migration_items SET message = ?2 WHERE id = ?1", params![item, format!("Rückgängig: {msg}")])?;
                                }
                            }
                        }
                        tx.commit()?;
                        Ok(())
                    })?;
                    if outcome.is_some() {
                        counters.skipped.fetch_add(1, Ordering::Relaxed);
                    }
                    let _ = e.id;
                }
                Ok(())
            })();
            finished.store(true, Ordering::SeqCst);
            result
        })?;
        self.emit(emit, self.progress(JobKind::Rollback, run_id, counters, files_total, 0, started, started.elapsed()));
        Ok(())
    }
}

#[allow(clippy::too_many_arguments)]
fn log(
    c: &Connection,
    run_id: i64,
    item_id: Option<i64>,
    op: &str,
    path: &str,
    size: Option<i64>,
    modified_at: Option<i64>,
    sha_or_msg: Option<&str>,
) -> AppResult<()> {
    let (sha, msg) = if op == "COPY" { (sha_or_msg, None) } else { (None, sha_or_msg) };
    c.execute(
        "INSERT INTO transaction_log (run_id, item_id, op, path, size_bytes, modified_at, sha256, at, message)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![run_id, item_id, op, path, size, modified_at, sha, now(), msg],
    )?;
    Ok(())
}

/// Creates the missing folders of `file`'s parent one by one (below the
/// target root) and logs each, so rollback can remove exactly those.
fn ensure_dirs(db: &Database, run_id: i64, item_id: i64, target_root: &str, file: &str) -> std::io::Result<()> {
    let sep = if target_root.starts_with('/') { '/' } else { '\\' };
    let Some((parent, _)) = file.rsplit_once(sep) else { return Ok(()) };
    if open_path(parent).is_dir() {
        return Ok(());
    }
    let root = target_root.trim_end_matches(sep);
    let rel = parent.get(root.len()..).unwrap_or("").trim_start_matches(sep);
    let mut current = root.to_string();
    for segment in rel.split(sep).filter(|s| !s.is_empty()) {
        current.push(sep);
        current.push_str(segment);
        let p = open_path(&current);
        if p.is_dir() {
            continue;
        }
        match fs::create_dir(&p) {
            Ok(()) => {
                db.with_conn(|c| log(c, run_id, Some(item_id), "MKDIR", &current, None, None, None))
                    .map_err(|e| std::io::Error::other(e.to_string()))?;
            }
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// Copies `src` to `dst` while hashing it. `Ok(None)` = cancelled.
/// The copy gets the source's modification time.
fn copy_hashed(
    src: &Path,
    dst: &PathBuf,
    modified: Option<SystemTime>,
    buf: &mut [u8],
    cancel: &AtomicBool,
    paused: &AtomicBool,
    mut on_bytes: impl FnMut(u64),
) -> std::io::Result<Option<String>> {
    let mut input = File::open(src)?;
    let mut output = File::create(dst)?;
    let mut hasher = Sha256::new();
    loop {
        while paused.load(Ordering::Relaxed) && !cancel.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(100));
        }
        if cancel.load(Ordering::Relaxed) {
            return Ok(None);
        }
        let n = match input.read(buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        hasher.update(&buf[..n]);
        output.write_all(&buf[..n])?;
        on_bytes(n as u64);
    }
    output.flush()?;
    if let Some(t) = modified {
        output.set_modified(t)?;
    }
    output.sync_all()?;
    Ok(Some(format!("{:x}", hasher.finalize())))
}

fn hash_file(path: &Path, buf: &mut [u8], cancel: &AtomicBool) -> std::io::Result<Option<String>> {
    let mut f = File::open(path)?;
    let mut hasher = Sha256::new();
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Ok(None);
        }
        let n = match f.read(buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        hasher.update(&buf[..n]);
    }
    Ok(Some(format!("{:x}", hasher.finalize())))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::migration::{plan, MigrationOptions};
    use crate::db::{duplicates, roots};
    use crate::scan::{store as scan_store, walker};

    fn index(db: &Database, dir: &Path, target: bool) -> i64 {
        let root = db
            .with_conn(|c| if target { roots::set_target(c, dir.to_str().unwrap(), None) } else { roots::add_source(c, dir.to_str().unwrap(), None) })
            .unwrap();
        let (cancel, pause) = (AtomicBool::new(false), AtomicBool::new(false));
        let walked = match walker::walk(dir, 2, walker::Control { cancel: &cancel, pause: &pause }, Duration::from_secs(1), |_| {}) {
            walker::WalkOutcome::Completed(r) => r,
            walker::WalkOutcome::Cancelled => unreachable!(),
        };
        db.with_conn(|c| scan_store::replace_root_index(c, root.id, &walked, 1, |_| {})).unwrap();
        root.id
    }

    fn snapshot(dir: &Path) -> Vec<(String, Vec<u8>)> {
        let mut out = Vec::new();
        for e in walkdir_list(dir) {
            out.push((e.strip_prefix(dir).unwrap().display().to_string(), fs::read(&e).unwrap()));
        }
        out.sort();
        out
    }

    fn walkdir_list(dir: &Path) -> Vec<PathBuf> {
        let mut out = Vec::new();
        for e in fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                out.extend(walkdir_list(&p));
            } else {
                out.push(p);
            }
        }
        out
    }

    /// Plan → copy → verify → rollback on real folders; sources untouched.
    #[test]
    fn plan_copy_and_rollback() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("BackUp1");
        let src2 = tmp.path().join("BackUp2");
        let vault = tmp.path().join("Vault");
        fs::create_dir_all(src.join("Fotos")).unwrap();
        fs::create_dir_all(src.join("Privat")).unwrap();
        fs::create_dir_all(&src2).unwrap();
        fs::create_dir_all(vault.join("05_Videos")).unwrap();
        image::RgbImage::new(40, 20).save(src.join("Fotos/quer.png")).unwrap();
        fs::write(src.join("rechnung.txt"), "Rechnung Nr. 1 MwSt Betrag").unwrap();
        fs::write(src.join("film.mkv"), vec![7u8; 300_000]).unwrap();
        fs::write(src2.join("film-kopie.mkv"), vec![7u8; 300_000]).unwrap(); // duplicate
        fs::write(src.join("Privat/geheim.txt"), "nicht kopieren").unwrap(); // excluded
        fs::write(vault.join("05_Videos/film.mkv"), "schon da, anderer Inhalt").unwrap(); // conflict

        let db = Database::open_in_memory().unwrap();
        index(&db, &src, false);
        index(&db, &src2, false);
        index(&db, &vault, true);
        let jobs = Arc::new(JobLock::default());
        crate::dedupe::DedupeManager::new(Arc::clone(&jobs)).run(&|_| {}, &db, 1);
        // The background wrapper records the finished run; mirror that here.
        db.with_conn(|c| crate::db::settings::set(c, duplicates::SETTING_LAST_RUN, "{}")).unwrap();
        let classifier = crate::classify::ClassifyManager::new(Arc::clone(&jobs));
        classifier.run(&|_| {}, &db, &crate::classify::Context::new(Default::default(), None));
        let private = src.join("Privat").to_str().unwrap().to_string();
        db.with_conn(|c| crate::db::tree::set_excluded(c, &private, true, true)).unwrap();

        let before = snapshot(tmp.path().join("BackUp1").as_path());
        let options = MigrationOptions { conflict_policy: ConflictPolicy::Rename, verify: true };
        let run_id = db.with_conn(|c| plan(c, &options)).unwrap();
        let s = db.with_conn(|c| migration::summary(c, run_id, None)).unwrap();
        assert_eq!(s.run.copy_files, 3, "{s:?}");
        assert_eq!(s.run.skipped_duplicates, 1);
        assert_eq!(s.excluded_files, 1);
        assert_eq!(s.conflicts, 1);
        assert!(!s.dedupe_missing);

        // Dry run touched nothing.
        assert_eq!(walkdir_list(&vault).len(), 1);

        let m = MigrationManager::new(jobs);
        let done = m.run_copy(&|_| {}, &db, run_id);
        assert_eq!((done.status.as_str(), done.errors, done.files_done), ("COMPLETED", 0, 3), "{done:?}");
        let files: Vec<String> = walkdir_list(&vault).iter().map(|p| p.strip_prefix(&vault).unwrap().display().to_string().replace('\\', "/")).collect();
        assert!(files.contains(&"05_Videos/film (2).mkv".to_string()), "{files:?}");
        assert!(files.contains(&"05_Videos/film.mkv".to_string()));
        assert!(files.iter().any(|f| f.starts_with("01_Bilder/Querformat/")), "{files:?}");
        assert!(files.iter().any(|f| f.starts_with("02_Dokumente/Rechnungen/")), "{files:?}");
        assert!(!files.iter().any(|f| f.contains("geheim") || f.contains("kopie") || f.ends_with(TEMP_SUFFIX)));
        assert_eq!(fs::read(vault.join("05_Videos/film (2).mkv")).unwrap(), vec![7u8; 300_000]);
        // mtime carried over
        let a = fs::metadata(src.join("film.mkv")).unwrap().modified().unwrap();
        let b = fs::metadata(vault.join("05_Videos/film (2).mkv")).unwrap().modified().unwrap();
        assert_eq!(a.duration_since(UNIX_EPOCH).unwrap().as_secs(), b.duration_since(UNIX_EPOCH).unwrap().as_secs());

        // A file the user changed after copying survives the rollback.
        let doc = walkdir_list(&vault.join("02_Dokumente")).pop().unwrap();
        fs::write(&doc, "vom Nutzer bearbeitet, viel länger als vorher").unwrap();

        let rb = m.run_rollback(&|_| {}, &db, run_id);
        assert_eq!(rb.status, "ROLLED_BACK", "{rb:?}");
        assert_eq!(rb.skipped, 1);
        let left: Vec<PathBuf> = walkdir_list(&vault);
        assert_eq!(left.len(), 2, "{left:?}"); // pre-existing film.mkv + edited doc
        assert!(!vault.join("01_Bilder").exists()); // created folders removed
        assert!(vault.join("05_Videos/film.mkv").exists());
        assert_eq!(snapshot(&src), before, "sources must stay untouched");
        let run = db.with_conn(|c| migration::get_run(c, run_id)).unwrap();
        assert_eq!(run.status, "ROLLED_BACK");
    }

    #[test]
    fn changed_source_is_an_error_and_resume_retries() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("S");
        let vault = tmp.path().join("V");
        fs::create_dir_all(&src).unwrap();
        fs::create_dir_all(&vault).unwrap();
        fs::write(src.join("a.txt"), "eins").unwrap();
        fs::write(src.join("b.txt"), "zwei").unwrap();
        let db = Database::open_in_memory().unwrap();
        index(&db, &src, false);
        index(&db, &vault, true);
        let run_id = db.with_conn(|c| plan(c, &MigrationOptions { conflict_policy: ConflictPolicy::Rename, verify: false })).unwrap();
        fs::write(src.join("b.txt"), "zwei, aber geändert").unwrap();
        let m = MigrationManager::new(Arc::new(JobLock::default()));
        let r = m.run_copy(&|_| {}, &db, run_id);
        assert_eq!((r.status.as_str(), r.errors, r.files_done), ("COMPLETED", 1, 2), "{r:?}");
        let page = db.with_conn(|c| migration::list_items(c, &migration::ItemFilter { run_id, status: Some("ERROR".into()), ..Default::default() })).unwrap();
        assert_eq!(page.total, 1);
        assert!(page.items[0].message.as_deref().unwrap().contains("geändert"));
        // Rescanning replaces file rows: the plan survives (ON DELETE SET NULL).
        db.with_conn(|c| {
            let root = roots::list_roots(c)?.into_iter().find(|r| r.role == roots::RootRole::Source).unwrap();
            let (cancel, pause) = (AtomicBool::new(false), AtomicBool::new(false));
            let walked = match walker::walk(&src, 1, walker::Control { cancel: &cancel, pause: &pause }, Duration::from_secs(1), |_| {}) {
                walker::WalkOutcome::Completed(r) => r,
                walker::WalkOutcome::Cancelled => unreachable!(),
            };
            scan_store::replace_root_index(c, root.id, &walked, 1, |_| {})
        })
        .unwrap();
        assert_eq!(db.with_conn(|c| migration::get_run(c, run_id)).unwrap().total_files, 2);
    }

    #[test]
    fn quarantine_and_hardlink_actions() {
        for action in [duplicates::DuplicateAction::Quarantine, duplicates::DuplicateAction::Hardlink] {
            let tmp = tempfile::tempdir().unwrap();
            let (a, b, vault) = (tmp.path().join("A"), tmp.path().join("B"), tmp.path().join("V"));
            for d in [&a, &b, &vault] {
                fs::create_dir_all(d).unwrap();
            }
            fs::write(a.join("lied.mp3"), vec![1u8; 5000]).unwrap();
            fs::create_dir_all(b.join("Musik")).unwrap();
            fs::write(b.join("Musik/lied-kopie.mp3"), vec![1u8; 5000]).unwrap();
            let db = Database::open_in_memory().unwrap();
            index(&db, &a, false);
            index(&db, &b, false);
            index(&db, &vault, true);
            let jobs = Arc::new(JobLock::default());
            crate::dedupe::DedupeManager::new(Arc::clone(&jobs)).run(&|_| {}, &db, 1);
            db.with_conn(|c| duplicates::set_action(c, action)).unwrap();
            let run_id = db.with_conn(|c| plan(c, &MigrationOptions { conflict_policy: ConflictPolicy::Rename, verify: true })).unwrap();
            let r = MigrationManager::new(jobs).run_copy(&|_| {}, &db, run_id);
            assert_eq!((r.status.as_str(), r.errors), ("COMPLETED", 0), "{action:?} {r:?}");
            assert!(vault.join("04_Musik/lied.mp3").exists());
            match action {
                duplicates::DuplicateAction::Quarantine => assert!(vault.join("99_Quarantine/B/Musik/lied-kopie.mp3").exists()),
                _ => {
                    let link = vault.join("04_Musik/lied-kopie.mp3");
                    assert_eq!(fs::read(&link).unwrap(), vec![1u8; 5000]);
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::MetadataExt;
                        assert_eq!(fs::metadata(&link).unwrap().nlink(), 2);
                    }
                }
            }
        }
    }
}
