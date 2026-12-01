//! Cross-drive duplicate search (Module C), a 3-stage pipeline:
//!
//! 1. **SIZE** – only files whose exact size occurs more than once (SQL).
//! 2. **PARTIAL** – blake3 of size + first/last 64 KB for those files.
//! 3. **FULL** – SHA-256 of the whole file for partial-hash matches.
//!
//! Then **RESOLVE** picks the copy to keep per group (see
//! [`crate::db::duplicates::resolve_all`]). Hashes are cached in `files` and
//! carried over by rescans while size and modification time are unchanged,
//! so a second run only reads new or changed files.
//!
//! The pipeline only reads files. Nothing on disk is changed or deleted.

pub mod hash;
pub mod lanes;

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{AppHandle, Emitter};

use crate::db::duplicates::{self, Candidate, ResolveResult};
use crate::db::{settings, Database};
use crate::error::{AppError, AppResult};
use crate::jobs::JobLock;
use crate::paths::open_path;
use hash::HashError;
use lanes::Work;

pub const EVENT_PROGRESS: &str = "dedupe://progress";
pub const EVENT_FINISHED: &str = "dedupe://finished";

const PROGRESS_INTERVAL: Duration = Duration::from_millis(200);
/// Files hashed between two database writes / cancel checks.
const PARTIAL_BATCH: usize = 1024;
const FULL_BATCH: usize = 64;
const MAX_ERRORS: usize = 500;
/// How often interim duplicate groups are resolved during stage 3.
const INTERIM_RESOLVE: Duration = Duration::from_secs(90);

/// Progress sink (the Tauri event emitter in the app, a collector in tests).
/// Writes one batch of (file id, hash) results.
type StoreFn = fn(&mut rusqlite::Connection, &[(i64, String)]) -> AppResult<()>;

