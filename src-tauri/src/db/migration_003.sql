-- Migration 3 (Phase 3): duplicate detection.

-- Candidate lookup for stage 3 (same size + same partial hash).
CREATE INDEX idx_files_size_partial ON files(size_bytes, partial_hash);
CREATE INDEX idx_files_duplicate ON files(is_duplicate);

-- User choice which copy of a duplicate group to keep. Keyed by hash and
-- path so the choice survives rescans.
CREATE TABLE duplicate_keepers (
    sha256_hash TEXT PRIMARY KEY,
    path TEXT NOT NULL
);

-- Small key/value store for user settings (e.g. duplicate action).
CREATE TABLE settings (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
