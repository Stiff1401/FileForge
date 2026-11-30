//! Tauri commands exposed to the frontend (`invoke("…")`).
//!
//! Database work runs on Tauri's blocking thread pool via [`run_db`], so a
//! slow disk or a long transaction never blocks the UI thread.

use std::path::PathBuf;
use std::sync::Arc;

use serde::Serialize;
use tauri::State;

use crate::db::duplicates::{self, DuplicateAction, DuplicateSummary, GroupFilter, GroupPage, ResolveResult};
use crate::db::roots::{self, Root};
use crate::db::stats::{self, IndexStats};
use crate::db::tree::{self, ChartLimits, ChartNode, Crumb, DirListing, LargeFile, ScanErrorRow, ScannedRoot};
use crate::db::Database;
use crate::dedupe::{DedupeManager, DedupeStatus};
use crate::error::{AppError, AppResult};
use crate::fs_probe::{self, PathInspection};
use crate::ollama::{self, OllamaStatus, DEFAULT_OLLAMA_URL};
use crate::scan::{ScanManager, ScanStatus};
use crate::volumes::{self, Volume};

pub struct AppState {
    pub db: Arc<Database>,
    pub db_path: PathBuf,
    pub http: reqwest::Client,
    pub scans: Arc<ScanManager>,
    pub dedupe: Arc<DedupeManager>,
}

