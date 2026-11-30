-- Migration 5 (Phase 4): results of the media/document classifier.
-- media_type, orientation, width, height, exif_date, doc_category and
-- detected_sender exist since migration 1.
ALTER TABLE files ADD COLUMN doc_date TEXT;            -- YYYY-MM-DD found in the document
ALTER TABLE files ADD COLUMN suggested_name TEXT;      -- from Ollama, without extension
ALTER TABLE files ADD COLUMN classify_source TEXT;     -- EXTENSION, EXIF, RULES, OLLAMA, FILENAME
ALTER TABLE files ADD COLUMN classified_at INTEGER;    -- unix seconds; NULL = not yet classified

CREATE INDEX IF NOT EXISTS idx_files_media ON files(media_type);
CREATE INDEX IF NOT EXISTS idx_files_doc_category ON files(doc_category);
CREATE INDEX IF NOT EXISTS idx_files_unclassified ON files(classified_at) WHERE classified_at IS NULL;
