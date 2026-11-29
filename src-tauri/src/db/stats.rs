//! Index statistics for the top status bar.

use rusqlite::Connection;
use serde::Serialize;

use crate::error::AppResult;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexStats {
    pub total_files: i64,
    pub total_bytes: i64,
    pub duplicate_files: i64,
    pub duplicate_bytes: i64,
    pub source_count: i64,
    pub has_target: bool,
}

pub fn index_stats(conn: &Connection) -> AppResult<IndexStats> {
    let (total_files, total_bytes, duplicate_files, duplicate_bytes) = conn.query_row(
        "SELECT COUNT(*),
                COALESCE(SUM(size_bytes), 0),
                COALESCE(SUM(is_duplicate), 0),
                COALESCE(SUM(CASE WHEN is_duplicate = 1 THEN size_bytes ELSE 0 END), 0)
         FROM files",
        [],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    )?;
    let (source_count, target_count): (i64, i64) = conn.query_row(
        "SELECT COALESCE(SUM(role = 'SOURCE'), 0), COALESCE(SUM(role = 'TARGET'), 0) FROM roots",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    Ok(IndexStats {
        total_files,
        total_bytes,
        duplicate_files,
        duplicate_bytes,
        source_count,
        has_target: target_count > 0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{roots, Database};

    #[test]
    fn counts_files_and_duplicates() {
        let db = Database::open_in_memory().unwrap();
        db.with_conn(|c| {
            assert_eq!(index_stats(c)?, IndexStats::default());
            let r = roots::add_source(c, "D:\\A", None)?;
            roots::set_target(c, "F:\\", None)?;
            c.execute("INSERT INTO directories (root_id, path, name) VALUES (?1, 'D:\\A', 'A')", [r.id])?;
            let d = c.last_insert_rowid();
            c.execute_batch(&format!(
                "INSERT INTO files (root_id, dir_id, path, filename, size_bytes, is_duplicate) VALUES
                   ({id}, {d}, 'D:\\A\\1', '1', 100, 0),
                   ({id}, {d}, 'D:\\A\\2', '2', 100, 1),
                   ({id}, {d}, 'D:\\A\\3', '3', 50, 0);",
                id = r.id
            ))?;
            let s = index_stats(c)?;
            assert_eq!(
                s,
                IndexStats {
                    total_files: 3,
                    total_bytes: 250,
                    duplicate_files: 1,
                    duplicate_bytes: 100,
                    source_count: 1,
                    has_target: true,
                }
            );
            Ok(())
        })
        .unwrap();
    }
}
