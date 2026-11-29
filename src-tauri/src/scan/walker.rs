//! Parallel directory walk of one root (jwalk on a dedicated rayon pool) and
//! bottom-up aggregation of folder sizes.
//!
//! The walk only reads metadata; it never opens, changes or deletes files.
//! `stat` calls run inside jwalk's `process_read_dir` callback, so they happen
//! in parallel on the rayon workers rather than on the consuming thread.
//! That matters most on network shares, where each call is a round trip.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use jwalk::{Parallelism, WalkDirGeneric};

use crate::paths::display_path;

/// Folder names that are never descended into (case-insensitive). They are
/// locked by Windows, belong to the recycle bin, or hold OS update state.
const SKIPPED_DIRS: &[&str] = &[
    "system volume information",
    "$recycle.bin",
    "recycler",
    "recycled",
    "$windows.~bt",
    "$windows.~ws",
    "$winreagent",
    "$sysreset",
    "config.msi",
];

/// Locked system files in a drive root. They cannot be read or copied.
const SKIPPED_FILES: &[&str] = &["pagefile.sys", "hiberfil.sys", "swapfile.sys", "dumpstack.log.tmp"];

/// How many error messages are kept per root (the count is always exact).
pub const MAX_ERROR_MESSAGES: usize = 500;

/// Metadata gathered on the rayon workers.
#[derive(Debug, Clone, Default)]
pub struct EntryMeta {
    pub size: u64,
    pub modified: Option<i64>,
    pub created: Option<i64>,
}

type ScanState = ((), Option<EntryMeta>);

#[derive(Debug, Clone)]
pub struct DirRecord {
    pub path: String,
    pub name: String,
    pub parent: Option<usize>,
    pub depth: usize,
    /// Recursive totals, filled by [`aggregate`].
    pub total_size: u64,
    pub file_count: u64,
    pub folder_count: u64,
    pub modified: Option<i64>,
}

#[derive(Debug, Clone)]
pub struct FileRecord {
    pub dir: usize,
    pub path: String,
    pub filename: String,
    pub extension: Option<String>,
    pub size: u64,
    pub modified: Option<i64>,
    pub created: Option<i64>,
}

#[derive(Debug, Clone)]
pub struct ScanError {
    pub path: String,
    pub message: String,
}

#[derive(Debug, Default)]
pub struct WalkResult {
    /// Index 0 is the root folder; parents always come before children.
    pub dirs: Vec<DirRecord>,
    pub files: Vec<FileRecord>,
    pub errors: Vec<ScanError>,
    pub error_count: u64,
    pub total_bytes: u64,
}

/// Live counters, reported to the progress callback.
#[derive(Debug, Clone, Default)]
pub struct WalkProgress {
    pub files: u64,
    pub dirs: u64,
    pub bytes: u64,
    pub errors: u64,
    pub current_path: String,
}

pub enum WalkOutcome {
    Completed(WalkResult),
    Cancelled,
}

/// Flags shared with the UI commands.
pub struct Control<'a> {
    pub cancel: &'a AtomicBool,
    pub pause: &'a AtomicBool,
}

fn unix_secs(t: std::io::Result<SystemTime>) -> Option<i64> {
    let t = t.ok()?;
    match t.duration_since(UNIX_EPOCH) {
        Ok(d) => i64::try_from(d.as_secs()).ok(),
        Err(e) => i64::try_from(e.duration().as_secs()).ok().map(|s| -s),
    }
}

fn is_skipped_dir(name: &str) -> bool {
    let lower = name.to_lowercase();
    SKIPPED_DIRS.contains(&lower.as_str())
}

fn is_skipped_file(name: &str, depth: usize) -> bool {
    depth == 1 && SKIPPED_FILES.contains(&name.to_lowercase().as_str())
}

fn extension_of(name: &str) -> Option<String> {
    let (stem, ext) = name.rsplit_once('.')?;
    if stem.is_empty() || ext.is_empty() || ext.len() > 16 {
        return None;
    }
    Some(ext.to_lowercase())
}

fn root_name(display: &str) -> String {
    let trimmed = display.trim_end_matches(['\\', '/']);
    match trimmed.rsplit(['\\', '/']).next() {
        Some(last) if !last.is_empty() && !last.ends_with(':') => last.to_string(),
        _ => display.to_string(),
    }
}

