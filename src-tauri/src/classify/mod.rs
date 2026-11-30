//! Smart content & media classifier (Module D). Every unique file gets a
//! media type; images get orientation and capture date, documents a
//! category, sender and date (keywords, optionally OCR and Ollama).
//!
//! Runs like the duplicate search: one background thread, workers per drive
//! (see [`crate::dedupe::lanes`]), progress events, pause/cancel, results
//! cached in `files` and carried over by rescans. Files are only read.

pub mod blueprint;
pub mod docs;
pub mod media;
pub mod ocr;
pub mod rules;

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter};

use crate::db::classify::{self as store, ClassifierSettings, ClassifyResult, WorkItem};
use crate::db::{settings, Database};
use crate::dedupe::lanes::{self, Work};
use crate::error::{AppError, AppResult};
use crate::jobs::JobLock;
use crate::ollama;
use crate::paths::open_path;
use media::MediaType;
use rules::Matcher;

pub const EVENT_PROGRESS: &str = "classify://progress";
pub const EVENT_FINISHED: &str = "classify://finished";

const PROGRESS_INTERVAL: Duration = Duration::from_millis(250);
const BATCH: usize = 500;
const MAX_ERRORS: usize = 300;
const OLLAMA_TIMEOUT: Duration = Duration::from_secs(120);

