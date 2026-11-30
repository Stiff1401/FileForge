//! Writes a finished walk into SQLite, replacing the previous index of that
//! root in a single transaction. If anything fails, the old index stays.

use rusqlite::{params, Connection};

use super::walker::WalkResult;
use crate::error::{AppError, AppResult};

/// Columns computed from file content (duplicate search, classifier). They
/// survive a rescan as long as size and modification time are unchanged.
const DERIVED_COLUMNS: &str = "partial_hash, sha256_hash, media_type, orientation, width, height, exif_date, \
     doc_category, detected_sender, doc_date, suggested_name, classify_source, classified_at";

fn to_i64(v: u64) -> i64 {
    i64::try_from(v).unwrap_or(i64::MAX)
}

fn now_unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Replaces all `directories`/`files`/`scan_errors` rows of `root_id` with
/// `result` and records the scan summary on the root.
///
/// Hashes of files whose size and modification time are unchanged are
/// carried over, so the duplicate search does not read them again. The
/// duplicate groups are re-resolved afterwards.
///
/// `on_rows` is called with the number of rows written so far so the UI can
/// show progress while large indexes are saved.
pub fn replace_root_index(
    conn: &mut Connection,
    root_id: i64,
    result: &WalkResult,
    duration_ms: u64,
    mut on_rows: impl FnMut(u64),
) -> AppResult<()> {
    if result.dirs.is_empty() {
        return Err(AppError::Validation("Leeres Scan-Ergebnis wird nicht gespeichert.".into()));
    }
    let tx = conn.transaction()?;

    // Derived data of the previous index (hashes, classification) is kept
    // aside and copied back onto files whose size and mtime are unchanged.
    tx.execute_batch("DROP TABLE IF EXISTS temp.prev_derived")?;
    tx.execute(
        &format!(
            "CREATE TEMP TABLE prev_derived AS SELECT path, size_bytes, modified_at, {DERIVED_COLUMNS} FROM files
             WHERE root_id = ?1 AND modified_at IS NOT NULL
               AND (partial_hash IS NOT NULL OR classified_at IS NOT NULL)"
        ),
        [root_id],
    )?;
    tx.execute_batch("CREATE INDEX temp.prev_derived_path ON prev_derived(path)")?;

    // Remove the old index. Duplicate links into it first, then files
    // (they reference directories).
    crate::db::duplicates::detach_root(&tx, root_id)?;
    tx.execute("DELETE FROM files WHERE root_id = ?1", [root_id])?;
    tx.execute("DELETE FROM directories WHERE root_id = ?1", [root_id])?;
    tx.execute("DELETE FROM scan_errors WHERE root_id = ?1", [root_id])?;

    let mut dir_ids: Vec<i64> = Vec::with_capacity(result.dirs.len());
    let mut written: u64 = 0;
    {
        let mut ins_dir = tx.prepare(
            "INSERT INTO directories
                (root_id, parent_id, path, name, total_size_bytes, file_count, folder_count, modified_at, depth)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        )?;
        for d in &result.dirs {
            let parent_id = d.parent.map(|p| dir_ids[p]);
            ins_dir.execute(params![
                root_id,
                parent_id,
                d.path,
                d.name,
                to_i64(d.total_size),
                to_i64(d.file_count),
                to_i64(d.folder_count),
                d.modified,
                d.depth as i64,
            ])?;
            dir_ids.push(tx.last_insert_rowid());
            written += 1;
            if written % 20_000 == 0 {
                on_rows(written);
            }
        }

        let mut ins_file = tx.prepare(
            "INSERT INTO files
                (root_id, dir_id, path, filename, extension, size_bytes, modified_at, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        )?;
        for f in &result.files {
            let size = to_i64(f.size);
            ins_file.execute(params![
                root_id,
                dir_ids[f.dir],
                f.path,
                f.filename,
                f.extension,
                size,
                f.modified,
                f.created,
            ])?;
            written += 1;
            if written % 20_000 == 0 {
                on_rows(written);
            }
        }

        let mut ins_err = tx.prepare("INSERT INTO scan_errors (root_id, path, message) VALUES (?1, ?2, ?3)")?;
        for e in &result.errors {
            ins_err.execute(params![root_id, e.path, e.message])?;
        }
    }

    let assignments = DERIVED_COLUMNS
        .split(',')
        .map(|c| format!("{0} = p.{0}", c.trim()))
        .collect::<Vec<_>>()
        .join(", ");
    tx.execute(
        &format!(
            "UPDATE files SET {assignments} FROM prev_derived p
             WHERE files.root_id = ?1 AND files.path = p.path
               AND files.size_bytes = p.size_bytes AND files.modified_at = p.modified_at"
        ),
        [root_id],
    )?;
    tx.execute_batch("DROP TABLE temp.prev_derived")?;

    tx.execute(
        "UPDATE roots SET last_scan_at = ?1, last_scan_files = ?2, last_scan_bytes = ?3,
                          last_scan_errors = ?4, last_scan_duration_ms = ?5
         WHERE id = ?6",
        params![
            now_unix(),
            result.files.len() as i64,
            to_i64(result.total_bytes),
            to_i64(result.error_count),
            to_i64(duration_ms),
            root_id
        ],
    )?;
    tx.commit()?;
    on_rows(written);
    crate::db::duplicates::resolve_all(conn)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{roots, Database};
    use crate::scan::walker::{aggregate, DirRecord, FileRecord, ScanError};

    fn sample() -> WalkResult {
        let mut r = WalkResult {
            dirs: vec![
                DirRecord { path: "D:\\A".into(), name: "A".into(), parent: None, depth: 0, total_size: 0, file_count: 0, folder_count: 0, modified: None },
                DirRecord { path: "D:\\A\\sub".into(), name: "sub".into(), parent: Some(0), depth: 1, total_size: 0, file_count: 0, folder_count: 0, modified: None },
            ],
            files: vec![
                FileRecord { dir: 0, path: "D:\\A\\x.txt".into(), filename: "x.txt".into(), extension: Some("txt".into()), size: 5, modified: Some(10), created: None },
                FileRecord { dir: 1, path: "D:\\A\\sub\\y.jpg".into(), filename: "y.jpg".into(), extension: Some("jpg".into()), size: 7, modified: Some(20), created: None },
            ],
            errors: vec![ScanError { path: "D:\\A\\locked".into(), message: "Zugriff verweigert".into() }],
            error_count: 1,
            total_bytes: 12,
        };
        aggregate(&mut r);
        r
    }

    #[test]
    fn writes_and_replaces() {
        let db = Database::open_in_memory().unwrap();
        db.with_conn(|c| {
            let root = roots::add_source(c, "D:\\A", None)?;
            let r = sample();
            replace_root_index(c, root.id, &r, 42, |_| {})?;
            replace_root_index(c, root.id, &r, 42, |_| {})?; // rescan replaces, no UNIQUE clash

            let (dirs, files, errs): (i64, i64, i64) = c.query_row(
                "SELECT (SELECT COUNT(*) FROM directories), (SELECT COUNT(*) FROM files), (SELECT COUNT(*) FROM scan_errors)",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?;
            assert_eq!((dirs, files, errs), (2, 2, 1));

            let (size, fc, fo, m): (i64, i64, i64, Option<i64>) = c.query_row(
                "SELECT total_size_bytes, file_count, folder_count, modified_at FROM directories WHERE parent_id IS NULL",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )?;
            assert_eq!((size, fc, fo, m), (12, 2, 1, Some(20)));

            let (files, bytes): (i64, i64) = c.query_row(
                "SELECT last_scan_files, last_scan_bytes FROM roots WHERE id = ?1",
                [root.id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            assert_eq!((files, bytes), (2, 12));
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn rescan_keeps_hashes_of_unchanged_files() {
        let db = Database::open_in_memory().unwrap();
        db.with_conn(|c| {
            let root = roots::add_source(c, "D:\\A", None)?;
            replace_root_index(c, root.id, &sample(), 1, |_| {})?;
            c.execute("UPDATE files SET partial_hash = 'p', sha256_hash = 's'", [])?;
            let mut changed = sample();
            changed.files[1].modified = Some(21); // y.jpg was edited
            replace_root_index(c, root.id, &changed, 1, |_| {})?;
            let hashes: Vec<(String, Option<String>)> = {
                let mut st = c.prepare("SELECT filename, sha256_hash FROM files ORDER BY filename")?;
                let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
                rows.collect::<Result<_, _>>()?
            };
            assert_eq!(hashes, vec![("x.txt".into(), Some("s".into())), ("y.jpg".into(), None)]);
            Ok(())
        })
        .unwrap();
    }

    /// Regression: a rescan deletes the old file rows. Without an index on
    /// the self-referencing `duplicate_of_file_id` (and on
    /// `migration_items.source_file_id`) SQLite's foreign-key check scans the
    /// whole files table per deleted row, which hung on 170k files.
    #[test]
    fn rescan_of_large_root_is_fast() {
        let db = Database::open_in_memory().unwrap();
        db.with_conn(|c| {
            let root = roots::add_source(c, "D:\\A", None)?;
            let mut r = sample();
            r.files = (0..40_000)
                .map(|i| FileRecord {
                    dir: i % 2,
                    path: format!("D:\\A\\f{i}.bin"),
                    filename: format!("f{i}.bin"),
                    extension: Some("bin".into()),
                    size: 1,
                    modified: Some(1),
                    created: None,
                })
                .collect();
            aggregate(&mut r);
            replace_root_index(c, root.id, &r, 1, |_| {})?;
            let t = std::time::Instant::now();
            replace_root_index(c, root.id, &r, 1, |_| {})?;
            assert!(t.elapsed().as_secs() < 5, "rescan took {:?}", t.elapsed());
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn empty_result_keeps_old_index() {
        let db = Database::open_in_memory().unwrap();
        db.with_conn(|c| {
            let root = roots::add_source(c, "D:\\A", None)?;
            replace_root_index(c, root.id, &sample(), 1, |_| {})?;
            assert!(replace_root_index(c, root.id, &WalkResult::default(), 1, |_| {}).is_err());
            let n: i64 = c.query_row("SELECT COUNT(*) FROM files", [], |r| r.get(0))?;
            assert_eq!(n, 2);
            Ok(())
        })
        .unwrap();
    }
}

#[cfg(test)]
mod perf {
    /// Manual check: `FF_PERF_DIR=/usr cargo test --release perf -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn scan_real_tree() {
        use crate::db::{roots, tree, Database};
        use crate::scan::walker::{walk, Control, WalkOutcome};
        use std::sync::atomic::AtomicBool;
        use std::time::{Duration, Instant};

        let dir = std::env::var("FF_PERF_DIR").unwrap_or_else(|_| "/usr".into());
        let out = std::env::var("FF_PERF_OUT").ok();
        let tmp = tempfile::tempdir().unwrap();
        let db = Database::open(&tmp.path().join("perf.db")).unwrap();
        let root = db.with_conn(|c| roots::add_source(c, &dir, None)).unwrap();

        let (cancel, pause) = (AtomicBool::new(false), AtomicBool::new(false));
        let t = Instant::now();
        let WalkOutcome::Completed(r) = walk(std::path::Path::new(&dir), 8, Control { cancel: &cancel, pause: &pause }, Duration::from_millis(500), |_| {}) else {
            panic!()
        };
        let walk_t = t.elapsed();
        let t = Instant::now();
        db.with_conn(|c| super::replace_root_index(c, root.id, &r, 0, |_| {})).unwrap();
        println!(
            "PERF {} files, {} dirs, {} bytes, {} errors | walk {:?} | save {:?}",
            r.files.len(), r.dirs.len(), r.total_bytes, r.error_count, walk_t, t.elapsed()
        );

        db.with_conn(|c| {
            let t = Instant::now();
            let roots = tree::scanned_roots(c)?;
            let dir_id = roots[0].dir_id.unwrap();
            let chart = tree::chart(c, dir_id, &tree::ChartLimits::default())?;
            let listing = tree::list_children(c, dir_id, 2000)?;
            let top = tree::largest_files(c, None, Some(dir_id), 100)?;
            let crumbs = tree::ancestors(c, dir_id)?;
            println!("PERF queries {:?}", t.elapsed());
            if let Some(out) = &out {
                let w = |name: &str, v: String| std::fs::write(format!("{out}/{name}.json"), v).unwrap();
                w("roots", serde_json::to_string(&roots).unwrap());
                w("chart", serde_json::to_string(&chart).unwrap());
                w("listing", serde_json::to_string(&listing).unwrap());
                w("top", serde_json::to_string(&top).unwrap());
                w("crumbs", serde_json::to_string(&crumbs).unwrap());
            }
            Ok(())
        })
        .unwrap();
    }
}
