//! Tauri commands exposed to the frontend (`invoke("…")`).
//!
//! Database work runs on Tauri's blocking thread pool via [`run_db`], so a
//! slow disk or a long transaction never blocks the UI thread.

use std::path::PathBuf;
use std::sync::Arc;

use serde::Serialize;
use tauri::State;

use crate::db::roots::{self, Root};
use crate::db::stats::{self, IndexStats};
use crate::db::Database;
use crate::error::{AppError, AppResult};
use crate::fs_probe::{self, PathInspection};
use crate::ollama::{self, OllamaStatus, DEFAULT_OLLAMA_URL};
use crate::volumes::{self, Volume};

pub struct AppState {
    pub db: Arc<Database>,
    pub db_path: PathBuf,
    pub http: reqwest::Client,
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