type Emit<'a> = &'a (dyn Fn(&ClassifyProgress) + Sync);

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClassifyProgress {
    pub paused: bool,
    pub files_done: u64,
    pub files_total: u64,
    pub images: u64,
    pub documents: u64,
    pub ocr_used: u64,
    pub ollama_used: u64,
    pub errors: u64,
    pub current_path: String,
    pub elapsed_ms: u64,
    pub eta_ms: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClassifyFailure {
    pub path: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClassifyFinished {
    pub cancelled: bool,
    pub failed: Option<String>,
    pub finished_at: i64,
    pub duration_ms: u64,
    pub classified: u64,
    pub images: u64,
    pub documents: u64,
    pub ocr_used: u64,
    pub ollama_used: u64,
    pub cloud_skipped: u64,
    pub error_count: u64,
    pub errors: Vec<ClassifyFailure>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClassifyStatus {
    pub running: bool,
    pub paused: bool,
    pub last_progress: Option<ClassifyProgress>,
}

#[derive(Default)]
struct Counters {
    done: AtomicU64,
    images: AtomicU64,
    documents: AtomicU64,
    ocr: AtomicU64,
    ollama: AtomicU64,
    cloud: AtomicU64,
    errors: AtomicU64,
    current: Mutex<String>,
    failures: Mutex<Vec<ClassifyFailure>>,
}

impl Counters {
    fn fail(&self, path: &str, message: String) {
        self.errors.fetch_add(1, Ordering::Relaxed);
        if let Ok(mut f) = self.failures.lock() {
            if f.len() < MAX_ERRORS {
                f.push(ClassifyFailure { path: path.into(), message });
            }
        }
    }
}

/// Everything a worker needs, fixed for one run.
pub struct Context {
    pub settings: ClassifierSettings,
    matcher: Matcher,
    ocr: bool,
    http: Option<reqwest::Client>,
    /// One Ollama request at a time; the model runs on one GPU/CPU anyway.
    ollama_gate: Mutex<()>,
    /// Consecutive Ollama failures; after [`OLLAMA_GIVE_UP`] the run uses the
    /// keyword rules only instead of waiting for a timeout per document.
    ollama_failures: std::sync::atomic::AtomicU32,
    max_year: i32,
}

const OLLAMA_GIVE_UP: u32 = 5;

impl Context {
    pub fn new(settings: ClassifierSettings, http: Option<reqwest::Client>) -> Self {
        use chrono::Datelike;
        Self {
            matcher: Matcher::new(&settings.categories),
            ocr: settings.ocr_enabled && ocr::available(),
            http: if settings.ollama.enabled { http } else { None },
            ollama_gate: Mutex::new(()),
            ollama_failures: Default::default(),
            max_year: chrono::Local::now().year() + 1,
            settings,
        }
    }
}

/// Classifies one file. Never fails: unreadable files fall back to what the
/// extension and file name say; the error is returned alongside.
pub fn classify_file(ctx: &Context, item: &WorkItem) -> (ClassifyResult, Option<String>, Flags) {
    let ext = item.extension.clone().unwrap_or_default().to_ascii_lowercase();
    let media = media::media_type_for(Some(&ext));
    let mut flags = Flags::default();
    let mut r = ClassifyResult { id: item.id, media_type: Some(media), source: "EXTENSION", ..Default::default() };
    let path = open_path(&item.path);

    let readable = matches!(media, MediaType::Image | MediaType::Document);
    if readable && crate::dedupe::hash::is_cloud_placeholder(&path) {
        flags.cloud = true;
        if media == MediaType::Document {
            r.doc_category = Some(ctx.matcher.classify("", &item.filename).unwrap_or_else(|| rules::OTHER_ID.into()));
            r.source = "FILENAME";
        }
        return (r, None, flags);
    }

    match media {
        MediaType::Image => {
            let info = media::analyze_image(&path, &ext);
            r.width = info.width;
            r.height = info.height;
            r.orientation = info.orientation;
            r.source = if info.exif_date.is_some() { "EXIF" } else { "HEADER" };
            r.exif_date = info.exif_date;
            let error = info.orientation.is_none().then(|| "Bildgröße nicht lesbar (Format unbekannt oder Datei beschädigt)".to_string());
            (r, error, flags)
        }
        MediaType::Document => {
            if media::SPREADSHEET_EXT.contains(&ext.as_str()) {
                r.doc_category = Some(rules::TABLE_ID.into());
                return (r, None, flags);
            }
            let mut error = None;
            let mut text = match docs::extract(&path, &ext, item.size) {
                Ok(docs::Extracted::Text(t)) => Some(t),
                Ok(_) => None,
                Err(e) => {
                    error = Some(format!("Nicht lesbar: {e}"));
                    None
                }
            };
            let mut source = "RULES";
            if text.is_none() && ext == "pdf" && ctx.ocr && error.is_none() {
                if let Some(t) = ocr::pdf_first_page(std::path::Path::new(&item.path)) {
                    let t: String = t.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(docs::MAX_CHARS).collect();
                    flags.ocr = true;
                    source = "OCR";
                    text = Some(t);
                }
            }
            let Some(text) = text else {
                r.doc_category = Some(ctx.matcher.classify("", &item.filename).unwrap_or_else(|| rules::OTHER_ID.into()));
                r.source = "FILENAME";
                return (r, error, flags);
            };

            let ollama_alive = ctx.ollama_failures.load(Ordering::Relaxed) < OLLAMA_GIVE_UP;
            if let (Some(http), true) = (&ctx.http, ollama_alive) {
                match classify_with_ollama(ctx, http, item, &text) {
                    Ok(llm) => {
                        ctx.ollama_failures.store(0, Ordering::Relaxed);
                        flags.ollama = true;
                        r.doc_category = llm.0;
                        r.sender = llm.1;
                        r.doc_date = llm.2;
                        r.suggested_name = llm.3;
                        source = "OLLAMA";
                    }
                    Err(e) => {
                        let n = ctx.ollama_failures.fetch_add(1, Ordering::Relaxed) + 1;
                        error = Some(if n == OLLAMA_GIVE_UP {
                            format!("{e} – Ollama wird für den Rest des Laufs übersprungen, Stichwort-Regeln übernehmen.")
                        } else {
                            e
                        });
                    }
                }
            }
            if r.doc_category.is_none() {
                r.doc_category = Some(ctx.matcher.classify(&text, &item.filename).unwrap_or_else(|| rules::OTHER_ID.into()));
            }
            if r.sender.is_none() {
                r.sender = rules::detect_sender(&text);
            }
            if r.doc_date.is_none() {
                r.doc_date = rules::detect_date(&text, ctx.max_year);
            }
            r.source = source;
            (r, error, flags)
        }
        _ => (r, None, flags),
    }
}

type LlmFields = (Option<String>, Option<String>, Option<String>, Option<String>);

fn classify_with_ollama(ctx: &Context, http: &reqwest::Client, item: &WorkItem, text: &str) -> Result<LlmFields, String> {
    let cats: Vec<(String, String)> = ctx.settings.categories.iter().map(|c| (c.id.clone(), c.folder.clone())).collect();
    let prompt = ollama::classify_prompt(&cats, &item.filename, text);
    let _gate = ctx.ollama_gate.lock().map_err(|_| "Ollama-Sperre beschädigt".to_string())?;
    let llm = tauri::async_runtime::block_on(ollama::classify(
        http,
        &ctx.settings.ollama.url,
        &ctx.settings.ollama.model,
        &prompt,
        OLLAMA_TIMEOUT,
    ))?;
    // Map the answer onto a known category (id or folder name, any case).
    let wanted = llm.category.trim().to_lowercase();
    let category = ctx
        .settings
        .categories
        .iter()
        .find(|c| c.id.to_lowercase() == wanted || c.folder.to_lowercase() == wanted)
        .map(|c| c.id.clone());
    let clean = |s: &str| Some(s.trim().to_string()).filter(|s| !s.is_empty());
    let date = clean(&llm.date).filter(|d| chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").is_ok());
    let name = clean(&llm.suggested_filename).map(|n| blueprint::sanitize_segment(&n)).filter(|n| !n.is_empty());
    Ok((category, clean(&llm.sender), date, name))
}

#[derive(Debug, Default, Clone, Copy)]
pub struct Flags {
    ocr: bool,
    ollama: bool,
    cloud: bool,
}

pub struct ClassifyManager {
    jobs: Arc<JobLock>,
    running: AtomicBool,
    paused: AtomicBool,
    cancel: AtomicBool,
    last_progress: Mutex<Option<ClassifyProgress>>,
}

impl ClassifyManager {
    pub fn new(jobs: Arc<JobLock>) -> Self {
        Self {
            jobs,
            running: AtomicBool::new(false),
            paused: AtomicBool::new(false),
            cancel: AtomicBool::new(false),
            last_progress: Mutex::new(None),
        }
    }

    pub fn status(&self) -> ClassifyStatus {
        ClassifyStatus {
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
            return Err(AppError::Validation("Es läuft gerade keine Klassifizierung.".into()));
        }
        self.paused.store(paused, Ordering::SeqCst);
        Ok(())
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::SeqCst);
        self.paused.store(false, Ordering::SeqCst);
    }

    pub fn start(self: &Arc<Self>, app: AppHandle, db: Arc<Database>, http: reqwest::Client) -> AppResult<()> {
        let indexed: i64 = db.with_conn(|c| Ok(c.query_row("SELECT COUNT(*) FROM files", [], |r| r.get(0))?))?;
        if indexed == 0 {
            return Err(AppError::Validation("Der Index ist leer. Bitte zuerst unter „Laufwerke & Scan“ scannen.".into()));
        }
        let settings = db.with_conn(|c| store::get_settings(c))?;
        let guard = self.jobs.try_begin("Klassifizierung")?;
        self.running.store(true, Ordering::SeqCst);
        self.cancel.store(false, Ordering::SeqCst);
        self.paused.store(false, Ordering::SeqCst);
        if let Ok(mut g) = self.last_progress.lock() {
            *g = None;
        }
        let manager = Arc::clone(self);
        std::thread::Builder::new()
            .name("fileforge-classify".into())
            .spawn(move || {
                let emit = |p: &ClassifyProgress| {
                    let _ = app.emit(EVENT_PROGRESS, p);
                };
                let ctx = Context::new(settings, Some(http));
                let finished = manager.run(&emit, &db, &ctx);
                if let Ok(json) = serde_json::to_string(&finished) {
                    let _ = db.with_conn(|c| settings::set(c, store::KEY_LAST_RUN, &json));
                }
                manager.running.store(false, Ordering::SeqCst);
                manager.paused.store(false, Ordering::SeqCst);
                drop(guard);
                let _ = app.emit(EVENT_FINISHED, finished);
            })
            .map_err(|e| {
                self.running.store(false, Ordering::SeqCst);
                AppError::Internal(format!("Thread für die Klassifizierung konnte nicht gestartet werden: {e}"))
            })?;
        Ok(())
    }

    fn wait_while_paused(&self) {
        while self.paused.load(Ordering::Relaxed) && !self.cancel.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    fn progress(&self, c: &Counters, total: u64, started: Instant) -> ClassifyProgress {
        let done = c.done.load(Ordering::Relaxed);
        let elapsed = started.elapsed();
        let eta_ms = (done > 0 && done < total && elapsed.as_millis() > 2000)
            .then(|| ((total - done) as f64 * elapsed.as_secs_f64() / done as f64 * 1000.0) as u64);
        ClassifyProgress {
            paused: self.paused.load(Ordering::Relaxed),
            files_done: done,
            files_total: total,
            images: c.images.load(Ordering::Relaxed),
            documents: c.documents.load(Ordering::Relaxed),
            ocr_used: c.ocr.load(Ordering::Relaxed),
            ollama_used: c.ollama.load(Ordering::Relaxed),
            errors: c.errors.load(Ordering::Relaxed),
            current_path: c.current.lock().map(|s| s.clone()).unwrap_or_default(),
            elapsed_ms: elapsed.as_millis() as u64,
            eta_ms,
        }
    }

    fn emit(&self, emit: Emit<'_>, p: ClassifyProgress) {
        emit(&p);
        if let Ok(mut g) = self.last_progress.lock() {
            *g = Some(p);
        }
    }

    pub fn run(&self, emit: Emit<'_>, db: &Database, ctx: &Context) -> ClassifyFinished {
        let started = Instant::now();
        let counters = Counters::default();
        let mut failed = None;
        let mut total = 0u64;
        match db.with_conn(|c| store::pending(c)) {
            Ok(todo) => {
                total = todo.len() as u64;
                if let Err(e) = self.work(emit, db, ctx, &todo, &counters, started) {
                    failed = Some(e.to_string());
                }
            }
            Err(e) => failed = Some(e.to_string()),
        }
        self.emit(emit, self.progress(&counters, total, started));
        ClassifyFinished {
            cancelled: self.cancel.load(Ordering::SeqCst),
            failed,
            finished_at: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0),
            duration_ms: started.elapsed().as_millis() as u64,
            classified: counters.done.load(Ordering::SeqCst),
            images: counters.images.load(Ordering::SeqCst),
            documents: counters.documents.load(Ordering::SeqCst),
            ocr_used: counters.ocr.load(Ordering::SeqCst),
            ollama_used: counters.ollama.load(Ordering::SeqCst),
            cloud_skipped: counters.cloud.load(Ordering::SeqCst),
            error_count: counters.errors.load(Ordering::SeqCst),
            errors: counters.failures.lock().map(|f| f.clone()).unwrap_or_default(),
        }
    }

    fn work(&self, emit: Emit<'_>, db: &Database, ctx: &Context, todo: &[WorkItem], counters: &Counters, started: Instant) -> AppResult<()> {
        let total = todo.len() as u64;
        self.emit(emit, self.progress(counters, total, started));
        if todo.is_empty() {
            return Ok(());
        }
        let cap = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).clamp(2, 8);
        let plan = lanes::plan(todo, &lanes::detect_kinds(), Work::Partial, cap);
        let finished = AtomicBool::new(false);
        let abort = AtomicBool::new(false);

        std::thread::scope(|s| -> AppResult<()> {
            s.spawn(|| {
                while !finished.load(Ordering::SeqCst) {
                    std::thread::sleep(PROGRESS_INTERVAL);
                    if !finished.load(Ordering::SeqCst) {
                        self.emit(emit, self.progress(counters, total, started));
                    }
                }
            });
            let (tx, rx) = std::sync::mpsc::sync_channel::<ClassifyResult>(BATCH * 4);
            for lane in &plan {
                let next = Arc::new(AtomicU64::new(0));
                for _ in 0..lane.threads {
                    let (tx, next, abort) = (tx.clone(), Arc::clone(&next), &abort);
                    s.spawn(move || loop {
                        self.wait_while_paused();
                        if self.cancel.load(Ordering::Relaxed) || abort.load(Ordering::Relaxed) {
                            break;
                        }
                        let i = next.fetch_add(1, Ordering::Relaxed) as usize;
                        let Some(item) = lane.files.get(i) else { break };
                        if let Ok(mut c) = counters.current.try_lock() {
                            c.clone_from(&item.path);
                        }
                        let (result, error, flags) = classify_file(ctx, item);
                        match result.media_type {
                            Some(MediaType::Image) => counters.images.fetch_add(1, Ordering::Relaxed),
                            Some(MediaType::Document) => counters.documents.fetch_add(1, Ordering::Relaxed),
                            _ => 0,
                        };
                        if flags.ocr {
                            counters.ocr.fetch_add(1, Ordering::Relaxed);
                        }
                        if flags.ollama {
                            counters.ollama.fetch_add(1, Ordering::Relaxed);
                        }
                        if flags.cloud {
                            counters.cloud.fetch_add(1, Ordering::Relaxed);
                        }
                        if let Some(e) = error {
                            counters.fail(&item.path, e);
                        }
                        counters.done.fetch_add(1, Ordering::Relaxed);
                        if tx.send(result).is_err() {
                            break;
                        }
                    });
                }
            }
            drop(tx);
            let mut buffer = Vec::with_capacity(BATCH);
            let mut result = Ok(());
            for r in rx.iter() {
                buffer.push(r);
                if buffer.len() >= BATCH {
                    if let Err(e) = db.with_conn(|c| store::store_results(c, &buffer)) {
                        result = Err(e);
                        abort.store(true, Ordering::SeqCst);
                        break;
                    }
                    buffer.clear();
                }
            }
            if result.is_ok() && !buffer.is_empty() {
                result = db.with_conn(|c| store::store_results(c, &buffer));
            }
            drop(rx);
            finished.store(true, Ordering::SeqCst);
            result
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::roots;
    use crate::scan::{store as scan_store, walker};

    #[test]
    fn classifies_a_real_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let d = tmp.path();
        image::RgbImage::new(40, 20).save(d.join("quer.png")).unwrap();
        image::RgbImage::new(20, 40).save(d.join("hoch.png")).unwrap();
        std::fs::write(d.join("rechnung.txt"), "Telekom Deutschland GmbH\nRechnung Nr. 4711 vom 08.04.2021\nMwSt 19 %").unwrap();
        std::fs::write(d.join("Mietvertrag.doc"), b"\xd0\xcf\x11\xe0 binary").unwrap();
        std::fs::write(d.join("liste.csv"), "a;b").unwrap();
        std::fs::write(d.join("film.mkv"), b"x").unwrap();

        let db = Database::open_in_memory().unwrap();
        let root = db.with_conn(|c| roots::add_source(c, d.to_str().unwrap(), None)).unwrap();
        let (cancel, pause) = (AtomicBool::new(false), AtomicBool::new(false));
        let walked = match walker::walk(d, 2, walker::Control { cancel: &cancel, pause: &pause }, Duration::from_secs(1), |_| {}) {
            walker::WalkOutcome::Completed(r) => r,
            walker::WalkOutcome::Cancelled => unreachable!(),
        };
        db.with_conn(|c| scan_store::replace_root_index(c, root.id, &walked, 1, |_| {})).unwrap();

        let manager = ClassifyManager::new(Arc::new(JobLock::default()));
        let ctx = Context::new(ClassifierSettings::default(), None);
        let r = manager.run(&|_| {}, &db, &ctx);
        assert!(r.failed.is_none() && !r.cancelled, "{r:?}");
        assert_eq!((r.classified, r.images, r.documents, r.error_count), (6, 2, 3, 0), "{:?}", r.errors);

        type Row = (Option<String>, Option<String>, Option<String>, Option<String>, Option<String>);
        let row = |name: &str| -> Row {
            db.with_conn(|c| {
                Ok(c.query_row(
                    "SELECT media_type, orientation, doc_category, detected_sender, doc_date FROM files WHERE filename = ?1",
                    [name],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
                )?)
            })
            .unwrap()
        };
        assert_eq!(row("quer.png").1.as_deref(), Some("LANDSCAPE"));
        assert_eq!(row("hoch.png").1.as_deref(), Some("PORTRAIT"));
        let inv = row("rechnung.txt");
        assert_eq!(inv.2.as_deref(), Some("RECHNUNG"));
        assert_eq!(inv.3.as_deref(), Some("Telekom Deutschland GmbH"));
        assert_eq!(inv.4.as_deref(), Some("2021-04-08"));
        assert_eq!(row("Mietvertrag.doc").2.as_deref(), Some("VERTRAG")); // by file name
        assert_eq!(row("liste.csv").2.as_deref(), Some("TABELLE"));
        assert_eq!(row("film.mkv").0.as_deref(), Some("VIDEO"));

        // Second run has nothing to do; a rescan keeps the results.
        assert_eq!(manager.run(&|_| {}, &db, &ctx).classified, 0);
        db.with_conn(|c| scan_store::replace_root_index(c, root.id, &walked, 1, |_| {})).unwrap();
        assert_eq!(manager.run(&|_| {}, &db, &ctx).classified, 0);
    }
}
