//! FileForge backend entry point.

mod classify;
mod commands;
mod db;
mod dedupe;
mod error;
mod fs_probe;
mod jobs;
mod migrate;
mod ollama;
mod paths;
mod scan;
mod volumes;

use std::sync::Arc;

use tauri::Manager;

use commands::AppState;
use db::Database;

pub const DB_FILE_NAME: &str = "fileforge.db";

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let data_dir = app.path().app_data_dir()?;
            let db_path = data_dir.join(DB_FILE_NAME);
            let db = Database::open(&db_path)
                .map_err(|e| format!("Index-Datenbank {} konnte nicht geöffnet werden: {e}", db_path.display()))?;
            // A copy run that was active when the app closed can be resumed.
            db.with_conn(|c| db::migration::mark_interrupted(c))?;
            let http = reqwest::Client::builder()
                .user_agent(concat!("FileForge/", env!("CARGO_PKG_VERSION")))
                .build()?;
            let jobs = Arc::new(jobs::JobLock::default());
            app.manage(AppState {
                db: Arc::new(db),
                db_path,
                http,
                scans: Arc::new(scan::ScanManager::new(Arc::clone(&jobs))),
                dedupe: Arc::new(dedupe::DedupeManager::new(Arc::clone(&jobs))),
                classify: Arc::new(classify::ClassifyManager::new(Arc::clone(&jobs))),
                migrate: Arc::new(migrate::MigrationManager::new(jobs)),
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_app_info,
            commands::list_roots,
            commands::add_source_root,
            commands::set_target_root,
            commands::update_root_label,
            commands::remove_root,
            commands::reorder_sources,
            commands::inspect_path,
            commands::get_index_stats,
            commands::check_ollama,
            commands::list_volumes,
            commands::start_scan,
            commands::pause_scan,
            commands::resume_scan,
            commands::cancel_scan,
            commands::get_scan_status,
            commands::list_scanned_roots,
            commands::list_children,
            commands::get_breadcrumbs,
            commands::get_chart,
            commands::get_largest_files,
            commands::get_file_dir,
            commands::set_excluded,
            commands::list_exclusions,
            commands::list_scan_errors,
            commands::start_dedupe,
            commands::pause_dedupe,
            commands::resume_dedupe,
            commands::cancel_dedupe,
            commands::get_dedupe_status,
            commands::get_duplicate_summary,
            commands::list_duplicate_groups,
            commands::set_duplicate_keeper,
            commands::reset_duplicate_keeper,
            commands::export_duplicates_csv,
            commands::set_duplicate_action,
            commands::start_classify,
            commands::pause_classify,
            commands::resume_classify,
            commands::cancel_classify,
            commands::get_classify_status,
            commands::get_classify_summary,
            commands::get_classifier_settings,
            commands::set_classifier_settings,
            commands::get_blueprint_defaults,
            commands::get_blueprint,
            commands::set_blueprint,
            commands::preview_blueprint,
            commands::render_template_example,
            commands::reset_classification,
            commands::list_ollama_models,
            commands::get_migration_options,
            commands::plan_migration,
            commands::get_plan_summary,
            commands::list_migration_runs,
            commands::list_migration_items,
            commands::start_migration,
            commands::rollback_migration,
            commands::pause_migration,
            commands::resume_migration,
            commands::cancel_migration,
            commands::get_migration_status,
            commands::export_migration_csv,
            commands::delete_migration_run,
        ])
        .run(tauri::generate_context!())
        .expect("FileForge konnte nicht gestartet werden");
}