type Emit<'a> = &'a (dyn Fn(&DedupeProgress) + Sync);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum DedupeStage {
    Size,
    Partial,
    Full,
    Resolve,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DedupeProgress {
    pub stage: DedupeStage,
    pub paused: bool,
    /// Files of the current stage done / to do (cached hashes are not counted).
    pub files_done: u64,
    pub files_total: u64,
    pub bytes_done: u64,
    pub bytes_total: u64,
    /// Files with a size collision (stage 1 result).
    pub candidates: u64,
    pub errors: u64,
    pub current_path: String,
    pub elapsed_ms: u64,
    pub eta_ms: Option<u64>,
    /// Read throughput of the current stage in bytes per second.
    pub bytes_per_sec: u64,
    /// Increments each time interim groups were resolved during the run, so
    /// the view can reload and show results while hashing continues.
    pub results_version: u64,
}

#[derive(Debug, Clone, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HashFailure {
    pub path: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DedupeFinished {
    pub cancelled: bool,
    /// Set when the run stopped because of a database error.
    pub failed: Option<String>,
    pub finished_at: i64,
    pub duration_ms: u64,
    pub candidates: u64,
    pub partial_hashed: u64,
    pub full_hashed: u64,
    pub bytes_read: u64,
    pub groups: i64,
    pub duplicate_files: i64,
    pub reclaimable_bytes: i64,
    pub error_count: u64,
    /// Cloud-only placeholders (e.g. OneDrive "nur online"), not read.
    #[serde(default)]
    pub cloud_skipped: u64,
    pub errors: Vec<HashFailure>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DedupeStatus {
    pub running: bool,
    pub paused: bool,
    pub last_progress: Option<DedupeProgress>,
}

/// Shared counters the worker threads update and the ticker reads.
struct Counters {
    files_done: AtomicU64,
    bytes_done: AtomicU64,
    errors: AtomicU64,
    cloud_skipped: AtomicU64,
    current: Mutex<String>,
    results_version: AtomicU64,
    failures: Mutex<Vec<HashFailure>>,
    stage_started: Mutex<Instant>,
}

impl Counters {
    fn new() -> Self {
        Self {
            files_done: AtomicU64::new(0),
            bytes_done: AtomicU64::new(0),
            errors: AtomicU64::new(0),
            cloud_skipped: AtomicU64::new(0),
            current: Mutex::new(String::new()),
            results_version: AtomicU64::new(0),
            failures: Mutex::new(Vec::new()),
            stage_started: Mutex::new(Instant::now()),
        }
    }
    fn reset_stage(&self) {
        self.files_done.store(0, Ordering::SeqCst);
        self.bytes_done.store(0, Ordering::SeqCst);
        if let Ok(mut t) = self.stage_started.lock() {
            *t = Instant::now();
        }
    }
    fn stage_elapsed(&self) -> Duration {
        self.stage_started.lock().map(|t| t.elapsed()).unwrap_or_default()
    }
    fn set_current(&self, path: &str) {
        if let Ok(mut c) = self.current.try_lock() {
            c.clear();
            c.push_str(path);
        }
    }
    fn fail(&self, path: &str, e: &HashError) {
        self.errors.fetch_add(1, Ordering::Relaxed);
        if let Ok(mut f) = self.failures.lock() {
            if f.len() < MAX_ERRORS {
                f.push(HashFailure {
                    path: path.to_string(),
                    message: e.to_string(),
                });
            }
        }
    }
}

pub struct DedupeManager {
    jobs: Arc<JobLock>,
    running: AtomicBool,
    paused: AtomicBool,
    cancel: AtomicBool,
    last_progress: Mutex<Option<DedupeProgress>>,
}

impl DedupeManager {
    pub fn new(jobs: Arc<JobLock>) -> Self {
        Self {
            jobs,
            running: AtomicBool::new(false),
            paused: AtomicBool::new(false),
            cancel: AtomicBool::new(false),
            last_progress: Mutex::new(None),
        }
    }

    pub fn status(&self) -> DedupeStatus {
        DedupeStatus {
            running: self.running.load(Ordering::SeqCst),
            paused: self.paused.load(Ordering::SeqCst),
            last_progress: self.last_progress.lock().ok().and_then(|p| p.clone()),
        }
    }

    pub fn set_paused(&self, paused: bool) -> AppResult<()> {
        if !self.running.load(Ordering::SeqCst) {
            return Err(AppError::Validation("Es läuft gerade keine Duplikatsuche.".into()));
        }
        self.paused.store(paused, Ordering::SeqCst);
        Ok(())
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::SeqCst);
        self.paused.store(false, Ordering::SeqCst);
    }

    /// Starts the pipeline on a background thread and returns immediately.
    pub fn start(self: &Arc<Self>, app: AppHandle, db: Arc<Database>, min_size: u64) -> AppResult<()> {
        let indexed: i64 = db.with_conn(|c| Ok(c.query_row("SELECT COUNT(*) FROM files", [], |r| r.get(0))?))?;
        if indexed == 0 {
            return Err(AppError::Validation(
                "Der Index ist leer. Bitte zuerst unter „Laufwerke & Scan“ scannen.".into(),
            ));
        }
        let guard = self.jobs.try_begin("Duplikatsuche")?;
        self.running.store(true, Ordering::SeqCst);
        self.cancel.store(false, Ordering::SeqCst);
        self.paused.store(false, Ordering::SeqCst);
        if let Ok(mut g) = self.last_progress.lock() {
            *g = None;
        }
        let manager = Arc::clone(self);
        std::thread::Builder::new()
            .name("fileforge-dedupe".into())
            .spawn(move || {
                let emit = |p: &DedupeProgress| {
                    let _ = app.emit(EVENT_PROGRESS, p);
                };
                let finished = manager.run(&emit, &db, min_size.max(1));
                if let Ok(json) = serde_json::to_string(&finished) {
                    let _ = db.with_conn(|c| settings::set(c, duplicates::SETTING_LAST_RUN, &json));
                }
                manager.running.store(false, Ordering::SeqCst);
                manager.paused.store(false, Ordering::SeqCst);
                drop(guard);
                let _ = app.emit(EVENT_FINISHED, finished);
            })
            .map_err(|e| {
                self.running.store(false, Ordering::SeqCst);
                AppError::Internal(format!("Thread für die Duplikatsuche konnte nicht gestartet werden: {e}"))
            })?;
        Ok(())
    }

    pub(crate) fn run(&self, emit: Emit<'_>, db: &Database, min_size: u64) -> DedupeFinished {
        let started = Instant::now();
        let counters = Counters::new();
        let mut out = DedupeFinished {
            cancelled: false,
            failed: None,
            finished_at: 0,
            duration_ms: 0,
            candidates: 0,
            partial_hashed: 0,
            full_hashed: 0,
            bytes_read: 0,
            groups: 0,
            duplicate_files: 0,
            reclaimable_bytes: 0,
            error_count: 0,
            cloud_skipped: 0,
            errors: Vec::new(),
        };

        let result = self.pipeline(emit, db, min_size, &counters, started, &mut out);
        if let Err(e) = result {
            out.failed = Some(e.to_string());
        }
        out.cancelled = self.cancel.load(Ordering::SeqCst);

        // Resolve even after a cancel: the hashes computed so far are stored
        // and give correct (if incomplete) groups.
        self.emit(emit, self.progress(DedupeStage::Resolve, &counters, 0, 0, out.candidates, started));
        match db.with_conn(duplicates::resolve_all) {
            Ok(ResolveResult { groups, duplicate_files, reclaimable_bytes }) => {
                out.groups = groups;
                out.duplicate_files = duplicate_files;
                out.reclaimable_bytes = reclaimable_bytes;
            }
            Err(e) => out.failed = out.failed.take().or(Some(e.to_string())),
        }

        out.error_count = counters.errors.load(Ordering::SeqCst);
        out.cloud_skipped = counters.cloud_skipped.load(Ordering::SeqCst);
        out.errors = counters.failures.lock().map(|f| f.clone()).unwrap_or_default();
        out.duration_ms = started.elapsed().as_millis() as u64;
        out.finished_at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        out
    }

    fn pipeline(
        &self,
        emit: Emit<'_>,
        db: &Database,
        min_size: u64,
        counters: &Counters,
        started: Instant,
        out: &mut DedupeFinished,
    ) -> AppResult<()> {
        // Stage 1: size collisions.
        self.emit(emit, self.progress(DedupeStage::Size, counters, 0, 0, 0, started));
        let (candidates, todo) = db.with_conn(|c| duplicates::size_collisions(c, min_size))?;
        out.candidates = candidates;
        if self.cancel.load(Ordering::SeqCst) {
            return Ok(());
        }

        // Stage 2: partial hashes.
        let partial_bytes: u64 = todo.iter().map(|c| c.size.min(2 * hash::PARTIAL_CHUNK)).sum();
        let kinds = lanes::detect_kinds();
        let done = self.hash_stage(
            emit,
            db,
            DedupeStage::Partial,
            &todo,
            partial_bytes,
            PARTIAL_BATCH,
            &kinds,
            Work::Partial,
            counters,
            candidates,
            started,
            |c, _cancel, counters| {
                let r = hash::partial_hash(&open_path(&c.path), c.size);
                if r.is_ok() {
                    counters.bytes_done.fetch_add(c.size.min(2 * hash::PARTIAL_CHUNK), Ordering::Relaxed);
                }
                r
            },
            duplicates::store_partial_hashes,
        )?;
        out.partial_hashed = done;
        out.bytes_read += counters.bytes_done.load(Ordering::SeqCst);
        if self.cancel.load(Ordering::SeqCst) {
            return Ok(());
        }

        // Stage 3: full SHA-256 for partial matches. Fewer threads per drive:
        // this is sequential reading of large files.
        let todo = db.with_conn(|c| duplicates::partial_collisions(c, min_size))?;
        let full_bytes: u64 = todo.iter().map(|c| c.size).sum();
        let done = self.hash_stage(
            emit,
            db,
            DedupeStage::Full,
            &todo,
            full_bytes,
            FULL_BATCH,
            &kinds,
            Work::Full,
            counters,
            candidates,
            started,
            |c, cancel, counters| {
                hash::full_sha256(&open_path(&c.path), c.size, cancel, |n| {
                    counters.bytes_done.fetch_add(n, Ordering::Relaxed);
                    self.wait_while_paused();
                })
            },
            duplicates::store_full_hashes,
        )?;
        out.full_hashed = done;
        out.bytes_read += counters.bytes_done.load(Ordering::SeqCst);
        Ok(())
    }

    /// Hashes `todo` with one worker group per drive (see [`lanes`]), so
    /// several drives are read at the same time. Workers send results to this
    /// thread, which stores them in batches. A ticker emits progress.
    #[allow(clippy::too_many_arguments)]
    fn hash_stage(
        &self,
        emit: Emit<'_>,
        db: &Database,
        stage: DedupeStage,
        todo: &[Candidate],
        bytes_total: u64,
        batch: usize,
        kinds: &std::collections::HashMap<String, crate::volumes::VolumeKind>,
        work: Work,
        counters: &Counters,
        candidates: u64,
        started: Instant,
        hasher: impl Fn(&Candidate, &AtomicBool, &Counters) -> Result<String, HashError> + Sync,
        store: StoreFn,
    ) -> AppResult<u64> {
        counters.reset_stage();
        let total = todo.len() as u64;
        self.emit(emit, self.progress(stage, counters, total, bytes_total, candidates, started));
        if todo.is_empty() {
            return Ok(0);
        }
        let cap = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).clamp(2, 8);
        let plan = lanes::plan(todo, kinds, work, cap);
        log::info!(
            "Duplikatsuche {stage:?}: {}",
            plan.iter()
                .map(|l| format!("{} ({:?}, {} Dateien, {} Threads)", l.volume, l.kind, l.files.len(), l.threads))
                .collect::<Vec<_>>()
                .join(", ")
        );

        let finished = AtomicBool::new(false);
        // Set when storing fails, so the workers stop picking up files.
        let abort = AtomicBool::new(false);
        let mut stored = 0u64;
        std::thread::scope(|s| -> AppResult<()> {
            s.spawn(|| {
                while !finished.load(Ordering::SeqCst) {
                    std::thread::sleep(PROGRESS_INTERVAL);
                    if finished.load(Ordering::SeqCst) {
                        break;
                    }
                    self.emit(emit, self.progress(stage, counters, total, bytes_total, candidates, started));
                }
            });

            // Bounded, so a slow database cannot make results pile up in RAM.
            let (tx, rx) = std::sync::mpsc::sync_channel::<(i64, String)>(batch * 4);
            for lane in &plan {
                let next = Arc::new(AtomicU64::new(0));
                for _ in 0..lane.threads {
                    let tx = tx.clone();
                    let next = Arc::clone(&next);
                    let (hasher, abort) = (&hasher, &abort);
                    s.spawn(move || loop {
                        self.wait_while_paused();
                        if self.cancel.load(Ordering::Relaxed) || abort.load(Ordering::Relaxed) {
                            break;
                        }
                        let i = next.fetch_add(1, Ordering::Relaxed) as usize;
                        let Some(c) = lane.files.get(i) else { break };
                        counters.set_current(&c.path);
                        let r = hasher(c, &self.cancel, counters);
                        counters.files_done.fetch_add(1, Ordering::Relaxed);
                        match r {
                            Ok(h) => {
                                if tx.send((c.id, h)).is_err() {
                                    break;
                                }
                            }
                            Err(HashError::Cancelled) => break,
                            Err(HashError::CloudOnly) => {
                                counters.cloud_skipped.fetch_add(1, Ordering::Relaxed);
                            }
                            Err(e) => counters.fail(&c.path, &e),
                        }
                    });
                }
            }
            drop(tx);

            let mut buffer: Vec<(i64, String)> = Vec::with_capacity(batch);
            let mut result: AppResult<()> = Ok(());
            let mut last_resolve = Instant::now();
            for item in rx.iter() {
                buffer.push(item);
                if buffer.len() >= batch {
                    stored += buffer.len() as u64;
                    if let Err(e) = db.with_conn(|c| store(c, &buffer)) {
                        result = Err(e);
                        abort.store(true, Ordering::SeqCst);
                        break;
                    }
                    buffer.clear();
                    // During the long SHA-256 stage, publish interim groups so
                    // results show up while the rest is still being read.
                    if stage == DedupeStage::Full && last_resolve.elapsed() >= INTERIM_RESOLVE {
                        if db.with_conn(duplicates::resolve_all).is_ok() {
                            counters.results_version.fetch_add(1, Ordering::Relaxed);
                        }
                        last_resolve = Instant::now();
                    }
                }
            }
            if result.is_ok() && !buffer.is_empty() {
                stored += buffer.len() as u64;
                result = db.with_conn(|c| store(c, &buffer));
            }
            // Dropping the receiver (end of scope) unblocks workers after an error.
            drop(rx);
            finished.store(true, Ordering::SeqCst);
            result
        })?;
        self.emit(emit, self.progress(stage, counters, total, bytes_total, candidates, started));
        Ok(stored)
    }

    fn wait_while_paused(&self) {
        while self.paused.load(Ordering::Relaxed) && !self.cancel.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    fn progress(&self, stage: DedupeStage, c: &Counters, files_total: u64, bytes_total: u64, candidates: u64, started: Instant) -> DedupeProgress {
        let bytes_done = c.bytes_done.load(Ordering::Relaxed);
        let elapsed = started.elapsed();
        DedupeProgress {
            stage,
            paused: self.paused.load(Ordering::Relaxed),
            files_done: c.files_done.load(Ordering::Relaxed),
            files_total,
            bytes_done,
            bytes_total,
            candidates,
            errors: c.errors.load(Ordering::Relaxed),
            current_path: c.current.lock().map(|s| s.clone()).unwrap_or_default(),
            elapsed_ms: elapsed.as_millis() as u64,
            eta_ms: stage_eta(bytes_done, bytes_total, c.stage_elapsed()),
            bytes_per_sec: {
                let secs = c.stage_elapsed().as_secs_f64();
                if secs > 1.0 { (bytes_done as f64 / secs) as u64 } else { 0 }
            },
            results_version: c.results_version.load(Ordering::Relaxed),
        }
    }

    fn emit(&self, emit: Emit<'_>, p: DedupeProgress) {
        emit(&p);
        if let Ok(mut g) = self.last_progress.lock() {
            *g = Some(p);
        }
    }
}

/// Remaining time from byte throughput, once there is enough to measure.
fn stage_eta(done: u64, total: u64, elapsed: Duration) -> Option<u64> {
    if total == 0 || done == 0 || done >= total || elapsed.as_millis() < 1500 {
        return None;
    }
    let rate = done as f64 / elapsed.as_secs_f64();
    Some(((total - done) as f64 / rate * 1000.0) as u64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::roots;
    use crate::scan::{store, walker};

    /// End-to-end over real files: index two folders, run the pipeline,
    /// check groups, then run again and check nothing is re-read.
    #[test]
    fn pipeline_finds_cross_root_duplicates() {
        let tmp = tempfile::tempdir().unwrap();
        let a = tmp.path().join("BackUp1");
        let b = tmp.path().join("BackUp2");
        std::fs::create_dir_all(a.join("sub")).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        let big: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
        let mut big_other = big.clone();
        big_other[150_000] ^= 1; // same size, same head/tail, different middle
        std::fs::write(a.join("video.bin"), &big).unwrap();
        std::fs::write(b.join("video-kopie.bin"), &big).unwrap();
        std::fs::write(b.join("fast-gleich.bin"), &big_other).unwrap();
        std::fs::write(a.join("sub/note.txt"), b"hallo").unwrap();
        std::fs::write(b.join("note.txt"), b"hallo").unwrap();
        std::fs::write(b.join("other.txt"), b"welt!").unwrap(); // same size, different content
        std::fs::write(a.join("leer.txt"), b"").unwrap();
        std::fs::write(b.join("leer2.txt"), b"").unwrap(); // empty files are ignored

        let db = Database::open_in_memory().unwrap();
        for dir in [&a, &b] {
            let root = db.with_conn(|c| roots::add_source(c, dir.to_str().unwrap(), None)).unwrap();
            let cancel = AtomicBool::new(false);
            let pause = AtomicBool::new(false);
            let walked = match walker::walk(dir, 2, walker::Control { cancel: &cancel, pause: &pause }, Duration::from_secs(1), |_| {}) {
                walker::WalkOutcome::Completed(r) => r,
                walker::WalkOutcome::Cancelled => panic!("cancelled"),
            };
            db.with_conn(|c| store::replace_root_index(c, root.id, &walked, 1, |_| {})).unwrap();
        }

        let manager = DedupeManager::new(Arc::new(JobLock::default()));
        let seen = Mutex::new(Vec::new());
        let emit = |p: &DedupeProgress| seen.lock().unwrap().push(p.stage);
        let first = manager.run(&emit, &db, 1);
        assert!(!first.cancelled && first.failed.is_none(), "{first:?}");
        assert_eq!(first.candidates, 6); // 3 × 300 kB + 3 × 5 B
        assert_eq!(first.partial_hashed, 6);
        assert_eq!(first.full_hashed, 5); // other.txt differs in the partial hash
        assert_eq!((first.groups, first.duplicate_files), (2, 2));
        assert_eq!(first.reclaimable_bytes, 300_000 + 5);
        assert_eq!(first.error_count, 0);
        let stages = seen.lock().unwrap().clone();
        for s in [DedupeStage::Size, DedupeStage::Partial, DedupeStage::Full, DedupeStage::Resolve] {
            assert!(stages.contains(&s), "{s:?} missing");
        }

        // BackUp1 has priority 1 → its copies are kept.
        let kept: Vec<String> = db
            .with_conn(|c| {
                let mut st = c.prepare(
                    "SELECT k.filename FROM files d JOIN files k ON k.id = d.duplicate_of_file_id ORDER BY k.filename",
                )?;
                let rows = st.query_map([], |r| r.get(0))?;
                Ok(rows.collect::<Result<_, _>>()?)
            })
            .unwrap();
        assert_eq!(kept, vec!["note.txt".to_string(), "video.bin".to_string()]);

        // Second run: everything is cached.
        let second = manager.run(&emit, &db, 1);
        assert_eq!((second.partial_hashed, second.full_hashed, second.bytes_read), (0, 0, 0));
        assert_eq!(second.duplicate_files, 2);

        // Rescan keeps hashes and groups.
        let root_a = db.with_conn(|c| roots::list_roots(c)).unwrap()[0].id;
        let cancel = AtomicBool::new(false);
        let pause = AtomicBool::new(false);
        let walked = match walker::walk(&a, 2, walker::Control { cancel: &cancel, pause: &pause }, Duration::from_secs(1), |_| {}) {
            walker::WalkOutcome::Completed(r) => r,
            walker::WalkOutcome::Cancelled => panic!("cancelled"),
        };
        db.with_conn(|c| store::replace_root_index(c, root_a, &walked, 1, |_| {})).unwrap();
        let s = db.with_conn(|c| duplicates::summary(c)).unwrap();
        assert_eq!((s.groups, s.duplicate_files, s.cross_root_groups), (2, 2, 2));
    }

    #[test]
    fn changed_file_is_reported_not_hashed() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("a.bin"), b"12345").unwrap();
        std::fs::write(tmp.path().join("b.bin"), b"12345").unwrap();
        let db = Database::open_in_memory().unwrap();
        let root = db.with_conn(|c| roots::add_source(c, tmp.path().to_str().unwrap(), None)).unwrap();
        let cancel = AtomicBool::new(false);
        let pause = AtomicBool::new(false);
        let walked = match walker::walk(tmp.path(), 2, walker::Control { cancel: &cancel, pause: &pause }, Duration::from_secs(1), |_| {}) {
            walker::WalkOutcome::Completed(r) => r,
            walker::WalkOutcome::Cancelled => panic!("cancelled"),
        };
        db.with_conn(|c| store::replace_root_index(c, root.id, &walked, 1, |_| {})).unwrap();
        std::fs::write(tmp.path().join("b.bin"), b"123456").unwrap();

        let manager = DedupeManager::new(Arc::new(JobLock::default()));
        let r = manager.run(&|_| {}, &db, 1);
        assert_eq!(r.error_count, 1);
        assert!(r.errors[0].message.contains("neu scannen"));
        assert_eq!(r.duplicate_files, 0);
    }
}

