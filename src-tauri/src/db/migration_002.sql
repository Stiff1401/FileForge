-- Migration 2 (Phase 2): scan bookkeeping, folder modification dates and
-- user exclusions.

-- Latest modification time (unix seconds) of anything below the folder.
ALTER TABLE directories ADD COLUMN modified_at INTEGER;
-- Depth below the root (root folder = 0).
ALTER TABLE directories ADD COLUMN depth INTEGER NOT NULL DEFAULT 0;

-- Result of the last completed scan of each root.
ALTER TABLE roots ADD COLUMN last_scan_at INTEGER;
ALTER TABLE roots ADD COLUMN last_scan_files INTEGER;
ALTER TABLE roots ADD COLUMN last_scan_bytes INTEGER;
ALTER TABLE roots ADD COLUMN last_scan_errors INTEGER;
ALTER TABLE roots ADD COLUMN last_scan_duration_ms INTEGER;

-- Folders/files the user excluded from consolidation (right-click in the
-- visualizer). Keyed by path so exclusions survive a rescan.
CREATE TABLE exclusions (
    path TEXT PRIMARY KEY,
    is_dir INTEGER NOT NULL,
    created_at INTEGER NOT NULL
);

-- Unreadable folders/files from the last scan of each root.
CREATE TABLE scan_errors (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    root_id INTEGER NOT NULL REFERENCES roots(id) ON DELETE CASCADE,
    path TEXT NOT NULL,
    message TEXT NOT NULL
);
CREATE INDEX idx_scan_errors_root ON scan_errors(root_id);

CREATE INDEX idx_directories_root_depth ON directories(root_id, depth);
CREATE INDEX idx_files_root_size ON files(root_id, size_bytes DESC);
