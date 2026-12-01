//! Module E, part 2: the dry-run planner (`migration_runs` + `migration_items`),
//! run/item queries for View 5 and the CSV report. Planning only reads the
//! index; nothing on disk is touched here. Execution and rollback live in
//! [`crate::migrate`].

use std::collections::{HashMap, HashSet};
use std::io::Write;

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::classify::blueprint::{self, sanitize_segment};
use crate::db::classify::{self as classify_db, facts_from_row, FACT_COLUMNS};
use crate::db::duplicates::{self, csv_field, like_pattern, DuplicateAction};
use crate::db::roots::{self, RootRole};
use crate::db::settings;
use crate::db::tree::Exclusions;
use crate::error::{AppError, AppResult};

const KEY_CONFLICT: &str = "migration.conflict_policy";
const KEY_VERIFY: &str = "migration.verify";
pub const QUARANTINE_FOLDER: &str = "99_Quarantine";

/// What happens when a target file already exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum ConflictPolicy {
    /// Copy under a free name: `Name (2).ext` (default; nothing is overwritten).
    Rename,
    /// Leave the existing file alone and do not copy.
    Skip,
}

impl ConflictPolicy {
    pub fn as_str(self) -> &'static str {
        match self {
            ConflictPolicy::Rename => "RENAME",
            ConflictPolicy::Skip => "SKIP",
        }
    }
    pub fn parse(s: &str) -> Self {
        if s == "SKIP" {
            ConflictPolicy::Skip
        } else {
            ConflictPolicy::Rename
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MigrationOptions {
    pub conflict_policy: ConflictPolicy,
    /// Re-read every copied file and compare its SHA-256 (Copy & Verify).
    pub verify: bool,
}

pub fn get_options(conn: &Connection) -> AppResult<MigrationOptions> {
    Ok(MigrationOptions {
        conflict_policy: settings::get(conn, KEY_CONFLICT)?.map(|s| ConflictPolicy::parse(&s)).unwrap_or(ConflictPolicy::Rename),
        verify: settings::get(conn, KEY_VERIFY)?.map(|s| s != "0").unwrap_or(true),
    })
}

pub fn set_options(conn: &Connection, o: &MigrationOptions) -> AppResult<()> {
    settings::set(conn, KEY_CONFLICT, o.conflict_policy.as_str())?;
    settings::set(conn, KEY_VERIFY, if o.verify { "1" } else { "0" })
}

// ---------------------------------------------------------------------------
// Paths
// ---------------------------------------------------------------------------

fn sep_of(root: &str) -> char {
    if root.starts_with('/') {
        '/'
    } else {
        '\\'
    }
}

/// Joins the target root and a `\`-separated relative path.
pub fn join_target(root: &str, relative: &str) -> String {
    let sep = sep_of(root);
    let base = root.trim_end_matches(sep);
    let rel = relative.replace(['\\', '/'], &sep.to_string());
    if base.is_empty() {
        format!("{sep}{rel}")
    } else {
        format!("{base}{sep}{rel}")
    }
}

/// Windows file names compare case-insensitively.
pub fn path_key(p: &str) -> String {
    if p.starts_with('/') {
        p.to_string()
    } else {
        p.to_lowercase()
    }
}

/// `C:\x\Name.ext` → `C:\x\Name (n).ext`.
pub fn with_suffix(path: &str, n: u32) -> String {
    let sep_at = path.rfind(['\\', '/']).map(|i| i + 1).unwrap_or(0);
    let (dir, name) = path.split_at(sep_at);
    match name.rfind('.') {
        Some(dot) if dot > 0 => format!("{dir}{} ({n}){}", &name[..dot], &name[dot..]),
        _ => format!("{dir}{name} ({n})"),
    }
}

fn relative_to_root<'a>(path: &'a str, root: &str) -> &'a str {
    let sep = sep_of(root);
    let base = root.trim_end_matches(sep);
    if path.len() > base.len() && path_key(&path[..base.len()]) == path_key(base) {
        path[base.len()..].trim_start_matches(sep)
    } else {
        path.trim_start_matches(['\\', '/'])
    }
}