#[cfg(test)]
mod perf {
    /// Manual check over real folders (no overlap allowed):
    /// `FF_PERF_DIRS=/usr/share:/usr/lib cargo test --release dedupe_real -- --ignored --nocapture`
    /// With `FF_FIXTURE_OUT=<dir>` the summary and first group page are written as JSON.
    #[test]
    #[ignore]
    fn dedupe_real_dirs() {
        use super::*;
        use crate::db::roots;
        use crate::scan::{store, walker};
        let dirs = std::env::var("FF_PERF_DIRS").unwrap_or_else(|_| "/usr/share:/usr/lib".into());
        let db = Database::open_in_memory().unwrap();
        // `;`-separated on Windows, `:` elsewhere (like PATH).
        for d in std::env::split_paths(&dirs) {
            let d = d.to_string_lossy().to_string();
            let d = d.as_str();
            let root = db.with_conn(|c| roots::add_source(c, d, None)).unwrap();
            let (cancel, pause) = (AtomicBool::new(false), AtomicBool::new(false));
            let t = Instant::now();
            let walked = match walker::walk(&crate::paths::walk_path(&crate::paths::normalize_root_path(d).unwrap()), 8, walker::Control { cancel: &cancel, pause: &pause }, Duration::from_secs(5), |_| {}) {
                walker::WalkOutcome::Completed(r) => r,
                walker::WalkOutcome::Cancelled => unreachable!(),
            };
            db.with_conn(|c| store::replace_root_index(c, root.id, &walked, 1, |_| {})).unwrap();
            println!("{d}: {} files indexed in {:?}", walked.files.len(), t.elapsed());
        }
        let m = DedupeManager::new(Arc::new(JobLock::default()));
        let t = Instant::now();
        let r = m.run(&|_| {}, &db, 1);
        println!("first run {:?}: {r:#?}", t.elapsed());
        let t = Instant::now();
        let again = m.run(&|_| {}, &db, 1);
        println!("cached run {:?}: read {} bytes", t.elapsed(), again.bytes_read);
        let t = Instant::now();
        let page = db.with_conn(|c| duplicates::list_groups(c, &Default::default())).unwrap();
        println!("list_groups {:?}, total {}", t.elapsed(), page.total);
        if let Ok(out) = std::env::var("FF_FIXTURE_OUT") {
            let s = db.with_conn(|c| duplicates::summary(c)).unwrap();
            let mut s = serde_json::to_value(&s).unwrap();
            s["lastRun"] = serde_json::to_value(&r).unwrap();
            std::fs::write(format!("{out}/dupe_summary.json"), s.to_string()).unwrap();
            std::fs::write(format!("{out}/dupe_groups.json"), serde_json::to_string(&page).unwrap()).unwrap();
        }
    }
}
