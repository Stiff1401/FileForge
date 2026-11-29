-- FileForge schema, migration 1 (matches CLAUDE.md §4).
-- Applied once by db::migrate(); the version is tracked in PRAGMA user_version.

CREATE TABLE roots (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    path TEXT NOT NULL UNIQUE,
    role TEXT NOT NULL CHECK(role IN ('SOURCE', 'TARGET')),
    priority INTEGER NOT NULL DEFAULT 1,
    label TEXT
);

CREATE TABLE directories (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    root_id INTEGER NOT NULL REFERENCES roots(id) ON DELETE CASCADE,
    parent_id INTEGER REFERENCES directories(id) ON DELETE CASCADE,
    path TEXT NOT NULL UNIQUE,
    name TEXT NOT NULL,
    total_size_bytes INTEGER NOT NULL DEFAULT 0,
    file_count INTEGER NOT NULL DEFAULT 0,
    folder_count INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE files (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    root_id INTEGER NOT NULL REFERENCES roots(id) ON DELETE CASCADE,
    dir_id INTEGER NOT NULL REFERENCES directories(id) ON DELETE CASCADE,
    path TEXT NOT NULL UNIQUE,
    filename TEXT NOT NULL,
    extension TEXT,
    size_bytes INTEGER NOT NULL,
    modified_at INTEGER,
    created_at INTEGER,
    partial_hash TEXT,
    sha256_hash TEXT,
    media_type TEXT,   -- IMAGE, DOCUMENT, VIDEO, AUDIO, APP, OTHER
    orientation TEXT,  -- PORTRAIT, LANDSCAPE, SQUARE, NULL
    width INTEGER,
    height INTEGER,
    exif_date TEXT,
    doc_category TEXT, -- RECHNUNG, VERTRAG, FINANZEN, TABELLE, SONSTIGES
    detected_sender TEXT,
    is_duplicate INTEGER NOT NULL DEFAULT 0,
    duplicate_of_file_id INTEGER REFERENCES files(id)
);

CREATE INDEX idx_files_size ON files(size_bytes);
CREATE INDEX idx_files_sha256 ON files(sha256_hash);
CREATE INDEX idx_files_dir ON files(dir_id);
CREATE INDEX idx_files_root ON files(root_id);
CREATE INDEX idx_directories_parent ON directories(parent_id);
CREATE INDEX idx_directories_root ON directories(root_id);

CREATE TABLE migration_runs (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    started_at TEXT NOT NULL,
    completed_at TEXT,
    status TEXT NOT NULL, -- SIMULATED, RUNNING, COMPLETED, ROLLED_BACK
    target_root TEXT NOT NULL,
    total_files INTEGER DEFAULT 0,
    copied_files INTEGER DEFAULT 0,
    skipped_duplicates INTEGER DEFAULT 0,
    bytes_transferred INTEGER DEFAULT 0
);

CREATE TABLE migration_items (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    run_id INTEGER NOT NULL REFERENCES migration_runs(id) ON DELETE CASCADE,
    source_file_id INTEGER NOT NULL REFERENCES files(id),
    source_path TEXT NOT NULL,
    target_path TEXT NOT NULL,
    action TEXT NOT NULL,                  -- COPY, SKIP_DUPLICATE, EXCLUDED
    status TEXT NOT NULL DEFAULT 'PENDING' -- PENDING, DONE, ERROR, ROLLED_BACK
);

CREATE INDEX idx_migration_items_run ON migration_items(run_id);