// ---------------------------------------------------------------------------
// Planner
// ---------------------------------------------------------------------------

struct Planned {
    file_id: i64,
    source_path: String,
    target_path: String,
    size: i64,
    modified_at: Option<i64>,
    category: String,
    action: &'static str,
    plan_status: &'static str,
    link_to: Option<String>,
}

struct Reserved {
    /// Target paths already in the index (files below the target root).
    existing: HashSet<String>,
    /// Target paths taken by earlier items of this plan.
    planned: HashSet<String>,
}

impl Reserved {
    /// Free path for `wanted`: `(path, renamed_by_suffix, conflicted_with_existing)`.
    fn claim(&mut self, wanted: &str, policy: ConflictPolicy) -> (String, bool, bool) {
        let k = path_key(wanted);
        let conflict = self.existing.contains(&k);
        if !conflict && !self.planned.contains(&k) {
            self.planned.insert(k);
            return (wanted.to_string(), false, false);
        }
        if conflict && policy == ConflictPolicy::Skip {
            return (wanted.to_string(), false, true);
        }
        let mut n = 2;
        loop {
            let candidate = with_suffix(wanted, n);
            let ck = path_key(&candidate);
            if !self.existing.contains(&ck) && !self.planned.contains(&ck) {
                self.planned.insert(ck);
                return (candidate, true, conflict);
            }
            n += 1;
        }
    }
}

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// Builds a new plan from the current index, blueprint and settings and
/// returns its id. Earlier plans that were never executed are replaced.
pub fn plan(conn: &mut Connection, options: &MigrationOptions) -> AppResult<i64> {
    let all_roots = roots::list_roots(conn)?;
    let target = all_roots
        .iter()
        .find(|r| r.role == RootRole::Target)
        .cloned()
        .ok_or_else(|| AppError::Validation("Kein Ziel-Tresor festgelegt. Bitte unter „Laufwerke & Scan“ ein Ziel wählen.".into()))?;
    if !all_roots.iter().any(|r| r.role == RootRole::Source) {
        return Err(AppError::Validation("Keine Quelle angelegt.".into()));
    }
    let bp = classify_db::get_blueprint(conn)?;
    blueprint::validate(&bp).map_err(AppError::Validation)?;
    let categories = classify_db::get_settings(conn)?.categories;
    let dup_action = duplicates::get_action(conn)?;
    let exclusions = Exclusions::load(conn)?;
    let names = classify_db::root_names(conn)?;
    let root_by_id: HashMap<i64, &roots::Root> = all_roots.iter().map(|r| (r.id, r)).collect();

    let mut reserved = Reserved { existing: HashSet::new(), planned: HashSet::new() };
    {
        let mut st = conn.prepare("SELECT path FROM files WHERE root_id = ?1")?;
        let rows = st.query_map([target.id], |r| r.get::<_, String>(0))?;
        for p in rows {
            reserved.existing.insert(path_key(&p?));
        }
    }

    // Keepers first (by source priority), then duplicates, so a duplicate can
    // refer to its keeper's planned target.
    let sql = format!(
        "SELECT {FACT_COLUMNS}, f.is_duplicate, f.duplicate_of_file_id
         FROM files f JOIN roots r ON r.id = f.root_id
         WHERE r.role = 'SOURCE' OR f.is_duplicate = 0
         ORDER BY f.is_duplicate, r.role = 'TARGET' DESC, r.priority, f.path"
    );
    let mut items: Vec<Planned> = Vec::new();
    // file id → target path of the copy that will exist after the run (or
    // already exists in the target vault).
    let mut final_of: HashMap<i64, String> = HashMap::new();
    {
        let mut st = conn.prepare(&sql)?;
        let mut rows = st.query([])?;
        while let Some(r) = rows.next()? {
            let (id, path, size, facts) = facts_from_row(r, &names)?;
            let root_id: i64 = r.get(1)?;
            let modified_at: Option<i64> = r.get(6)?;
            let is_duplicate: bool = r.get(14)?;
            let keeper: Option<i64> = r.get(15)?;
            let Some(root) = root_by_id.get(&root_id) else { continue };

            if root.role == RootRole::Target {
                // Already in the vault: nothing to do, but duplicates in the
                // sources may point here.
                final_of.insert(id, path);
                continue;
            }
            let base = Planned {
                file_id: id,
                source_path: path.clone(),
                target_path: String::new(),
                size,
                modified_at,
                category: String::new(),
                action: "COPY",
                plan_status: "NEW",
                link_to: None,
            };
            if exclusions.covers(&path) {
                items.push(Planned { action: "EXCLUDED", plan_status: "EXCLUDED", category: "Ausgeschlossen".into(), ..base });
                continue;
            }
            if is_duplicate {
                let keeper_target = keeper.and_then(|k| final_of.get(&k).cloned());
                let item = match dup_action {
                    DuplicateAction::Quarantine => {
                        let rel: Vec<String> = relative_to_root(&path, &root.path)
                            .split(['\\', '/'])
                            .map(sanitize_segment)
                            .filter(|s| !s.is_empty())
                            .collect();
                        let wanted = join_target(
                            &target.path,
                            &format!("{QUARANTINE_FOLDER}\\{}\\{}", sanitize_segment(&root.display_name), rel.join("\\")),
                        );
                        let (t, renamed, conflict) = reserved.claim(&wanted, options.conflict_policy);
                        let skip = conflict && options.conflict_policy == ConflictPolicy::Skip;
                        Planned {
                            target_path: t,
                            category: QUARANTINE_FOLDER.into(),
                            action: if skip { "SKIP_CONFLICT" } else { "COPY" },
                            plan_status: if conflict { "CONFLICT" } else if renamed { "RENAMED" } else { "DUPLICATE" },
                            ..base
                        }
                    }
                    DuplicateAction::Hardlink => match keeper_target {
                        Some(kt) => {
                            // Same folder as the kept copy, own file name.
                            let sep = sep_of(&target.path);
                            let dir = kt.rsplit_once(sep).map(|(d, _)| d.to_string()).unwrap_or_default();
                            let wanted = format!("{dir}{sep}{}", sanitize_segment(&facts.filename));
                            if path_key(&wanted) == path_key(&kt) {
                                Planned { target_path: kt, category: "Duplikate".into(), action: "SKIP_DUPLICATE", plan_status: "DUPLICATE", ..base }
                            } else {
                                let (t, _, conflict) = reserved.claim(&wanted, options.conflict_policy);
                                let skip = conflict && options.conflict_policy == ConflictPolicy::Skip;
                                Planned {
                                    target_path: t,
                                    category: "Duplikate".into(),
                                    action: if skip { "SKIP_CONFLICT" } else { "HARDLINK" },
                                    plan_status: if conflict { "CONFLICT" } else { "DUPLICATE" },
                                    link_to: Some(kt),
                                    ..base
                                }
                            }
                        }
                        None => Planned { category: "Duplikate".into(), action: "SKIP_DUPLICATE", plan_status: "DUPLICATE", ..base },
                    },
                    DuplicateAction::Skip => Planned {
                        target_path: keeper_target.unwrap_or_default(),
                        category: "Duplikate".into(),
                        action: "SKIP_DUPLICATE",
                        plan_status: "DUPLICATE",
                        ..base
                    },
                };
                items.push(item);
                continue;
            }

            let t = blueprint::target_for(&bp, &categories, &facts);
            let category = t.relative_path.split('\\').next().unwrap_or_default().to_string();
            let wanted = join_target(&target.path, &t.relative_path);
            let (target_path, suffixed, conflict) = reserved.claim(&wanted, options.conflict_policy);
            let skip = conflict && options.conflict_policy == ConflictPolicy::Skip;
            if !skip {
                final_of.insert(id, target_path.clone());
            }
            items.push(Planned {
                target_path,
                category,
                action: if skip { "SKIP_CONFLICT" } else { "COPY" },
                plan_status: if conflict {
                    "CONFLICT"
                } else if suffixed || t.renamed {
                    "RENAMED"
                } else {
                    "NEW"
                },
                ..base
            });
        }
    }

    let tx = conn.transaction()?;
    tx.execute("DELETE FROM migration_runs WHERE status = 'SIMULATED'", [])?;
    tx.execute(
        "INSERT INTO migration_runs (created_at, status, target_root, conflict_policy, duplicate_action, verify)
         VALUES (?1, 'SIMULATED', ?2, ?3, ?4, ?5)",
        params![now(), target.path, options.conflict_policy.as_str(), dup_action.as_str(), options.verify],
    )?;
    let run_id = tx.last_insert_rowid();
    {
        let mut ins = tx.prepare(
            "INSERT INTO migration_items
             (run_id, source_file_id, source_path, target_path, size_bytes, modified_at, category, action, plan_status, link_to)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        )?;
        for i in &items {
            ins.execute(params![
                run_id,
                i.file_id,
                i.source_path,
                i.target_path,
                i.size,
                i.modified_at,
                i.category,
                i.action,
                i.plan_status,
                i.link_to
            ])?;
        }
    }
    tx.execute(
        "UPDATE migration_runs SET
            total_files = (SELECT COUNT(*) FROM migration_items WHERE run_id = ?1),
            copy_files = (SELECT COUNT(*) FROM migration_items WHERE run_id = ?1 AND action IN ('COPY','HARDLINK')),
            copy_bytes = (SELECT COALESCE(SUM(size_bytes),0) FROM migration_items WHERE run_id = ?1 AND action = 'COPY'),
            skipped_duplicates = (SELECT COUNT(*) FROM migration_items WHERE run_id = ?1 AND plan_status = 'DUPLICATE' AND action != 'COPY'),
            duplicate_bytes = (SELECT COALESCE(SUM(size_bytes),0) FROM migration_items WHERE run_id = ?1 AND plan_status = 'DUPLICATE' AND action != 'COPY')
         WHERE id = ?1",
        [run_id],
    )?;
    tx.commit()?;
    Ok(run_id)
}

