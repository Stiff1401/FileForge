//! CRUD for `roots`: the prioritized source drives/folders and the single
//! target vault.
//!
//! Invariants enforced here (the UI relies on them):
//! * Paths are stored normalized (see [`crate::paths`]).
//! * No two roots overlap: a root may not equal, contain or sit inside another
//!   root. Overlaps would index files twice or copy the vault into itself.
//! * At most one `TARGET` root exists.
//! * Source priorities are always contiguous `1..=n` (1 = highest priority).

use rusqlite::{params, Connection, OptionalExtension, Row, Transaction};
use serde::{Deserialize, Serialize};

use crate::db::duplicates;
use crate::error::{AppError, AppResult};
use crate::paths::{default_label, normalize_root_path, paths_overlap, NormalizedPath, PathKind};

const MAX_LABEL_LEN: usize = 80;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum RootRole {
    Source,
    Target,
}

impl RootRole {
    fn as_str(self) -> &'static str {
        match self {
            RootRole::Source => "SOURCE",
            RootRole::Target => "TARGET",
        }
    }

    fn parse(s: &str) -> rusqlite::Result<Self> {
        match s {
            "SOURCE" => Ok(RootRole::Source),
            "TARGET" => Ok(RootRole::Target),
            other => Err(rusqlite::Error::FromSqlConversionFailure(
                0,
                rusqlite::types::Type::Text,
                format!("unbekannte Rolle {other}").into(),
            )),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Root {
    pub id: i64,
    pub path: String,
    pub kind: PathKind,
    pub role: RootRole,
    pub priority: i64,
    pub label: Option<String>,
    /// Label if set, otherwise derived from the path (e.g. `BackUp1`).
    pub display_name: String,
}

fn row_to_root(row: &Row<'_>) -> rusqlite::Result<Root> {
    let path: String = row.get("path")?;
    let role = RootRole::parse(&row.get::<_, String>("role")?)?;
    let label: Option<String> = row.get("label")?;
    // Stored paths are normalized, so re-normalizing only recovers the kind.
    let normalized = normalize_root_path(&path).unwrap_or(NormalizedPath {
        path: path.clone(),
        kind: PathKind::Local,
    });
    let display_name = label.clone().unwrap_or_else(|| default_label(&normalized));
    Ok(Root {
        id: row.get("id")?,
        path,
        kind: normalized.kind,
        role,
        priority: row.get("priority")?,
        label,
        display_name,
    })
}

const SELECT_ROOT: &str = "SELECT id, path, role, priority, label FROM roots";

/// Sources first (by priority), then the target.
pub fn list_roots(conn: &Connection) -> AppResult<Vec<Root>> {
    let mut stmt = conn.prepare(&format!(
        "{SELECT_ROOT} ORDER BY CASE role WHEN 'SOURCE' THEN 0 ELSE 1 END, priority, id"
    ))?;
    let rows = stmt.query_map([], row_to_root)?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

pub fn get_root(conn: &Connection, id: i64) -> AppResult<Root> {
    conn.query_row(&format!("{SELECT_ROOT} WHERE id = ?1"), [id], row_to_root)
        .optional()?
        .ok_or_else(|| AppError::NotFound(format!("Stammpfad #{id} existiert nicht.")))
}

fn clean_label(label: Option<String>) -> AppResult<Option<String>> {
    let Some(label) = label else { return Ok(None) };
    let trimmed = label.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.chars().count() > MAX_LABEL_LEN {
        return Err(AppError::Validation(format!(
            "Die Bezeichnung darf höchstens {MAX_LABEL_LEN} Zeichen lang sein."
        )));
    }
    Ok(Some(trimmed.to_string()))
}

/// Rejects `candidate` if it overlaps any existing root other than `ignore_id`.
fn ensure_no_overlap(tx: &Transaction<'_>, candidate: &NormalizedPath, ignore_id: Option<i64>) -> AppResult<()> {
    for existing in list_roots(tx)? {
        if Some(existing.id) == ignore_id {
            continue;
        }
        let other = NormalizedPath {
            path: existing.path.clone(),
            kind: existing.kind,
        };
        if paths_overlap(candidate, &other) {
            let role = match existing.role {
                RootRole::Source => "Quelle",
                RootRole::Target => "Ziel-Tresor",
            };
            let msg = if candidate.path.eq_ignore_ascii_case(&existing.path) {
                format!("„{}“ ist bereits als {role} hinterlegt.", existing.path)
            } else {
                format!(
                    "„{}“ überschneidet sich mit {role} „{}“. Stammpfade dürfen nicht ineinander liegen.",
                    candidate.path, existing.path
                )
            };
            return Err(AppError::Validation(msg));
        }
    }
    Ok(())
}

/// Adds a source with the lowest priority (appended to the end of the list).
pub fn add_source(conn: &mut Connection, path: &str, label: Option<String>) -> AppResult<Root> {
    let normalized = normalize_root_path(path)?;
    let label = clean_label(label)?;
    let tx = conn.transaction()?;
    ensure_no_overlap(&tx, &normalized, None)?;
    let next: i64 = tx.query_row(
        "SELECT COALESCE(MAX(priority), 0) + 1 FROM roots WHERE role = 'SOURCE'",
        [],
        |r| r.get(0),
    )?;
    tx.execute(
        "INSERT INTO roots (path, role, priority, label) VALUES (?1, ?2, ?3, ?4)",
        params![normalized.path, RootRole::Source.as_str(), next, label],
    )?;
    let id = tx.last_insert_rowid();
    tx.commit()?;
    get_root(conn, id)
}

/// Sets the target vault, replacing an existing one. Replacing removes the
/// old target's index rows (cascade); files on disk are never touched.
pub fn set_target(conn: &mut Connection, path: &str, label: Option<String>) -> AppResult<Root> {
    let normalized = normalize_root_path(path)?;
    let label = clean_label(label)?;
    let tx = conn.transaction()?;
    let existing: Option<i64> = tx
        .query_row("SELECT id FROM roots WHERE role = 'TARGET'", [], |r| r.get(0))
        .optional()?;
    ensure_no_overlap(&tx, &normalized, existing)?;
    if let Some(old) = existing {
        duplicates::detach_root(&tx, old)?;
        tx.execute("DELETE FROM roots WHERE id = ?1", [old])?;
    }
    tx.execute(
        "INSERT INTO roots (path, role, priority, label) VALUES (?1, ?2, 1, ?3)",
        params![normalized.path, RootRole::Target.as_str(), label],
    )?;
    let id = tx.last_insert_rowid();
    tx.commit()?;
    if existing.is_some() {
        duplicates::resolve_all(conn)?;
    }
    get_root(conn, id)
}

pub fn update_label(conn: &Connection, id: i64, label: Option<String>) -> AppResult<Root> {
    let label = clean_label(label)?;
    let changed = conn.execute("UPDATE roots SET label = ?1 WHERE id = ?2", params![label, id])?;
    if changed == 0 {
        return Err(AppError::NotFound(format!("Stammpfad #{id} existiert nicht.")));
    }
    get_root(conn, id)
}

/// Removes a root and its index rows. Remaining sources are renumbered so
/// priorities stay contiguous. Files on disk are never touched.
pub fn remove_root(conn: &mut Connection, id: i64) -> AppResult<()> {
    let tx = conn.transaction()?;
    duplicates::detach_root(&tx, id)?;
    let changed = tx.execute("DELETE FROM roots WHERE id = ?1", [id])?;
    if changed == 0 {
        return Err(AppError::NotFound(format!("Stammpfad #{id} existiert nicht.")));
    }
    renumber_sources(&tx)?;
    tx.commit()?;
    // Copies that were duplicates of the removed root's files get a new keeper.
    duplicates::resolve_all(conn)?;
    Ok(())
}

fn renumber_sources(tx: &Transaction<'_>) -> AppResult<()> {
    let ids: Vec<i64> = {
        let mut stmt = tx.prepare("SELECT id FROM roots WHERE role = 'SOURCE' ORDER BY priority, id")?;
        let rows = stmt.query_map([], |r| r.get(0))?;
        rows.collect::<Result<_, _>>()?
    };
    for (idx, id) in ids.iter().enumerate() {
        tx.execute("UPDATE roots SET priority = ?1 WHERE id = ?2", params![idx as i64 + 1, id])?;
    }
    Ok(())
}

/// Applies a new source order. `ordered_ids` must list every source exactly
/// once; the first id gets priority 1.
pub fn reorder_sources(conn: &mut Connection, ordered_ids: &[i64]) -> AppResult<Vec<Root>> {
    let tx = conn.transaction()?;
    let mut current: Vec<i64> = {
        let mut stmt = tx.prepare("SELECT id FROM roots WHERE role = 'SOURCE'")?;
        let rows = stmt.query_map([], |r| r.get(0))?;
        rows.collect::<Result<_, _>>()?
    };
    let mut requested = ordered_ids.to_vec();
    current.sort_unstable();
    requested.sort_unstable();
    if current != requested {
        return Err(AppError::Validation(
            "Die Reihenfolge passt nicht zu den gespeicherten Quellen. Bitte die Ansicht neu laden.".into(),
        ));
    }
    for (idx, id) in ordered_ids.iter().enumerate() {
        tx.execute("UPDATE roots SET priority = ?1 WHERE id = ?2", params![idx as i64 + 1, id])?;
    }
    tx.commit()?;
    // Priority decides which copy of a duplicate is kept.
    duplicates::resolve_all(conn)?;
    list_roots(conn)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Database;

    fn db() -> Database {
        Database::open_in_memory().unwrap()
    }

    fn sources(c: &Connection) -> Vec<(String, i64)> {
        list_roots(c)
            .unwrap()
            .into_iter()
            .filter(|r| r.role == RootRole::Source)
            .map(|r| (r.display_name, r.priority))
            .collect()
    }

    #[test]
    fn add_and_list_sources_in_priority_order() {
        db().with_conn(|c| {
            let a = add_source(c, "d:/Backups/BackUp1/", None)?;
            assert_eq!(a.path, "D:\\Backups\\BackUp1");
            assert_eq!(a.display_name, "BackUp1");
            assert_eq!(a.priority, 1);
            let b = add_source(c, "\\\\192.168.178.50\\BackUp2", Some("  NAS  ".into()))?;
            assert_eq!(b.kind, PathKind::Unc);
            assert_eq!(b.label.as_deref(), Some("NAS"));
            assert_eq!(b.priority, 2);
            assert_eq!(sources(c), [("BackUp1".to_string(), 1), ("NAS".to_string(), 2)]);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn rejects_duplicates_and_overlaps() {
        db().with_conn(|c| {
            add_source(c, "D:\\Backups", None)?;
            assert!(matches!(add_source(c, "d:\\backups\\", None), Err(AppError::Validation(_))));
            assert!(matches!(add_source(c, "D:\\Backups\\Sub", None), Err(AppError::Validation(_))));
            assert!(matches!(add_source(c, "D:\\", None), Err(AppError::Validation(_))));
            assert!(matches!(set_target(c, "D:\\Backups\\Vault", None), Err(AppError::Validation(_))));
            assert!(add_source(c, "D:\\BackupsOld", None).is_ok());
            assert!(matches!(add_source(c, "Backups", None), Err(AppError::InvalidPath(_))));
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn single_target_is_replaced() {
        db().with_conn(|c| {
            add_source(c, "D:\\", None)?;
            let t1 = set_target(c, "F:\\Archiv", Some("Vault".into()))?;
            assert_eq!(t1.role, RootRole::Target);
            let t2 = set_target(c, "G:\\", None)?;
            let targets: Vec<_> = list_roots(c)?.into_iter().filter(|r| r.role == RootRole::Target).collect();
            assert_eq!(targets.len(), 1);
            assert_eq!(targets[0].id, t2.id);
            // The target may move to a path inside the old target.
            set_target(c, "G:\\Vault", None)?;
            assert!(matches!(set_target(c, "D:\\Vault", None), Err(AppError::Validation(_))));
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn remove_renumbers_and_reorder_validates() {
        db().with_conn(|c| {
            let a = add_source(c, "D:\\A", None)?;
            let b = add_source(c, "D:\\B", None)?;
            let cc = add_source(c, "D:\\C", None)?;
            remove_root(c, a.id)?;
            assert_eq!(sources(c), [("B".to_string(), 1), ("C".to_string(), 2)]);

            reorder_sources(c, &[cc.id, b.id])?;
            assert_eq!(sources(c), [("C".to_string(), 1), ("B".to_string(), 2)]);

            assert!(reorder_sources(c, &[cc.id]).is_err());
            assert!(reorder_sources(c, &[cc.id, b.id, 999]).is_err());
            assert!(matches!(remove_root(c, 999), Err(AppError::NotFound(_))));
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn labels_are_validated() {
        db().with_conn(|c| {
            let a = add_source(c, "E:\\", None)?;
            assert_eq!(a.display_name, "E:\\");
            let a = update_label(c, a.id, Some("USB-Platte".into()))?;
            assert_eq!(a.display_name, "USB-Platte");
            let a = update_label(c, a.id, Some("   ".into()))?;
            assert_eq!(a.label, None);
            assert!(update_label(c, a.id, Some("x".repeat(81))).is_err());
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn deleting_a_root_cascades_index_rows() {
        db().with_conn(|c| {
            let a = add_source(c, "D:\\A", None)?;
            c.execute(
                "INSERT INTO directories (root_id, path, name) VALUES (?1, 'D:\\A', 'A')",
                [a.id],
            )?;
            let dir_id = c.last_insert_rowid();
            c.execute(
                "INSERT INTO files (root_id, dir_id, path, filename, size_bytes) VALUES (?1, ?2, 'D:\\A\\x.txt', 'x.txt', 10)",
                params![a.id, dir_id],
            )?;
            remove_root(c, a.id)?;
            let n: i64 = c.query_row("SELECT COUNT(*) FROM files", [], |r| r.get(0))?;
            assert_eq!(n, 0);
            Ok(())
        })
        .unwrap();
    }
}
