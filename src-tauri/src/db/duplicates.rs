//! Duplicate groups in the index: candidate selection for the hash stages,
//! priority resolution (which copy is kept), summaries, group listing,
//! keeper overrides and the CSV report.

use std::collections::HashMap;
use std::io::Write;

use rusqlite::{params, params_from_iter, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::db::settings;
use crate::error::{AppError, AppResult};

pub const SETTING_ACTION: &str = "duplicates.action";
pub const SETTING_LAST_RUN: &str = "duplicates.last_run";

/// What happens to duplicates during consolidation (executed in Phase 5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum DuplicateAction {
    /// Do not copy duplicates (default; listed in duplicates_report.csv).
    Skip,
    /// Copy duplicates into `99_Quarantine` on the target.
    Quarantine,
    /// Replace duplicates with NTFS hardlinks when on the same volume.
    Hardlink,
}

impl DuplicateAction {
    pub fn as_str(self) -> &'static str {
        match self {
            DuplicateAction::Skip => "SKIP",
            DuplicateAction::Quarantine => "QUARANTINE",
            DuplicateAction::Hardlink => "HARDLINK",
        }
    }
    fn parse(s: &str) -> Self {
        match s {
            "QUARANTINE" => DuplicateAction::Quarantine,
            "HARDLINK" => DuplicateAction::Hardlink,
            _ => DuplicateAction::Skip,
        }
    }
}

pub fn get_action(conn: &Connection) -> AppResult<DuplicateAction> {
    Ok(settings::get(conn, SETTING_ACTION)?
        .map(|s| DuplicateAction::parse(&s))
        .unwrap_or(DuplicateAction::Skip))
}

pub fn set_action(conn: &Connection, action: DuplicateAction) -> AppResult<()> {
    settings::set(conn, SETTING_ACTION, action.as_str())
}

// ---------------------------------------------------------------------------
// Candidates for the hash stages
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct Candidate {
    pub id: i64,
    pub path: String,
    pub size: u64,
}