// ---------------------------------------------------------------------------
// Runs
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunRow {
    pub id: i64,
    pub created_at: i64,
    pub started_at: Option<i64>,
    pub completed_at: Option<i64>,
    pub status: String,
    pub target_root: String,
    pub conflict_policy: String,
    pub duplicate_action: String,
    pub verify: bool,
    pub total_files: i64,
    pub copy_files: i64,
    pub copy_bytes: i64,
    pub copied_files: i64,
    pub bytes_transferred: i64,
    pub skipped_duplicates: i64,
    pub duplicate_bytes: i64,
    pub error_count: i64,
    pub message: Option<String>,
}

const RUN_COLUMNS: &str = "id, created_at, started_at, completed_at, status, target_root, conflict_policy, duplicate_action, verify, \
     total_files, copy_files, copy_bytes, copied_files, bytes_transferred, skipped_duplicates, duplicate_bytes, error_count, message";

fn run_from_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<RunRow> {
    Ok(RunRow {
        id: r.get(0)?,
        created_at: r.get(1)?,
        started_at: r.get(2)?,
        completed_at: r.get(3)?,
        status: r.get(4)?,
        target_root: r.get(5)?,
        conflict_policy: r.get(6)?,
        duplicate_action: r.get(7)?,
        verify: r.get(8)?,
        total_files: r.get(9)?,
        copy_files: r.get(10)?,
        copy_bytes: r.get(11)?,
        copied_files: r.get(12)?,
        bytes_transferred: r.get(13)?,
        skipped_duplicates: r.get(14)?,
        duplicate_bytes: r.get(15)?,
        error_count: r.get(16)?,
        message: r.get(17)?,
    })
}