/// Walks `walk_root` and returns every folder and file below it.
///
/// `on_progress` is called at most every `progress_interval` from the
/// consuming thread. Returns `Cancelled` as soon as `control.cancel` is set;
/// while `control.pause` is set the consumer sleeps (jwalk's workers stop
/// once their read-ahead queue is full).
pub fn walk(
    walk_root: &Path,
    threads: usize,
    control: Control<'_>,
    progress_interval: Duration,
    mut on_progress: impl FnMut(&WalkProgress),
) -> WalkOutcome {
    let walker = WalkDirGeneric::<ScanState>::new(walk_root)
        .skip_hidden(false)
        .follow_links(false)
        .sort(false)
        .parallelism(Parallelism::RayonNewPool(threads.max(1)))
        .process_read_dir(|depth, _dir, _state, children| {
            let child_depth = depth.map_or(0, |d| d + 1);
            children.retain_mut(|entry| {
                let Ok(entry) = entry else { return true };
                let name = entry.file_name.to_string_lossy();
                let ft = entry.file_type;
                if ft.is_symlink() {
                    // Symlinks and junctions are not followed and not counted:
                    // their targets are scanned where they actually live.
                    return false;
                }
                if ft.is_dir() {
                    if is_skipped_dir(&name) {
                        return false;
                    }
                } else if !ft.is_file() || is_skipped_file(&name, child_depth) {
                    return false;
                }
                if let Ok(meta) = entry.metadata() {
                    entry.client_state = Some(EntryMeta {
                        size: if ft.is_file() { meta.len() } else { 0 },
                        modified: unix_secs(meta.modified()),
                        created: unix_secs(meta.created()),
                    });
                }
                true
            });
        });

    let mut result = WalkResult::default();
    let mut progress = WalkProgress::default();
    let mut index: HashMap<PathBuf, usize> = HashMap::new();
    let mut last_report = Instant::now();

    for item in walker {
        if control.cancel.load(Ordering::Relaxed) {
            return WalkOutcome::Cancelled;
        }
        while control.pause.load(Ordering::Relaxed) {
            if control.cancel.load(Ordering::Relaxed) {
                return WalkOutcome::Cancelled;
            }
            std::thread::sleep(Duration::from_millis(120));
        }

        let entry = match item {
            Ok(entry) => entry,
            Err(err) => {
                result.error_count += 1;
                progress.errors += 1;
                if result.errors.len() < MAX_ERROR_MESSAGES {
                    let path = err.path().map(display_path).unwrap_or_default();
                    let message = err
                        .io_error()
                        .map(|e| e.to_string())
                        .unwrap_or_else(|| err.to_string());
                    result.errors.push(ScanError { path, message });
                }
                continue;
            }
        };

        let os_path = entry.path();
        let display = display_path(&os_path);

        if entry.depth == 0 {
            // The root itself: a directory, or nothing useful.
            if !entry.file_type.is_dir() {
                result.error_count += 1;
                result.errors.push(ScanError {
                    path: display,
                    message: "Stammpfad ist kein Ordner.".into(),
                });
                break;
            }
            let modified = entry.metadata().ok().and_then(|m| unix_secs(m.modified()));
            result.dirs.push(DirRecord {
                name: root_name(&display),
                path: display,
                parent: None,
                depth: 0,
                total_size: 0,
                file_count: 0,
                folder_count: 0,
                modified,
            });
            index.insert(os_path, 0);
            continue;
        }

        let Some(&parent) = index.get(entry.parent_path()) else {
            // Parent was filtered out; should not happen, skip defensively.
            continue;
        };
        let name = entry.file_name.to_string_lossy().into_owned();
        let meta = entry.client_state.clone();

        if entry.file_type.is_dir() {
            let idx = result.dirs.len();
            result.dirs.push(DirRecord {
                path: display.clone(),
                name,
                parent: Some(parent),
                depth: entry.depth,
                total_size: 0,
                file_count: 0,
                folder_count: 0,
                modified: meta.and_then(|m| m.modified),
            });
            index.insert(os_path, idx);
            progress.dirs += 1;
            progress.current_path = display;
        } else {
            let Some(meta) = meta else {
                // stat failed (file vanished or is locked).
                result.error_count += 1;
                progress.errors += 1;
                if result.errors.len() < MAX_ERROR_MESSAGES {
                    result.errors.push(ScanError {
                        path: display,
                        message: "Dateiinformationen konnten nicht gelesen werden.".into(),
                    });
                }
                continue;
            };
            progress.files += 1;
            progress.bytes += meta.size;
            result.total_bytes += meta.size;
            result.files.push(FileRecord {
                dir: parent,
                extension: extension_of(&name),
                filename: name,
                path: display,
                size: meta.size,
                modified: meta.modified,
                created: meta.created,
            });
        }

        if last_report.elapsed() >= progress_interval {
            on_progress(&progress);
            last_report = Instant::now();
        }
    }

    if result.dirs.is_empty() {
        // The root could not be read at all; the error is already recorded.
        return WalkOutcome::Completed(result);
    }
    on_progress(&progress);
    aggregate(&mut result);
    WalkOutcome::Completed(result)
}

