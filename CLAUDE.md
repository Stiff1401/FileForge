# CLAUDE.md – Project Specification: FileForge

## 1. Project Overview & Core Mission
**FileForge** is a high-performance, local-first Windows desktop application (with optional cross-platform support) for **storage visualization, multi-drive SHA-256 deduplication, intelligent content-based file classification, and automated folder consolidation**.

### Primary Use Case
Users have multiple messy source drives or backup folders (e.g., `BackUp1`, `BackUp2`, external USB drives, SMB shares) and one large target drive (e.g., a 4 TB `Downloads` / `Archive` volume). FileForge scans all sources, visualizes disk usage like **TreeSize**, deduplicates across all drives via SHA-256, classifies images (orientation, EXIF) and documents (OCR/text extraction + keyword/LLM classification into invoices, contracts, spreadsheets, etc.), previews the exact migration plan in a Dry-Run table, and executes a transactional, undoable consolidation into a clean user-defined folder hierarchy.

---

## 2. Tech Stack & Architecture
- **Core Framework:** Tauri v2 (Rust backend + WebView2 frontend)
- **Frontend:** React 19, TypeScript, Vite, Tailwind CSS, Lucide Icons, TanStack Table (virtualized for 500k+ rows), ECharts or D3-hierarchy (for interactive Treemap visualization)
- **Backend (Rust):**
  - `tokio` (async runtime) & `rayon` (parallel directory traversal, hashing, and metadata extraction)
  - `walkdir` / `jwalk` (high-speed parallel filesystem scanning)
  - `rusqlite` (bundled SQLite with WAL mode for file index, folder aggregation, simulation plans, and transaction undo logs)
  - `blake3` (fast pre-filter hash) + `sha2` (full SHA-256 verification for exact deduplication)
  - `image` (header-only dimension reading for Portrait/Landscape/Square detection without full decode) + `kamadak-exif` (EXIF capture dates & camera metadata)
  - `lopdf` / `pdf-extract` (PDF text extraction) + `calamine` (Excel `.xlsx`/`.xls`/`.csv` inspection) + `docx-rs` (Word text extraction)
  - `windows` crate (`Windows.Media.Ocr` for native offline Windows OCR on scanned PDFs/images, optional fallback)
  - `reqwest` (optional local Ollama REST API client at `http://localhost:11434` for semantic document classification)
- **UI Design System:**
  - Strict Dark Mode (`#121212` primary background, `#1A1D24` elevated cards/panels, `#252A34` borders)
  - Accent colors: Forge Orange (`#FF6B2B`) & Cyan (`#00D4FF`) matching the FileForge anvil/folder brand identity
  - Typography: Clean geometric sans-serif (`Century Gothic`, `Inter`, system sans-serif), monospace (`JetBrains Mono`) for file paths, hashes, and byte sizes.

---

## 3. Core Modules & Functional Requirements

