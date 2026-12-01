//! SQLite access layer: opening `fileforge.db`, connection pragmas (WAL) and
//! schema migrations.

pub mod classify;
pub mod duplicates;
pub mod migration;
pub mod roots;
pub mod settings;
pub mod stats;
pub mod tree;

use std::path::Path;
use std::sync::Mutex;

use rusqlite::Connection;

use crate::error::{AppError, AppResult};

/// Ordered list of migrations. Index `i` brings the schema to version `i + 1`.
const MIGRATIONS: &[&str] = &[
    include_str!("schema.sql"),
    include_str!("migration_002.sql"),
    include_str!("migration_003.sql"),
    include_str!("migration_004.sql"),
    include_str!("migration_005.sql"),
    include_str!("migration_006.sql"),
];

pub const SCHEMA_VERSION: i64 = MIGRATIONS.len() as i64;

/// Thread-safe handle to the index database. All access goes through
/// [`Database::with_conn`], which commands call from blocking worker threads.
pub struct Database {
    conn: Mutex<Connection>,
    journal_mode: String,
}

impl Database {
    /// Opens (or creates) the database file, enables WAL and runs migrations.
    pub fn open(path: &Path) -> AppResult<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        Self::init(Connection::open(path)?)
    }

    /// In-memory database for tests. SQLite keeps `journal_mode=memory` here.
    #[cfg(test)]
    pub fn open_in_memory() -> AppResult<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(mut conn: Connection) -> AppResult<Self> {
        let journal_mode = configure(&conn)?;
        migrate(&mut conn)?;
        Ok(Self {
            conn: Mutex::new(conn),
            journal_mode,
        })
    }

    pub fn journal_mode(&self) -> &str {
        &self.journal_mode
    }

    pub fn with_conn<T>(&self, f: impl FnOnce(&mut Connection) -> AppResult<T>) -> AppResult<T> {
        let mut guard = self
            .conn
            .lock()
            .map_err(|_| AppError::Internal("Datenbank-Sperre ist beschädigt".into()))?;
        f(&mut guard)
    }
}

/// Connection pragmas. Returns the journal mode SQLite actually switched to.
fn configure(conn: &Connection) -> AppResult<String> {
    let mode: String = conn.query_row("PRAGMA journal_mode = WAL", [], |r| r.get(0))?;
    conn.execute_batch(
        "PRAGMA synchronous = NORMAL;
         PRAGMA foreign_keys = ON;
         PRAGMA temp_store = MEMORY;
         PRAGMA busy_timeout = 5000;",
    )?;
    Ok(mode.to_lowercase())
}

fn migrate(conn: &mut Connection) -> AppResult<()> {
    let current: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if current > SCHEMA_VERSION {
        return Err(AppError::Internal(format!(
            "Die Datenbank hat Schema-Version {current}, diese FileForge-Version kennt nur {SCHEMA_VERSION}. Bitte FileForge aktualisieren."
        )));
    }
    for (idx, sql) in MIGRATIONS.iter().enumerate().skip(current as usize) {
        let version = idx as i64 + 1;
        let tx = conn.transaction()?;
        tx.execute_batch(sql)?;
        // PRAGMA does not accept bound parameters; `version` is an integer we control.
        tx.execute_batch(&format!("PRAGMA user_version = {version}"))?;
        tx.commit()?;
        log::info!("Datenbank-Schema auf Version {version} migriert");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_database_uses_wal_and_is_idempotent() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub").join("fileforge.db");
        {
            let db = Database::open(&path).unwrap();
            assert_eq!(db.journal_mode(), "wal");
        }
        // Re-opening must not re-run migration 1.
        let db = Database::open(&path).unwrap();
        let (version, fk): (i64, i64) = db
            .with_conn(|c| {
                Ok((
                    c.query_row("PRAGMA user_version", [], |r| r.get(0))?,
                    c.query_row("PRAGMA foreign_keys", [], |r| r.get(0))?,
                ))
            })
            .unwrap();
        assert_eq!(version, SCHEMA_VERSION);
        assert_eq!(fk, 1);
    }

    #[test]
    fn all_tables_exist() {
        let db = Database::open_in_memory().unwrap();
        let names: Vec<String> = db
            .with_conn(|c| {
                let mut stmt = c.prepare(
                    "SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' ORDER BY name",
                )?;
                let rows = stmt.query_map([], |r| r.get(0))?;
                Ok(rows.collect::<Result<Vec<_>, _>>()?)
            })
            .unwrap();
        assert_eq!(
            names,
            [
                "directories",
                "duplicate_keepers",
                "exclusions",
                "files",
                "migration_items",
                "migration_runs",
                "roots",
                "scan_errors",
                "settings",
                "transaction_log"
            ]
        );
    }
}