/// Fills the recursive totals of every folder. Relies on parents preceding
/// their children in `dirs`, so a reverse pass sees children first.
pub fn aggregate(result: &mut WalkResult) {
    for d in &mut result.dirs {
        d.total_size = 0;
        d.file_count = 0;
        d.folder_count = 0;
    }
    for f in &result.files {
        let d = &mut result.dirs[f.dir];
        d.total_size += f.size;
        d.file_count += 1;
        d.modified = d.modified.max(f.modified);
    }
    for i in (1..result.dirs.len()).rev() {
        let (size, files, folders, modified, parent) = {
            let d = &result.dirs[i];
            (d.total_size, d.file_count, d.folder_count, d.modified, d.parent)
        };
        if let Some(p) = parent {
            let pd = &mut result.dirs[p];
            pd.total_size += size;
            pd.file_count += files;
            pd.folder_count += folders + 1;
            pd.modified = pd.modified.max(modified);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn run(root: &Path) -> WalkResult {
        let cancel = AtomicBool::new(false);
        let pause = AtomicBool::new(false);
        match walk(root, 2, Control { cancel: &cancel, pause: &pause }, Duration::ZERO, |_| {}) {
            WalkOutcome::Completed(r) => r,
            WalkOutcome::Cancelled => panic!("cancelled"),
        }
    }

    #[test]
    fn walks_and_aggregates() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join("a/b")).unwrap();
        fs::create_dir_all(root.join("c")).unwrap();
        fs::create_dir_all(root.join("$RECYCLE.BIN/junk")).unwrap();
        fs::write(root.join("top.txt"), vec![0u8; 10]).unwrap();
        fs::write(root.join("a/one.JPG"), vec![0u8; 100]).unwrap();
        fs::write(root.join("a/b/two.tar.gz"), vec![0u8; 1000]).unwrap();
        fs::write(root.join("a/b/.hidden"), vec![0u8; 5]).unwrap();
        fs::write(root.join("$RECYCLE.BIN/junk/x"), vec![0u8; 999]).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(root.join("a"), root.join("link")).unwrap();

        let r = run(root);
        assert_eq!(r.error_count, 0, "{:?}", r.errors);
        assert_eq!(r.files.len(), 4);
        assert_eq!(r.total_bytes, 1115);

        let root_dir = &r.dirs[0];
        assert_eq!(root_dir.parent, None);
        assert_eq!(root_dir.total_size, 1115);
        assert_eq!(root_dir.file_count, 4);
        assert_eq!(root_dir.folder_count, 3); // a, a/b, c

        let a = r.dirs.iter().find(|d| d.name == "a").unwrap();
        assert_eq!(a.total_size, 1105);
        assert_eq!(a.file_count, 3);
        assert_eq!(a.folder_count, 1);
        assert_eq!(a.depth, 1);
        assert!(a.modified.is_some());

        let ext: Vec<_> = r.files.iter().map(|f| (f.filename.as_str(), f.extension.as_deref())).collect();
        assert!(ext.contains(&("one.JPG", Some("jpg"))));
        assert!(ext.contains(&("two.tar.gz", Some("gz"))));
        assert!(ext.contains(&(".hidden", None)));

        // Parents precede children.
        for (i, d) in r.dirs.iter().enumerate() {
            if let Some(p) = d.parent {
                assert!(p < i);
            }
        }
    }

    #[test]
    fn missing_root_reports_error() {
        let dir = tempfile::tempdir().unwrap();
        let r = run(&dir.path().join("does-not-exist"));
        assert!(r.dirs.is_empty());
        assert!(r.error_count >= 1);
    }

    #[test]
    fn cancel_stops_walk() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("f"), b"x").unwrap();
        let cancel = AtomicBool::new(true);
        let pause = AtomicBool::new(false);
        let out = walk(dir.path(), 1, Control { cancel: &cancel, pause: &pause }, Duration::ZERO, |_| {});
        assert!(matches!(out, WalkOutcome::Cancelled));
    }

    #[test]
    fn helpers() {
        assert_eq!(root_name("D:\\"), "D:\\");
        assert_eq!(root_name("D:\\Backups\\BackUp1"), "BackUp1");
        assert_eq!(root_name("\\\\nas\\share"), "share");
        assert_eq!(root_name("/"), "/");
        assert_eq!(extension_of("archive.TAR.GZ"), Some("gz".into()));
        assert_eq!(extension_of("noext"), None);
        assert_eq!(extension_of("trailingdot."), None);
        assert!(is_skipped_dir("System Volume Information"));
        assert!(is_skipped_file("PAGEFILE.SYS", 1));
        assert!(!is_skipped_file("pagefile.sys", 2));
    }
}