### Module A: Multi-Target Scanner & SQLite Indexer
- Allow adding multiple **Source Roots** (with priority order: Source 1 > Source 2 > ...) and one **Target Vault Root**.
- Support local NTFS/exFAT drives (`D:\`, `E:\`) and UNC/SMB network paths (`\\192.168.178.50\BackUp1`).
- During scan, store every file in SQLite (`files` table) and recursively compute folder sizes (`directories` table: `total_size_bytes`, `file_count`, `folder_count`, `percent_of_parent`) so TreeSize views load instantaneously from SQLite without re-reading disk.
- Emit real-time progress events (`scan://progress`) to the frontend (files scanned, bytes processed, current path, ETA).

### Module B: TreeSize-Style Storage Visualizer
- **Split or Tabbed View:**
  1. **Directory Tree Table (TreeSize Clone):** Expandable hierarchical tree sorted by `total_size_bytes` descending. Every row displays a proportional horizontal background bar color-coded by relative size (Red > Orange > Cyan > Slate), exact size (GB/MB), percentage of parent, file count, and last modified date.
  2. **Interactive Zoomable Treemap:** Proportional rectangular tiles representing folders and large files. Clicking a folder zooms in with breadcrumb navigation; hovering shows path, size, and file count.
- **Quick Actions from Visualizer:** Right-click any folder/file to *"Exclude from Consolidation"*, *"Open in Explorer"*, or *"Assign Direct Target Rule"*.

### Module C: Cross-Drive Deduplication Engine (3-Stage Pipeline)
1. **Stage 1:** Group files by exact `size_bytes` (ignore unique sizes).
2. **Stage 2:** Compute partial hash (`blake3` of first 64 KB + last 64 KB) for size-collision groups.
3. **Stage 3:** Compute full `SHA-256` hash for partial-hash matches.
- **Priority Resolution:** When duplicates exist across `BackUp1` and `BackUp2` (or already exist in the Target Vault), keep the file from the highest-priority source (or earliest EXIF date) and mark all others as `DUPLICATE`.
- **Actions:** Skip during consolidation (default, logged to `duplicates_report.csv`), move to `99_Quarantine`, or replace with NTFS Hardlinks (if on same volume).

### Module D: Smart Content & Media Classifier ("Swiss Army Knife")
Every unique file passes through a configurable classification pipeline:
1. **Images (`.jpg`, `.jpeg`, `.png`, `.webp`, `.heic`, `.arw`, `.cr2`, `.nef`, `.dng`):**
   - Read dimensions via `image::image_dimensions()` (respecting EXIF orientation tag):
     - `height > width` → `Hochformat` (Portrait)
     - `width > height` → `Querformat` (Landscape)
     - `width == height` → `Quadratisch` (Square)
   - Extract EXIF `DateTimeOriginal` (fallback to file `modified_at`).
   - Support batch rename templates: e.g., `{year}-{month}-{day}_{hour}-{min}-{sec}_{orig_name}.{ext}`.
2. **Documents (`.pdf`, `.docx`, `.doc`, `.xlsx`, `.xls`, `.csv`, `.txt`):**
   - Extract text content (first 2,000 chars). If PDF has no text layer and Windows OCR is enabled, run offline OCR.
   - **Rule-Based Classifier (Built-in, zero setup):** Match German & English keywords/regexes to classify into subcategories:
     - `Rechnungen` (*Rechnung, Invoice, Rechnungsnummer, MwSt, USt-IdNr, Zahlungsziel, Betrag*)
     - `Vertraege` (*Vertrag, Vereinbarung, Kündigung, Laufzeit, AGB, Police*)
     - `Finanzen_Steuern` (*Kontoauszug, Finanzamt, Steuerbescheid, Gehaltsabrechnung, Lohnsteuer*)
     - `Tabellen` (`.xlsx`, `.xls`, `.csv`)
     - `Sonstige_Dokumente`
   - **Optional Local LLM Mode (Ollama):** If user enables Ollama in Settings (e.g., `llama3.2` / `qwen2.5`), send extracted text snippet with strict JSON output prompt `{ "category": "...", "sender": "...", "date": "YYYY-MM-DD", "suggested_filename": "..." }`.
3. **Media, Apps & Archives:**
   - `.exe`, `.msi`, `.iso`, `.dmg`, `.apk` → `03_Apps`
   - `.mp3`, `.flac`, `.wav`, `.aac`, `.ogg` → `04_Musik`
   - `.mp4`, `.mov`, `.mkv`, `.avi`, `.webm` → `05_Videos`

### Module E: Configurable Blueprint Builder, Dry-Run & Transactional Undo
- **Blueprint Editor:** Visual tree editor where users define their target root structure (default template: `01_Bilder/{orientation}/{year}`, `02_Dokumente/{doc_category}/{year}`, `03_Apps`, `04_Musik`, `05_Videos`, `99_Unsortiert`) and drag/edit routing & rename rules.
- **Dry-Run Simulation (Mandatory before execution):**
  - Generates a complete migration plan in SQLite (`migration_plan` table) without touching any file on disk.
  - Shows summary KPIs: Total Unique Files to Copy, Total Space Required on Target, Duplicates Skipped (Count + GB saved), Breakdown by Category.
  - Virtualized searchable preview table showing `Source Path` → `Target Path`, `Detected Category`, `Status` (`NEW`, `DUPLICATE`, `RENAMED`, `CONFLICT`).
- **Safe Execution & Rollback:**
  - Default mode: **Copy & Verify** (sources remain untouched until user manually verifies).
  - Write every executed operation into `transaction_log` (SQLite) + export CSV report.
  - Provide a **1-Click Rollback** button that removes copied target files from a specific run ID cleanly.

---

## 4. SQLite Database Schema (`fileforge.db`)
```sql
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
    media_type TEXT, -- IMAGE, DOCUMENT, VIDEO, AUDIO, APP, OTHER
    orientation TEXT, -- PORTRAIT, LANDSCAPE, SQUARE, NULL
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
    action TEXT NOT NULL, -- COPY, SKIP_DUPLICATE, EXCLUDED
    status TEXT NOT NULL DEFAULT 'PENDING' -- PENDING, DONE, ERROR, ROLLED_BACK
);
```

> Implementation note: the authoritative schema lives in `src-tauri/src/db/` (`schema.sql` = migration 1, `migration_002.sql`, …) and is versioned via `PRAGMA user_version`. Migration 1 matches the schema above; `percent_of_parent` (Module A) is computed at query time from `total_size_bytes`. Migration 2 (Phase 2) adds `directories.modified_at`/`depth`, scan bookkeeping columns on `roots`, `exclusions` (path-keyed, survive rescans) and `scan_errors`. Migration 3 (Phase 3) adds `duplicate_keepers` (manual keeper choice per SHA-256, path-keyed), a key/value `settings` table (duplicate action) and indexes for the hash stages. Migration 4 indexes the columns that reference `files(id)` (`duplicate_of_file_id`, `migration_items.source_file_id`) so deleting file rows on a rescan stays fast. Migration 5 (Phase 4) adds `files.doc_date`, `suggested_name`, `classify_source`, `classified_at` (NULL = not yet classified) plus indexes; classifier settings and the blueprint are JSON in `settings`. Migration 6 (Phase 5) recreates the (until then unused) `migration_runs`/`migration_items` with the planner/executor columns (`migration_items.source_file_id` is nullable with ON DELETE SET NULL so plans survive rescans) and adds `transaction_log`, which rollback replays backwards.

---

## 5. UI Layout & Navigation Structure

- **Left Sidebar (Fixed 240px, Dark `#121212`):**
  - App Logo (`FileForge`) + Version badge
  - Navigation Tabs:
    1. `1. Laufwerke & Scan` (Configure Sources with priority drag-order + Target Vault + Start/Pause Scan)
    2. `2. TreeSize Analyse` (Hierarchical Size Bar Tree + Interactive Treemap + Top 100 Largest Files)
    3. `3. Duplikate` (Grouped SHA-256 duplicate clusters across drives with space-saved metrics)
    4. `4. Sortier-Regeln` (Target Folder Blueprint editor + Image orientation & rename rules + Document OCR/Keyword/Ollama rules)
    5. `5. Vorschau & Start` (Dry-Run simulation table, conflict resolver, live progress bar, and Run History / Undo)
- **Top Status Bar:** Shows active SQLite index stats (Total Indexed Files, Total Size, Duplicates Found) and Ollama connection status badge (`Offline / Connected`).

---

## 6. Phased Implementation Roadmap (Execute Step-by-Step)

1. **Phase 1 – Scaffolding & Storage Foundation:**
   - Initialize Tauri v2 + React + TypeScript + Tailwind CSS project structure (`src-tauri` + `src`).
   - Implement SQLite schema initialization (`rusqlite` with WAL mode) and CRUD commands for `roots`.
   - Build the dark-mode shell layout (`#121212` with `#FF6B2B` Forge Orange accents) and View 1 (`Laufwerke & Scan`).
2. **Phase 2 – High-Speed Parallel Scanner & TreeSize Engine:**
   - Implement multi-threaded directory walker (`jwalk` + `rayon`) that populates `directories` and `files` and computes bottom-up folder sizes in SQLite.
   - Build View 2 (`TreeSize Analyse`): virtualized expandable Tree Table with proportional size bars + interactive Treemap component + Top Largest Files list.
3. **Phase 3 – 3-Stage Deduplication Engine:**
   - Implement `size_bytes` → `blake3` partial hash → `sha256` full hash pipeline with priority resolution across multiple drives.
   - Build View 3 (`Duplikate`) showing cross-drive duplicate groups and recoverable storage.
4. **Phase 4 – Media & Document Classifier + Blueprint Engine:**
   - Implement image orientation (`Hochformat`/`Querformat`) + EXIF date extraction (`image` + `kamadak-exif`).
   - Implement PDF/Office text extraction + German/English keyword classifier + optional Ollama JSON classifier.
   - Build View 4 (`Sortier-Regeln`) with editable default structure (`01_Bilder`, `02_Dokumente`, `03_Apps`, `04_Musik`, `05_Videos`) and live filename template preview.
5. **Phase 5 – Dry-Run Simulator, Copy Execution & Undo:**
   - Implement Dry-Run planner generating `migration_items` in SQLite, collision-safe target path resolver, buffered file copy with progress events, CSV export, and 1-Click Rollback.
   - Build View 5 (`Vorschau & Start`).

---

## 7. Coding Standards & Constraints for Claude Code

- **Complete Files Only:** Always write complete, self-contained Rust modules and React components; never leave `// TODO` stubs for core logic.
- **Non-Blocking UI:** All filesystem scans, hashing, OCR, and file copy operations MUST run on background Tokio/Rayon worker threads and communicate via Tauri commands and typed events (`app.emit(...)`).
- **Windows Path Safety:** Handle Windows extended-length paths (`\\?\`), UNC paths (`\\server\share`), locked system folders (`System Volume Information`, `$RECYCLE.BIN`), and invalid filename characters gracefully without panicking.
- **No Destructive Defaults:** Never delete source files automatically; always default to `Copy` + `Skip Duplicate` with full SQLite transaction logging.