fn read_candidates(conn: &Connection, sql: &str, min_size: u64) -> AppResult<Vec<Candidate>> {
    let mut stmt = conn.prepare(sql)?;
    let rows = stmt.query_map([min_size as i64], |r| {
        Ok(Candidate {
            id: r.get(0)?,
            path: r.get(1)?,
            size: r.get::<_, i64>(2)? as u64,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Stage 1 + 2 input: files whose size occurs more than once and that have
/// no partial hash yet. Returns (all size-collision files, those to hash).
pub fn size_collisions(conn: &Connection, min_size: u64) -> AppResult<(u64, Vec<Candidate>)> {
    let total: i64 = conn.query_row(
        "SELECT COUNT(*) FROM files WHERE size_bytes >= ?1 AND size_bytes IN
             (SELECT size_bytes FROM files WHERE size_bytes >= ?1 GROUP BY size_bytes HAVING COUNT(*) > 1)",
        [min_size as i64],
        |r| r.get(0),
    )?;
    let todo = read_candidates(
        conn,
        "SELECT id, path, size_bytes FROM files
         WHERE partial_hash IS NULL AND size_bytes >= ?1 AND size_bytes IN
             (SELECT size_bytes FROM files WHERE size_bytes >= ?1 GROUP BY size_bytes HAVING COUNT(*) > 1)
         ORDER BY root_id, path",
        min_size,
    )?;
    Ok((total as u64, todo))
}

/// Stage 3 input: files sharing size and partial hash that have no SHA-256 yet.
pub fn partial_collisions(conn: &Connection, min_size: u64) -> AppResult<Vec<Candidate>> {
    read_candidates(
        conn,
        "SELECT f.id, f.path, f.size_bytes FROM files f
         JOIN (SELECT size_bytes, partial_hash FROM files
               WHERE partial_hash IS NOT NULL AND size_bytes >= ?1
               GROUP BY size_bytes, partial_hash HAVING COUNT(*) > 1) g
           ON g.size_bytes = f.size_bytes AND g.partial_hash = f.partial_hash
         WHERE f.sha256_hash IS NULL
         -- Copies of the same content are hashed at about the same time on
         -- every drive, so groups complete (and show up) continuously, and
         -- the largest savings come first.
         ORDER BY f.size_bytes DESC, f.partial_hash, f.path",
        min_size,
    )
}

pub fn store_partial_hashes(conn: &mut Connection, hashes: &[(i64, String)]) -> AppResult<()> {
    let tx = conn.transaction()?;
    {
        let mut stmt = tx.prepare("UPDATE files SET partial_hash = ?1 WHERE id = ?2")?;
        for (id, h) in hashes {
            stmt.execute(params![h, id])?;
        }
    }
    tx.commit()?;
    Ok(())
}

pub fn store_full_hashes(conn: &mut Connection, hashes: &[(i64, String)]) -> AppResult<()> {
    let tx = conn.transaction()?;
    {
        let mut stmt = tx.prepare("UPDATE files SET sha256_hash = ?1 WHERE id = ?2")?;
        for (id, h) in hashes {
            stmt.execute(params![h, id])?;
        }
    }
    tx.commit()?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Priority resolution
// ---------------------------------------------------------------------------

#[derive(Debug)]
struct Member {
    id: i64,
    path: String,
    is_target: bool,
    priority: i64,
    exif_date: Option<String>,
    modified: Option<i64>,
}

/// Sort key: user override, then target vault (already consolidated), then
/// source priority (1 first), then earliest EXIF date, then oldest
/// modification time, then shortest path, then id.
fn pick_keeper(members: &[Member], override_path: Option<&str>) -> usize {
    if let Some(p) = override_path {
        if let Some(i) = members.iter().position(|m| m.path == p) {
            return i;
        }
    }
    let mut best = 0;
    for i in 1..members.len() {
        let (a, b) = (&members[i], &members[best]);
        let ka = (
            !a.is_target,
            a.priority,
            a.exif_date.is_none(),
            a.exif_date.clone(),
            a.modified.is_none(),
            a.modified,
            a.path.len(),
            a.id,
        );
        let kb = (
            !b.is_target,
            b.priority,
            b.exif_date.is_none(),
            b.exif_date.clone(),
            b.modified.is_none(),
            b.modified,
            b.path.len(),
            b.id,
        );
        if ka < kb {
            best = i;
        }
    }
    best
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolveResult {
    pub groups: i64,
    pub duplicate_files: i64,
    pub reclaimable_bytes: i64,
}

/// Recomputes `is_duplicate` / `duplicate_of_file_id` for every file from the
/// stored SHA-256 hashes. Pure SQL + memory, no disk access.
pub fn resolve_all(conn: &mut Connection) -> AppResult<ResolveResult> {
    let tx = conn.transaction()?;
    tx.execute(
        "UPDATE files SET is_duplicate = 0, duplicate_of_file_id = NULL
         WHERE is_duplicate <> 0 OR duplicate_of_file_id IS NOT NULL",
        [],
    )?;

    let overrides: HashMap<String, String> = {
        let mut stmt = tx.prepare("SELECT sha256_hash, path FROM duplicate_keepers")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        rows.collect::<Result<_, _>>()?
    };

    let mut result = ResolveResult::default();
    {
        let mut stmt = tx.prepare(
            "SELECT f.sha256_hash, f.id, f.path, r.role = 'TARGET', r.priority, f.exif_date, f.modified_at, f.size_bytes
             FROM files f JOIN roots r ON r.id = f.root_id
             WHERE f.sha256_hash IN (SELECT sha256_hash FROM files WHERE sha256_hash IS NOT NULL
                                     GROUP BY sha256_hash HAVING COUNT(*) > 1)
             ORDER BY f.sha256_hash",
        )?;
        let mut update = tx.prepare("UPDATE files SET is_duplicate = 1, duplicate_of_file_id = ?1 WHERE id = ?2")?;

        let mut rows = stmt.query([])?;
        let mut current: Option<String> = None;
        let mut members: Vec<Member> = Vec::new();
        let mut size = 0i64;

        let mut flush = |sha: &str, members: &mut Vec<Member>, size: i64, result: &mut ResolveResult| -> AppResult<()> {
            if members.len() > 1 {
                let keep = pick_keeper(members, overrides.get(sha).map(String::as_str));
                let keeper_id = members[keep].id;
                for (i, m) in members.iter().enumerate() {
                    if i != keep {
                        update.execute(params![keeper_id, m.id])?;
                    }
                }
                result.groups += 1;
                result.duplicate_files += members.len() as i64 - 1;
                result.reclaimable_bytes += size * (members.len() as i64 - 1);
            }
            members.clear();
            Ok(())
        };

        while let Some(r) = rows.next()? {
            let sha: String = r.get(0)?;
            if current.as_deref() != Some(sha.as_str()) {
                if let Some(prev) = current.take() {
                    flush(&prev, &mut members, size, &mut result)?;
                }
                current = Some(sha);
            }
            size = r.get(7)?;
            members.push(Member {
                id: r.get(1)?,
                path: r.get(2)?,
                is_target: r.get(3)?,
                priority: r.get(4)?,
                exif_date: r.get(5)?,
                modified: r.get(6)?,
            });
        }
        if let Some(prev) = current.take() {
            flush(&prev, &mut members, size, &mut result)?;
        }
    }
    tx.commit()?;
    Ok(result)
}

/// Clears duplicate links that point at files of `root_id`, so those rows
/// can be deleted (rescan, root removal) without breaking the foreign key.
/// Call [`resolve_all`] afterwards to rebuild the groups.
pub fn detach_root(conn: &Connection, root_id: i64) -> AppResult<()> {
    conn.execute(
        "UPDATE files SET is_duplicate = 0, duplicate_of_file_id = NULL
         WHERE duplicate_of_file_id IN (SELECT id FROM files WHERE root_id = ?1)",
        [root_id],
    )?;
    Ok(())
}

/// Makes `file_id` the kept copy of its group and re-resolves.
pub fn set_keeper(conn: &mut Connection, file_id: i64) -> AppResult<ResolveResult> {
    let (sha, path): (Option<String>, String) = conn
        .query_row("SELECT sha256_hash, path FROM files WHERE id = ?1", [file_id], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?
        .ok_or_else(|| AppError::NotFound(format!("Datei #{file_id} ist nicht im Index.")))?;
    let sha = sha.ok_or_else(|| AppError::Validation("Diese Datei gehört zu keiner Duplikatgruppe.".into()))?;
    conn.execute(
        "INSERT INTO duplicate_keepers (sha256_hash, path) VALUES (?1, ?2)
         ON CONFLICT(sha256_hash) DO UPDATE SET path = excluded.path",
        params![sha, path],
    )?;
    resolve_all(conn)
}

// ---------------------------------------------------------------------------
// Summary and listing
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RootDuplicates {
    pub root_id: i64,
    pub display_name: String,
    pub role: String,
    pub total_files: i64,
    pub total_bytes: i64,
    /// Files in this root that are redundant copies.
    pub duplicate_files: i64,
    pub duplicate_bytes: i64,
    /// Files in this root that have a hash (were compared).
    pub hashed_files: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DuplicateSummary {
    pub groups: i64,
    pub duplicate_files: i64,
    pub reclaimable_bytes: i64,
    /// Groups with copies on more than one root.
    pub cross_root_groups: i64,
    pub cross_root_bytes: i64,
    pub roots: Vec<RootDuplicates>,
    pub action: DuplicateAction,
    /// JSON of the last finished run (see dedupe::DedupeFinished), if any.
    pub last_run: Option<serde_json::Value>,
}

pub fn summary(conn: &Connection) -> AppResult<DuplicateSummary> {
    let (groups, cross_groups, cross_bytes): (i64, i64, i64) = conn.query_row(
        "SELECT COUNT(*), COALESCE(SUM(roots > 1), 0), COALESCE(SUM(CASE WHEN roots > 1 THEN size * (n - 1) ELSE 0 END), 0)
         FROM (SELECT MAX(size_bytes) size, COUNT(*) n, COUNT(DISTINCT root_id) roots
               FROM files WHERE sha256_hash IS NOT NULL GROUP BY sha256_hash HAVING COUNT(*) > 1)",
        [],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    let (dup_files, dup_bytes): (i64, i64) = conn.query_row(
        "SELECT COUNT(*), COALESCE(SUM(size_bytes), 0) FROM files WHERE is_duplicate = 1",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let roots = {
        let mut stmt = conn.prepare(
            "SELECT r.id, COALESCE(r.label, r.path), r.role,
                    COUNT(f.id), COALESCE(SUM(f.size_bytes), 0),
                    COALESCE(SUM(f.is_duplicate), 0),
                    COALESCE(SUM(CASE WHEN f.is_duplicate = 1 THEN f.size_bytes ELSE 0 END), 0),
                    COALESCE(SUM(f.sha256_hash IS NOT NULL), 0)
             FROM roots r LEFT JOIN files f ON f.root_id = r.id
             GROUP BY r.id
             ORDER BY CASE r.role WHEN 'SOURCE' THEN 0 ELSE 1 END, r.priority, r.id",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(RootDuplicates {
                root_id: r.get(0)?,
                display_name: r.get(1)?,
                role: r.get(2)?,
                total_files: r.get(3)?,
                total_bytes: r.get(4)?,
                duplicate_files: r.get(5)?,
                duplicate_bytes: r.get(6)?,
                hashed_files: r.get(7)?,
            })
        })?;
        let mut list = rows.collect::<Result<Vec<_>, _>>()?;
        let names = root_names(conn)?;
        for r in &mut list {
            if let Some(n) = names.get(&r.root_id) {
                r.display_name = n.clone();
            }
        }
        list
    };
    let last_run = settings::get(conn, SETTING_LAST_RUN)?.and_then(|s| serde_json::from_str(&s).ok());
    Ok(DuplicateSummary {
        groups,
        duplicate_files: dup_files,
        reclaimable_bytes: dup_bytes,
        cross_root_groups: cross_groups,
        cross_root_bytes: cross_bytes,
        roots,
        action: get_action(conn)?,
        last_run,
    })
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DuplicateFile {
    pub id: i64,
    pub root_id: i64,
    pub root_name: String,
    pub role: String,
    pub priority: i64,
    pub path: String,
    pub modified_at: Option<i64>,
    pub is_keeper: bool,
    pub keeper_chosen_by_user: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DuplicateGroup {
    pub sha256: String,
    pub size_bytes: i64,
    pub file_count: i64,
    pub root_count: i64,
    pub wasted_bytes: i64,
    pub files: Vec<DuplicateFile>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupPage {
    pub total: i64,
    pub groups: Vec<DuplicateGroup>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupFilter {
    #[serde(default)]
    pub cross_root_only: bool,
    pub root_id: Option<i64>,
    pub search: Option<String>,
    #[serde(default)]
    pub min_size: i64,
    #[serde(default)]
    pub offset: i64,
    pub limit: Option<i64>,
}

/// Root id → display name (label or derived from the path, as in View 1).
fn root_names(conn: &Connection) -> AppResult<HashMap<i64, String>> {
    Ok(crate::db::roots::list_roots(conn)?
        .into_iter()
        .map(|r| (r.id, r.display_name))
        .collect())
}

pub(crate) fn like_pattern(search: &str) -> String {
    let escaped = search.replace('!', "!!").replace('%', "!%").replace('_', "!_");
    format!("%{escaped}%")
}

pub fn list_groups(conn: &Connection, filter: &GroupFilter) -> AppResult<GroupPage> {
    let search = filter.search.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(like_pattern);
    let limit = filter.limit.unwrap_or(100).clamp(1, 1000);
    let where_sql = "WHERE (?1 = 0 OR g.roots > 1)
          AND g.size >= ?2
          AND (?3 IS NULL OR EXISTS (SELECT 1 FROM files x WHERE x.sha256_hash = g.sha AND x.root_id = ?3))
          AND (?4 IS NULL OR EXISTS (SELECT 1 FROM files x WHERE x.sha256_hash = g.sha AND x.path LIKE ?4 ESCAPE '!'))";
    let groups_cte = "WITH g AS (SELECT sha256_hash sha, MAX(size_bytes) size, COUNT(*) n, COUNT(DISTINCT root_id) roots
                                 FROM files WHERE sha256_hash IS NOT NULL
                                 GROUP BY sha256_hash HAVING COUNT(*) > 1)";
    let p = params![filter.cross_root_only as i64, filter.min_size, filter.root_id, search];

    let total: i64 = conn.query_row(&format!("{groups_cte} SELECT COUNT(*) FROM g {where_sql}"), p, |r| r.get(0))?;

    let mut stmt = conn.prepare(&format!(
        "{groups_cte} SELECT g.sha, g.size, g.n, g.roots FROM g {where_sql}
         ORDER BY g.size * (g.n - 1) DESC, g.sha LIMIT ?5 OFFSET ?6"
    ))?;
    let mut groups: Vec<DuplicateGroup> = stmt
        .query_map(
            params![filter.cross_root_only as i64, filter.min_size, filter.root_id, search, limit, filter.offset.max(0)],
            |r| {
                let size: i64 = r.get(1)?;
                let n: i64 = r.get(2)?;
                Ok(DuplicateGroup {
                    sha256: r.get(0)?,
                    size_bytes: size,
                    file_count: n,
                    root_count: r.get(3)?,
                    wasted_bytes: size * (n - 1),
                    files: Vec::new(),
                })
            },
        )?
        .collect::<Result<_, _>>()?;

    if !groups.is_empty() {
        let placeholders = vec!["?"; groups.len()].join(",");
        let mut fstmt = conn.prepare(&format!(
            "SELECT f.sha256_hash, f.id, f.root_id, COALESCE(r.label, r.path), r.role, r.priority, f.path, f.modified_at,
                    f.is_duplicate = 0, k.path IS NOT NULL AND k.path = f.path
             FROM files f JOIN roots r ON r.id = f.root_id
             LEFT JOIN duplicate_keepers k ON k.sha256_hash = f.sha256_hash
             WHERE f.sha256_hash IN ({placeholders})
             ORDER BY f.is_duplicate, CASE r.role WHEN 'TARGET' THEN 0 ELSE 1 END, r.priority, f.path"
        ))?;
        let shas: Vec<String> = groups.iter().map(|g| g.sha256.clone()).collect();
        let mut by_sha: HashMap<String, Vec<DuplicateFile>> = HashMap::new();
        let rows = fstmt.query_map(params_from_iter(shas.iter()), |r| {
            Ok((
                r.get::<_, String>(0)?,
                DuplicateFile {
                    id: r.get(1)?,
                    root_id: r.get(2)?,
                    root_name: r.get(3)?,
                    role: r.get(4)?,
                    priority: r.get(5)?,
                    path: r.get(6)?,
                    modified_at: r.get(7)?,
                    is_keeper: r.get(8)?,
                    keeper_chosen_by_user: r.get(9)?,
                },
            ))
        })?;
        let names = root_names(conn)?;
        for row in rows {
            let (sha, mut f) = row?;
            if let Some(n) = names.get(&f.root_id) {
                f.root_name = n.clone();
            }
            by_sha.entry(sha).or_default().push(f);
        }
        for g in &mut groups {
            g.files = by_sha.remove(&g.sha256).unwrap_or_default();
        }
    }
    Ok(GroupPage { total, groups })
}

// ---------------------------------------------------------------------------
// CSV report
// ---------------------------------------------------------------------------

pub(crate) fn csv_field(s: &str) -> String {
    if s.contains([';', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

/// Writes `duplicates_report.csv` (UTF-8 with BOM, `;`-separated so Excel
/// with German settings opens it directly). Returns the number of rows.
pub fn export_csv(conn: &Connection, out: &std::path::Path) -> AppResult<u64> {
    let action = get_action(conn)?;
    let mut stmt = conn.prepare(
        "SELECT d.sha256_hash, d.size_bytes, k.path, d.path, d.root_id
         FROM files d
         JOIN files k ON k.id = d.duplicate_of_file_id
         WHERE d.is_duplicate = 1
         ORDER BY d.size_bytes DESC, d.sha256_hash, d.path",
    )?;
    let names = root_names(conn)?;
    let mut file = std::io::BufWriter::new(std::fs::File::create(out)?);
    file.write_all("\u{feff}".as_bytes())?;
    writeln!(file, "sha256;groesse_bytes;behalten;duplikat;duplikat_quelle;aktion")?;
    let mut rows = stmt.query([])?;
    let mut n = 0u64;
    while let Some(r) = rows.next()? {
        let sha: String = r.get(0)?;
        let size: i64 = r.get(1)?;
        let keep: String = r.get(2)?;
        let dup: String = r.get(3)?;
        let root_id: i64 = r.get(4)?;
        let root = names.get(&root_id).map(String::as_str).unwrap_or("");
        writeln!(
            file,
            "{};{};{};{};{};{}",
            sha,
            size,
            csv_field(&keep),
            csv_field(&dup),
            csv_field(root),
            action.as_str()
        )?;
        n += 1;
    }
    file.flush()?;
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{roots, Database};

    /// Two sources and a target. Hash "A" exists in both sources, "B" in a
    /// source and the target, "C" twice in the same source, "U" is unique.
    fn setup(c: &mut Connection) -> AppResult<(i64, i64, i64)> {
        let s1 = roots::add_source(c, "D:\\S1", None)?.id;
        let s2 = roots::add_source(c, "E:\\S2", None)?.id;
        let t = roots::set_target(c, "F:\\T", None)?.id;
        for (root, path) in [(s1, "D:\\S1"), (s2, "E:\\S2"), (t, "F:\\T")] {
            c.execute("INSERT INTO directories (root_id, path, name) VALUES (?1, ?2, 'x')", params![root, path])?;
        }
        let dir = |root: i64| -> i64 { root }; // directory ids equal root ids here
        let files: &[(i64, &str, i64, &str, i64)] = &[
            (s1, "D:\\S1\\a.jpg", 100, "A", 50),
            (s2, "E:\\S2\\a-copy.jpg", 100, "A", 10), // older, but lower priority
            (s1, "D:\\S1\\b.pdf", 200, "B", 10),
            (t, "F:\\T\\b.pdf", 200, "B", 99),
            (s2, "E:\\S2\\c1.txt", 30, "C", 20),
            (s2, "E:\\S2\\sub\\c2.txt", 30, "C", 10), // older → kept
            (s1, "D:\\S1\\u.bin", 100, "U", 1),
        ];
        for (root, path, size, sha, m) in files {
            c.execute(
                "INSERT INTO files (root_id, dir_id, path, filename, size_bytes, sha256_hash, modified_at) VALUES (?1, ?2, ?3, 'f', ?4, ?5, ?6)",
                params![root, dir(*root), path, size, sha, m],
            )?;
        }
        Ok((s1, s2, t))
    }

    fn keeper_of(c: &Connection, path: &str) -> Option<String> {
        c.query_row(
            "SELECT k.path FROM files d JOIN files k ON k.id = d.duplicate_of_file_id WHERE d.path = ?1",
            [path],
            |r| r.get(0),
        )
        .optional()
        .unwrap()
    }

    #[test]
    fn priority_resolution() {
        let db = Database::open_in_memory().unwrap();
        db.with_conn(|c| {
            let (s1, _, _) = setup(c)?;
            let r = resolve_all(c)?;
            assert_eq!(r, ResolveResult { groups: 3, duplicate_files: 3, reclaimable_bytes: 100 + 200 + 30 });
            // Source priority beats age.
            assert_eq!(keeper_of(c, "E:\\S2\\a-copy.jpg").as_deref(), Some("D:\\S1\\a.jpg"));
            // A copy already in the target vault is kept.
            assert_eq!(keeper_of(c, "D:\\S1\\b.pdf").as_deref(), Some("F:\\T\\b.pdf"));
            // Same root: oldest wins.
            assert_eq!(keeper_of(c, "E:\\S2\\c1.txt").as_deref(), Some("E:\\S2\\sub\\c2.txt"));

            let s = summary(c)?;
            assert_eq!((s.groups, s.duplicate_files, s.reclaimable_bytes), (3, 3, 330));
            assert_eq!((s.cross_root_groups, s.cross_root_bytes), (2, 300));
            let s1_row = s.roots.iter().find(|r| r.root_id == s1).unwrap();
            assert_eq!((s1_row.duplicate_files, s1_row.duplicate_bytes), (1, 200));

            // Idempotent.
            assert_eq!(resolve_all(c)?.duplicate_files, 3);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn keeper_override_survives_resolution() {
        let db = Database::open_in_memory().unwrap();
        db.with_conn(|c| {
            setup(c)?;
            resolve_all(c)?;
            let id: i64 = c.query_row("SELECT id FROM files WHERE path = 'E:\\S2\\a-copy.jpg'", [], |r| r.get(0))?;
            set_keeper(c, id)?;
            assert_eq!(keeper_of(c, "D:\\S1\\a.jpg").as_deref(), Some("E:\\S2\\a-copy.jpg"));
            resolve_all(c)?;
            assert_eq!(keeper_of(c, "D:\\S1\\a.jpg").as_deref(), Some("E:\\S2\\a-copy.jpg"));
            let unique: i64 = c.query_row("SELECT id FROM files WHERE sha256_hash = 'U'", [], |r| r.get(0))?;
            assert!(set_keeper(c, unique).is_ok()); // harmless: group of one
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn listing_filters_and_csv() {
        let db = Database::open_in_memory().unwrap();
        db.with_conn(|c| {
            let (_, s2, _) = setup(c)?;
            resolve_all(c)?;
            let all = list_groups(c, &GroupFilter::default())?;
            assert_eq!(all.total, 3);
            assert_eq!(all.groups[0].sha256, "B"); // most wasted bytes first
            assert!(all.groups[0].files[0].is_keeper);
            assert_eq!(all.groups[0].files.len(), 2);

            let cross = list_groups(c, &GroupFilter { cross_root_only: true, ..Default::default() })?;
            assert_eq!(cross.total, 2);
            let in_s2 = list_groups(c, &GroupFilter { root_id: Some(s2), ..Default::default() })?;
            assert_eq!(in_s2.total, 2);
            let search = list_groups(c, &GroupFilter { search: Some("c2".into()), ..Default::default() })?;
            assert_eq!(search.total, 1);
            let big = list_groups(c, &GroupFilter { min_size: 150, ..Default::default() })?;
            assert_eq!(big.total, 1);
            let page = list_groups(c, &GroupFilter { offset: 2, limit: Some(5), ..Default::default() })?;
            assert_eq!(page.groups.len(), 1);

            let dir = tempfile::tempdir().unwrap();
            let out = dir.path().join("duplicates_report.csv");
            assert_eq!(export_csv(c, &out)?, 3);
            let text = std::fs::read_to_string(&out).unwrap();
            assert!(text.starts_with('\u{feff}'));
            assert!(text.contains("B;200;F:\\T\\b.pdf;D:\\S1\\b.pdf;S1;SKIP"));
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn action_setting() {
        let db = Database::open_in_memory().unwrap();
        db.with_conn(|c| {
            assert_eq!(get_action(c)?, DuplicateAction::Skip);
            set_action(c, DuplicateAction::Quarantine)?;
            assert_eq!(get_action(c)?, DuplicateAction::Quarantine);
            Ok(())
        })
        .unwrap();
    }
}