pub fn get_run(conn: &Connection, id: i64) -> AppResult<RunRow> {
    conn.query_row(&format!("SELECT {RUN_COLUMNS} FROM migration_runs WHERE id = ?1"), [id], run_from_row)
        .optional()?
        .ok_or_else(|| AppError::NotFound(format!("Lauf #{id} existiert nicht.")))
}

pub fn list_runs(conn: &Connection) -> AppResult<Vec<RunRow>> {
    let mut st = conn.prepare(&format!("SELECT {RUN_COLUMNS} FROM migration_runs ORDER BY id DESC LIMIT 50"))?;
    let rows = st.query_map([], run_from_row)?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// A run that was still RUNNING when the app closed is resumable.
pub fn mark_interrupted(conn: &Connection) -> AppResult<()> {
    conn.execute(
        "UPDATE migration_runs SET status = 'INTERRUPTED', message = 'Beim letzten Beenden unterbrochen' WHERE status = 'RUNNING'",
        [],
    )?;
    Ok(())
}

pub fn set_run_status(conn: &Connection, id: i64, status: &str, message: Option<&str>) -> AppResult<()> {
    let done = matches!(status, "COMPLETED" | "FAILED" | "ROLLED_BACK" | "INTERRUPTED");
    conn.execute(
        "UPDATE migration_runs SET status = ?2, message = ?3,
            started_at = COALESCE(started_at, CASE WHEN ?2 = 'RUNNING' THEN ?4 END),
            completed_at = CASE WHEN ?5 THEN ?4 ELSE completed_at END
         WHERE id = ?1",
        params![id, status, message, now(), done],
    )?;
    Ok(())
}

pub fn refresh_run_counts(conn: &Connection, id: i64) -> AppResult<()> {
    conn.execute(
        "UPDATE migration_runs SET
            copied_files = (SELECT COUNT(*) FROM migration_items WHERE run_id = ?1 AND status = 'DONE' AND action IN ('COPY','HARDLINK')),
            bytes_transferred = (SELECT COALESCE(SUM(size_bytes),0) FROM migration_items WHERE run_id = ?1 AND status = 'DONE' AND action = 'COPY'),
            error_count = (SELECT COUNT(*) FROM migration_items WHERE run_id = ?1 AND status = 'ERROR')
         WHERE id = ?1",
        [id],
    )?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Summary of a plan (KPIs, breakdown, warnings)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CategoryTotal {
    pub category: String,
    pub files: i64,
    pub bytes: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StatusTotal {
    pub key: String,
    pub files: i64,
    pub bytes: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanSummary {
    pub run: RunRow,
    pub by_category: Vec<CategoryTotal>,
    pub by_plan_status: Vec<StatusTotal>,
    pub by_status: Vec<StatusTotal>,
    pub excluded_files: i64,
    pub conflicts: i64,
    /// Free space on the target volume, if known.
    pub target_free_bytes: Option<u64>,
    /// A scan finished after this plan was made: paths may be stale.
    pub stale: bool,
    /// Unique files the classifier has not seen yet (land in "Unbekannt").
    pub unclassified: i64,
    /// No duplicate search has run: duplicates would be copied too.
    pub dedupe_missing: bool,
}

fn totals(conn: &Connection, sql: &str, id: i64) -> AppResult<Vec<StatusTotal>> {
    let mut st = conn.prepare(sql)?;
    let rows = st.query_map([id], |r| Ok(StatusTotal { key: r.get(0)?, files: r.get(1)?, bytes: r.get(2)? }))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub fn summary(conn: &Connection, id: i64, target_free_bytes: Option<u64>) -> AppResult<PlanSummary> {
    let run = get_run(conn, id)?;
    let mut st = conn.prepare(
        "SELECT category, COUNT(*), COALESCE(SUM(size_bytes),0) FROM migration_items
         WHERE run_id = ?1 AND action IN ('COPY','HARDLINK') GROUP BY category ORDER BY 3 DESC",
    )?;
    let by_category = st
        .query_map([id], |r| Ok(CategoryTotal { category: r.get(0)?, files: r.get(1)?, bytes: r.get(2)? }))?
        .collect::<Result<_, _>>()?;
    let by_plan_status = totals(
        conn,
        "SELECT plan_status, COUNT(*), COALESCE(SUM(size_bytes),0) FROM migration_items WHERE run_id = ?1 GROUP BY 1 ORDER BY 2 DESC",
        id,
    )?;
    let by_status = totals(
        conn,
        "SELECT status, COUNT(*), COALESCE(SUM(size_bytes),0) FROM migration_items WHERE run_id = ?1 GROUP BY 1 ORDER BY 2 DESC",
        id,
    )?;
    let count = |k: &str| by_plan_status.iter().find(|s| s.key == k).map(|s| s.files).unwrap_or(0);
    let last_scan: Option<i64> = conn.query_row("SELECT MAX(last_scan_at) FROM roots", [], |r| r.get(0))?;
    let unclassified: i64 = conn.query_row(
        "SELECT COUNT(*) FROM files f JOIN roots r ON r.id = f.root_id WHERE r.role = 'SOURCE' AND f.is_duplicate = 0 AND f.classified_at IS NULL",
        [],
        |r| r.get(0),
    )?;
    Ok(PlanSummary {
        excluded_files: count("EXCLUDED"),
        conflicts: count("CONFLICT"),
        by_category,
        by_plan_status: by_plan_status.clone(),
        by_status,
        target_free_bytes,
        stale: run.status == "SIMULATED" && last_scan.is_some_and(|t| t > run.created_at),
        unclassified,
        dedupe_missing: settings::get(conn, duplicates::SETTING_LAST_RUN)?.is_none(),
        run,
    })
}

// ---------------------------------------------------------------------------
// Items (virtualized table)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemFilter {
    pub run_id: i64,
    /// NEW, RENAMED, CONFLICT, DUPLICATE, EXCLUDED
    pub plan_status: Option<String>,
    /// PENDING, DONE, SKIPPED, ERROR, ROLLED_BACK
    pub status: Option<String>,
    pub search: Option<String>,
    #[serde(default)]
    pub offset: i64,
    pub limit: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemRow {
    pub id: i64,
    pub source_path: String,
    pub target_path: String,
    pub size_bytes: i64,
    pub category: String,
    pub action: String,
    pub plan_status: String,
    pub status: String,
    pub message: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemPage {
    pub total: i64,
    pub items: Vec<ItemRow>,
}

pub fn list_items(conn: &Connection, f: &ItemFilter) -> AppResult<ItemPage> {
    let mut where_ = String::from("run_id = :run");
    if f.plan_status.as_deref().is_some_and(|s| !s.is_empty()) {
        where_.push_str(" AND plan_status = :plan");
    }
    if f.status.as_deref().is_some_and(|s| !s.is_empty()) {
        where_.push_str(" AND status = :status");
    }
    let search = f.search.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(like_pattern);
    if search.is_some() {
        where_.push_str(" AND (source_path LIKE :q ESCAPE '!' OR target_path LIKE :q ESCAPE '!')");
    }
    let mut named: Vec<(&str, &dyn rusqlite::ToSql)> = vec![(":run", &f.run_id)];
    if f.plan_status.as_deref().is_some_and(|s| !s.is_empty()) {
        named.push((":plan", f.plan_status.as_ref().unwrap()));
    }
    if f.status.as_deref().is_some_and(|s| !s.is_empty()) {
        named.push((":status", f.status.as_ref().unwrap()));
    }
    if let Some(q) = &search {
        named.push((":q", q));
    }
    let total: i64 = conn.query_row(&format!("SELECT COUNT(*) FROM migration_items WHERE {where_}"), named.as_slice(), |r| r.get(0))?;
    let limit = f.limit.unwrap_or(200).clamp(1, 2000);
    let offset = f.offset.max(0);
    let mut st = conn.prepare(&format!(
        "SELECT id, source_path, target_path, size_bytes, category, action, plan_status, status, message
         FROM migration_items WHERE {where_} ORDER BY id LIMIT {limit} OFFSET {offset}"
    ))?;
    let items = st
        .query_map(named.as_slice(), |r| {
            Ok(ItemRow {
                id: r.get(0)?,
                source_path: r.get(1)?,
                target_path: r.get(2)?,
                size_bytes: r.get(3)?,
                category: r.get(4)?,
                action: r.get(5)?,
                plan_status: r.get(6)?,
                status: r.get(7)?,
                message: r.get(8)?,
            })
        })?
        .collect::<Result<_, _>>()?;
    Ok(ItemPage { total, items })
}

/// CSV report of one run (UTF-8 with BOM, `;`-separated for Excel).
pub fn export_csv(conn: &Connection, run_id: i64, out: &std::path::Path) -> AppResult<u64> {
    get_run(conn, run_id)?;
    let mut st = conn.prepare(
        "SELECT source_path, target_path, category, plan_status, action, status, size_bytes, COALESCE(sha256,''), COALESCE(message,'')
         FROM migration_items WHERE run_id = ?1 ORDER BY id",
    )?;
    let mut file = std::io::BufWriter::new(std::fs::File::create(out)?);
    file.write_all("\u{feff}".as_bytes())?;
    writeln!(file, "quelle;ziel;kategorie;plan;aktion;status;groesse_bytes;sha256;meldung")?;
    let mut rows = st.query([run_id])?;
    let mut n = 0u64;
    while let Some(r) = rows.next()? {
        let s = |i: usize| -> rusqlite::Result<String> { r.get::<_, String>(i) };
        writeln!(
            file,
            "{};{};{};{};{};{};{};{};{}",
            csv_field(&s(0)?),
            csv_field(&s(1)?),
            csv_field(&s(2)?),
            s(3)?,
            s(4)?,
            s(5)?,
            r.get::<_, i64>(6)?,
            s(7)?,
            csv_field(&s(8)?)
        )?;
        n += 1;
    }
    file.flush()?;
    Ok(n)
}

pub fn delete_run(conn: &Connection, id: i64) -> AppResult<()> {
    let run = get_run(conn, id)?;
    if run.status != "SIMULATED" && run.status != "ROLLED_BACK" {
        return Err(AppError::Validation(
            "Nur Dry-Runs und rückgängig gemachte Läufe können gelöscht werden. Ausgeführte Läufe bleiben für das Rückgängigmachen im Verlauf.".into(),
        ));
    }
    conn.execute("DELETE FROM migration_runs WHERE id = ?1", [id])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_helpers() {
        assert_eq!(join_target("F:\\", "01_Bilder\\a.jpg"), "F:\\01_Bilder\\a.jpg");
        assert_eq!(join_target("F:\\Archiv", "a\\b.txt"), "F:\\Archiv\\a\\b.txt");
        assert_eq!(join_target("/mnt/t", "a\\b.txt"), "/mnt/t/a/b.txt");
        assert_eq!(with_suffix("F:\\a\\Bild.jpg", 2), "F:\\a\\Bild (2).jpg");
        assert_eq!(with_suffix("F:\\a\\README", 3), "F:\\a\\README (3)");
        assert_eq!(with_suffix("/x/.hidden", 2), "/x/.hidden (2)");
        assert_eq!(relative_to_root("D:\\BackUp1\\Fotos\\a.jpg", "d:\\backup1"), "Fotos\\a.jpg");
        assert_eq!(relative_to_root("D:\\x.jpg", "D:\\"), "x.jpg");
    }

    #[test]
    fn claim_renames_and_skips() {
        let mut r = Reserved { existing: ["f:\\a\\x.jpg".to_string()].into(), planned: HashSet::new() };
        assert_eq!(r.claim("F:\\a\\y.jpg", ConflictPolicy::Rename), ("F:\\a\\y.jpg".into(), false, false));
        assert_eq!(r.claim("F:\\a\\Y.JPG", ConflictPolicy::Rename), ("F:\\a\\Y (2).JPG".into(), true, false));
        assert_eq!(r.claim("F:\\a\\x.jpg", ConflictPolicy::Rename), ("F:\\a\\x (2).jpg".into(), true, true));
        assert_eq!(r.claim("F:\\a\\x.jpg", ConflictPolicy::Skip), ("F:\\a\\x.jpg".into(), false, true));
    }
}
