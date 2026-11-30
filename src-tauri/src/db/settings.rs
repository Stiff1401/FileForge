//! Key/value settings stored in the index database.

use rusqlite::{params, Connection, OptionalExtension};

use crate::error::AppResult;

pub fn get(conn: &Connection, key: &str) -> AppResult<Option<String>> {
    Ok(conn
        .query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| r.get(0))
        .optional()?)
}

pub fn set(conn: &Connection, key: &str, value: &str) -> AppResult<()> {
    conn.execute(
        "INSERT INTO settings (key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![key, value],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::db::Database;

    #[test]
    fn roundtrip() {
        let db = Database::open_in_memory().unwrap();
        db.with_conn(|c| {
            assert_eq!(super::get(c, "a")?, None);
            super::set(c, "a", "1")?;
            super::set(c, "a", "2")?;
            assert_eq!(super::get(c, "a")?.as_deref(), Some("2"));
            Ok(())
        })
        .unwrap();
    }
}
