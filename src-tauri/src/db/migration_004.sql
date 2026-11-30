-- Migration 4: indexes on the columns that reference files(id).
-- With foreign keys on, deleting a file row (every rescan) makes SQLite look
-- up child rows. Without these indexes that is a full table scan per deleted
-- row, so re-saving a large root took hours.
CREATE INDEX IF NOT EXISTS idx_files_duplicate_of ON files(duplicate_of_file_id);
CREATE INDEX IF NOT EXISTS idx_migration_items_source ON migration_items(source_file_id);