async fn run_db<T, F>(state: &State<'_, AppState>, f: F) -> AppResult<T>
where
    T: Send + 'static,
    F: FnOnce(&mut rusqlite::Connection) -> AppResult<T> + Send + 'static,
{
    let db = Arc::clone(&state.db);
    tauri::async_runtime::spawn_blocking(move || db.with_conn(f))
        .await
        .map_err(|e| AppError::Internal(e.to_string()))?
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppInfo {
    pub version: String,
    pub db_path: String,
    pub journal_mode: String,
    pub schema_version: i64,
}

#[tauri::command]
pub fn get_app_info(app: tauri::AppHandle, state: State<'_, AppState>) -> AppInfo {
    AppInfo {
        version: app.package_info().version.to_string(),
        db_path: state.db_path.display().to_string(),
        journal_mode: state.db.journal_mode().to_string(),
        schema_version: crate::db::SCHEMA_VERSION,
    }
}

#[tauri::command]
pub async fn list_roots(state: State<'_, AppState>) -> AppResult<Vec<Root>> {
    run_db(&state, |c| roots::list_roots(c)).await
}

#[tauri::command]
pub async fn add_source_root(state: State<'_, AppState>, path: String, label: Option<String>) -> AppResult<Root> {
    run_db(&state, move |c| roots::add_source(c, &path, label)).await
}

#[tauri::command]
pub async fn set_target_root(state: State<'_, AppState>, path: String, label: Option<String>) -> AppResult<Root> {
    run_db(&state, move |c| roots::set_target(c, &path, label)).await
}

#[tauri::command]
pub async fn update_root_label(state: State<'_, AppState>, id: i64, label: Option<String>) -> AppResult<Root> {
    run_db(&state, move |c| roots::update_label(c, id, label)).await
}

#[tauri::command]
pub async fn remove_root(state: State<'_, AppState>, id: i64) -> AppResult<()> {
    run_db(&state, move |c| roots::remove_root(c, id)).await
}

#[tauri::command]
pub async fn reorder_sources(state: State<'_, AppState>, ordered_ids: Vec<i64>) -> AppResult<Vec<Root>> {
    run_db(&state, move |c| roots::reorder_sources(c, &ordered_ids)).await
}

#[tauri::command]
pub async fn inspect_path(path: String) -> AppResult<PathInspection> {
    fs_probe::inspect(path).await
}

#[tauri::command]
pub async fn get_index_stats(state: State<'_, AppState>) -> AppResult<IndexStats> {
    run_db(&state, |c| stats::index_stats(c)).await
}

#[tauri::command]
pub async fn check_ollama(state: State<'_, AppState>) -> AppResult<OllamaStatus> {
    Ok(ollama::probe(&state.http, DEFAULT_OLLAMA_URL).await)
}

#[tauri::command]
pub async fn list_volumes() -> AppResult<Vec<Volume>> {
    tauri::async_runtime::spawn_blocking(volumes::list_volumes)
        .await
        .map_err(|e| AppError::Internal(e.to_string()))
}

// ---------------------------------------------------------------------------
// Scan (Phase 2)
// ---------------------------------------------------------------------------

/// Starts a background scan of the given roots (all when omitted). Progress
/// arrives as `scan://progress` events, the result as `scan://finished`.
#[tauri::command]
pub async fn start_scan(app: tauri::AppHandle, state: State<'_, AppState>, root_ids: Option<Vec<i64>>) -> AppResult<Vec<Root>> {
    let scans = Arc::clone(&state.scans);
    let db = Arc::clone(&state.db);
    tauri::async_runtime::spawn_blocking(move || scans.start(app, db, root_ids))
        .await
        .map_err(|e| AppError::Internal(e.to_string()))?
}

#[tauri::command]
pub fn pause_scan(state: State<'_, AppState>) -> AppResult<()> {
    state.scans.set_paused(true)
}

#[tauri::command]
pub fn resume_scan(state: State<'_, AppState>) -> AppResult<()> {
    state.scans.set_paused(false)
}

#[tauri::command]
pub fn cancel_scan(state: State<'_, AppState>) {
    state.scans.cancel();
}

#[tauri::command]
pub fn get_scan_status(state: State<'_, AppState>) -> ScanStatus {
    state.scans.status()
}

// ---------------------------------------------------------------------------
// TreeSize queries (Phase 2)
// ---------------------------------------------------------------------------

const DEFAULT_FILE_LIMIT: usize = 2_000;
const MAX_FILE_LIMIT: usize = 20_000;

#[tauri::command]
pub async fn list_scanned_roots(state: State<'_, AppState>) -> AppResult<Vec<ScannedRoot>> {
    run_db(&state, |c| tree::scanned_roots(c)).await
}

#[tauri::command]
pub async fn list_children(state: State<'_, AppState>, dir_id: i64, file_limit: Option<usize>) -> AppResult<DirListing> {
    let limit = file_limit.unwrap_or(DEFAULT_FILE_LIMIT).min(MAX_FILE_LIMIT);
    run_db(&state, move |c| tree::list_children(c, dir_id, limit)).await
}

#[tauri::command]
pub async fn get_breadcrumbs(state: State<'_, AppState>, dir_id: i64) -> AppResult<Vec<Crumb>> {
    run_db(&state, move |c| tree::ancestors(c, dir_id)).await
}

#[tauri::command]
pub async fn get_chart(state: State<'_, AppState>, dir_id: i64, depth: Option<usize>) -> AppResult<ChartNode> {
    let limits = ChartLimits {
        depth: depth.unwrap_or(ChartLimits::default().depth).clamp(1, 8),
        ..ChartLimits::default()
    };
    run_db(&state, move |c| tree::chart(c, dir_id, &limits)).await
}

#[tauri::command]
pub async fn get_largest_files(
    state: State<'_, AppState>,
    root_id: Option<i64>,
    dir_id: Option<i64>,
    limit: Option<usize>,
) -> AppResult<Vec<LargeFile>> {
    let limit = limit.unwrap_or(100).clamp(1, 1_000);
    run_db(&state, move |c| tree::largest_files(c, root_id, dir_id, limit)).await
}

#[tauri::command]
pub async fn get_file_dir(state: State<'_, AppState>, file_id: i64) -> AppResult<i64> {
    run_db(&state, move |c| tree::dir_of_file(c, file_id)).await
}

/// Marks a folder/file as excluded from consolidation (or removes the mark).
/// Only the index changes; nothing on disk is touched.
#[tauri::command]
pub async fn set_excluded(state: State<'_, AppState>, path: String, is_dir: bool, excluded: bool) -> AppResult<()> {
    run_db(&state, move |c| tree::set_excluded(c, &path, is_dir, excluded)).await
}

#[tauri::command]
pub async fn list_exclusions(state: State<'_, AppState>) -> AppResult<Vec<String>> {
    run_db(&state, |c| tree::list_exclusions(c)).await
}

#[tauri::command]
pub async fn list_scan_errors(state: State<'_, AppState>, root_id: i64) -> AppResult<Vec<ScanErrorRow>> {
    run_db(&state, move |c| tree::scan_errors(c, root_id, 500)).await
}

// ---------------------------------------------------------------------------
// Duplicates (Phase 3)
// ---------------------------------------------------------------------------

#[tauri::command]
pub async fn start_dedupe(app: tauri::AppHandle, state: State<'_, AppState>, min_size_bytes: Option<u64>) -> AppResult<()> {
    let dedupe = Arc::clone(&state.dedupe);
    let db = Arc::clone(&state.db);
    tauri::async_runtime::spawn_blocking(move || dedupe.start(app, db, min_size_bytes.unwrap_or(1)))
        .await
        .map_err(|e| AppError::Internal(e.to_string()))?
}

#[tauri::command]
pub fn pause_dedupe(state: State<'_, AppState>) -> AppResult<()> {
    state.dedupe.set_paused(true)
}

#[tauri::command]
pub fn resume_dedupe(state: State<'_, AppState>) -> AppResult<()> {
    state.dedupe.set_paused(false)
}

#[tauri::command]
pub fn cancel_dedupe(state: State<'_, AppState>) {
    state.dedupe.cancel();
}

#[tauri::command]
pub fn get_dedupe_status(state: State<'_, AppState>) -> DedupeStatus {
    state.dedupe.status()
}

#[tauri::command]
pub async fn get_duplicate_summary(state: State<'_, AppState>) -> AppResult<DuplicateSummary> {
    run_db(&state, |c| duplicates::summary(c)).await
}

#[tauri::command]
pub async fn list_duplicate_groups(state: State<'_, AppState>, filter: GroupFilter) -> AppResult<GroupPage> {
    run_db(&state, move |c| duplicates::list_groups(c, &filter)).await
}

#[tauri::command]
pub async fn set_duplicate_keeper(state: State<'_, AppState>, file_id: i64) -> AppResult<ResolveResult> {
    ensure_no_dedupe(&state)?;
    run_db(&state, move |c| duplicates::set_keeper(c, file_id)).await
}

/// Drops the manual choice for a group and lets the priority rules decide.
#[tauri::command]
pub async fn reset_duplicate_keeper(state: State<'_, AppState>, sha256: String) -> AppResult<ResolveResult> {
    ensure_no_dedupe(&state)?;
    run_db(&state, move |c| {
        c.execute("DELETE FROM duplicate_keepers WHERE sha256_hash = ?1", [&sha256])?;
        duplicates::resolve_all(c)
    })
    .await
}

/// Writes the report to `path` (chosen in a save dialog). Returns the row count.
#[tauri::command]
pub async fn export_duplicates_csv(state: State<'_, AppState>, path: String) -> AppResult<u64> {
    if path.trim().is_empty() {
        return Err(AppError::Validation("Kein Speicherort gewählt.".into()));
    }
    run_db(&state, move |c| duplicates::export_csv(c, std::path::Path::new(&path))).await
}

#[tauri::command]
pub async fn set_duplicate_action(state: State<'_, AppState>, action: DuplicateAction) -> AppResult<()> {
    run_db(&state, move |c| duplicates::set_action(c, action)).await
}

fn ensure_no_dedupe(state: &State<'_, AppState>) -> AppResult<()> {
    if state.dedupe.status().running {
        return Err(AppError::Validation("Die Duplikatsuche läuft noch. Bitte warten, bis sie fertig ist.".into()));
    }
    Ok(())
}
