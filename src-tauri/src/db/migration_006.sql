-- Migration 6 (Phase 5): dry-run plans, copy execution and undo.
--
-- migration_runs / migration_items from migration 1 were never written, so
-- they are recreated with the columns the planner and executor need.
-- source_file_id becomes nullable with ON DELETE SET NULL: a rescan replaces
-- file rows, while a plan (and its undo log) must survive that. Items carry
-- the source path, size and mtime, which is what execution checks against.
DROP INDEX IF EXISTS idx_migration_items_source;
DROP INDEX IF EXISTS idx_migration_items_run;
DROP TABLE IF EXISTS migration_items;
DROP TABLE IF EXISTS migration_runs;

CREATE TABLE migration_runs (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    created_at INTEGER NOT NULL,              -- dry run (unix seconds)
    started_at INTEGER,                       -- first copy started
    completed_at INTEGER,
    -- SIMULATED, RUNNING, INTERRUPTED, COMPLETED, FAILED, ROLLED_BACK
    status TEXT NOT NULL,
    target_root TEXT NOT NULL,
    conflict_policy TEXT NOT NULL,            -- RENAME, SKIP
    duplicate_action TEXT NOT NULL,           -- SKIP, QUARANTINE, HARDLINK
    verify INTEGER NOT NULL DEFAULT 1,
    total_files INTEGER NOT NULL DEFAULT 0,   -- items in the plan
    copy_files INTEGER NOT NULL DEFAULT 0,    -- COPY + HARDLINK items
    copy_bytes INTEGER NOT NULL DEFAULT 0,
    copied_files INTEGER NOT NULL DEFAULT 0,
    bytes_transferred INTEGER NOT NULL DEFAULT 0,
    skipped_duplicates INTEGER NOT NULL DEFAULT 0,
    duplicate_bytes INTEGER NOT NULL DEFAULT 0,
    error_count INTEGER NOT NULL DEFAULT 0,
    message TEXT
);

CREATE TABLE migration_items (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    run_id INTEGER NOT NULL REFERENCES migration_runs(id) ON DELETE CASCADE,
    source_file_id INTEGER REFERENCES files(id) ON DELETE SET NULL,
    source_path TEXT NOT NULL,
    target_path TEXT NOT NULL,                -- absolute; '' for EXCLUDED
    size_bytes INTEGER NOT NULL,
    modified_at INTEGER,
    category TEXT NOT NULL,                   -- top-level target folder
    -- COPY, HARDLINK, SKIP_DUPLICATE, SKIP_CONFLICT, EXCLUDED
    action TEXT NOT NULL,
    -- NEW, RENAMED, CONFLICT, DUPLICATE, EXCLUDED
    plan_status TEXT NOT NULL,
    link_to TEXT,                             -- HARDLINK: existing file in the target
    -- PENDING, DONE, SKIPPED, ERROR, ROLLED_BACK
    status TEXT NOT NULL DEFAULT 'PENDING',
    sha256 TEXT,
    message TEXT
);
CREATE INDEX idx_migration_items_run ON migration_items(run_id, status);
CREATE INDEX idx_migration_items_plan ON migration_items(run_id, plan_status);
CREATE INDEX idx_migration_items_source ON migration_items(source_file_id);

-- Every change on disk, in order. Rollback replays it backwards and only
-- deletes what is listed here (and only if size and mtime still match).
CREATE TABLE transaction_log (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    run_id INTEGER NOT NULL REFERENCES migration_runs(id) ON DELETE CASCADE,
    item_id INTEGER,
    op TEXT NOT NULL,                         -- MKDIR, COPY, HARDLINK, DELETE, RMDIR
    path TEXT NOT NULL,
    size_bytes INTEGER,
    modified_at INTEGER,
    sha256 TEXT,
    at INTEGER NOT NULL,
    message TEXT
);
CREATE INDEX idx_transaction_log_run ON transaction_log(run_id, id);
