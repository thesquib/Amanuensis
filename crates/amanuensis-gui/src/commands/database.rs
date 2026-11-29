use std::path::Path;

use tauri::{Manager, State};

use amanuensis_core::{Database, LogParser};

use crate::state::AppState;

/// Open (or create) a database at the given path.
/// Re-finalizes characters so profession detection uses the latest algorithm.
#[tauri::command]
pub async fn open_database(path: String, app: tauri::AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    // Async (off the main thread), so opens could overlap (React StrictMode runs the startup
    // effect twice): holding the path lock throughout runs them one at a time and keeps the
    // database and its path from different opens.
    let mut path_guard = state.db_path.lock().map_err(|e| format!("Lock poisoned: {e}"))?;
    let db = Database::open(&path).map_err(|e| e.to_string())?;
    // Re-run profession detection so existing DBs pick up algorithm fixes
    let parser = LogParser::new(db).map_err(|e| e.to_string())?;
    parser.finalize_characters().map_err(|e| e.to_string())?;
    super::rank::backup_all(&app, parser.db());
    *state.db.lock().map_err(|e| format!("Lock poisoned: {e}"))? = Some(parser.into_db());
    *path_guard = Some(path);
    Ok(())
}

/// Get the default database path in the app's data directory.
#[tauri::command]
pub fn get_default_db_path(app: tauri::AppHandle) -> Result<String, String> {
    let dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir.join("amanuensis.db").to_string_lossy().into_owned())
}

/// Check if a database file exists at a path (for auto-detection).
#[tauri::command]
pub fn check_db_exists(path: String) -> bool {
    Path::new(&path).exists()
}

/// Reset the database: clear all log-derived data while preserving rank overrides.
#[tauri::command]
pub fn reset_database(state: State<'_, AppState>) -> Result<(), String> {
    state.with_db(|db| db.reset_log_data().map_err(|e| e.to_string()))
}

/// Delete all data: completely wipes characters, trainers, kills, pets, lastys, and all logs.
/// No data is preserved. The database file remains open and ready for a fresh scan.
#[tauri::command]
pub fn delete_all_data(state: State<'_, AppState>) -> Result<(), String> {
    state.with_db(|db| db.delete_all_data().map_err(|e| e.to_string()))
}

/// Reveal the database file in the OS file manager (Finder/Explorer/Nautilus).
#[tauri::command]
pub fn reveal_database(path: String) -> Result<(), String> {
    reveal_path(&path)
}

/// Reveal a log file a search result came from. Only files this database has
/// scanned are revealed, and a missing file (e.g. on an unplugged drive) gets a
/// real error rather than a file manager that silently opens nowhere.
#[tauri::command]
pub fn reveal_log_file(path: String, state: State<'_, AppState>) -> Result<(), String> {
    state.with_db(|db| check_revealable_log(db, Path::new(&path)))?;
    reveal_path(&path)
}

fn check_revealable_log(db: &Database, path: &Path) -> Result<(), String> {
    let known = db
        .is_log_scanned(&path.to_string_lossy())
        .map_err(|e| e.to_string())?;
    if !known {
        return Err(format!("Not a scanned log file: {}", path.display()));
    }
    if !path.exists() {
        return Err(format!(
            "Log file not found at {}. If your logs are on an external drive, make sure it is connected.",
            path.display()
        ));
    }
    Ok(())
}

/// Select `path` in the OS file manager (Linux opens its folder instead).
fn reveal_path(path: &str) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        super::external::spawn_clean("open", &["-R", path]).map_err(|e| e.to_string())?;
    }
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("explorer")
            .arg(format!("/select,{path}"))
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    #[cfg(target_os = "linux")]
    {
        let parent = std::path::Path::new(path)
            .parent()
            .unwrap_or(std::path::Path::new("/"))
            .to_string_lossy()
            .into_owned();
        // Via `spawn_clean`: a bare `xdg-open` inherits the AppImage's library paths and
        // dies on the host's file manager. See `commands::external`.
        super::external::spawn_clean("xdg-open", &[&parent]).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Import data from a Scribius (Core Data) database into a new Amanuensis database.
/// After import, the new database is opened in the app state.
#[tauri::command]
pub fn import_scribius_db(
    scribius_path: String,
    output_path: String,
    force: bool,
    state: State<'_, AppState>,
) -> Result<amanuensis_core::ImportResult, String> {
    let result = amanuensis_core::import_scribius(
        Path::new(&scribius_path),
        &output_path,
        force,
    )
    .map_err(|e| e.to_string())?;

    // Open the newly created database in app state
    let mut path_guard = state.db_path.lock().map_err(|e| format!("Lock poisoned: {e}"))?;
    let db = Database::open(&output_path).map_err(|e| e.to_string())?;
    *state.db.lock().map_err(|e| format!("Lock poisoned: {e}"))? = Some(db);
    *path_guard = Some(output_path);

    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_scanned_existing_logs_are_revealable() {
        let dir = std::env::temp_dir().join(format!("amanuensis-reveal-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let present = dir.join("CL Log present.txt");
        std::fs::write(&present, "x").unwrap();
        let gone = dir.join("CL Log gone.txt");

        let db = Database::open_in_memory().unwrap();
        let id = db.get_or_create_character("Fen").unwrap();
        for p in [&present, &gone] {
            db.mark_log_scanned(id, &p.to_string_lossy(), "h", 1, "2026-10-08").unwrap();
        }

        assert!(check_revealable_log(&db, &present).is_ok());
        let err = check_revealable_log(&db, &gone).unwrap_err();
        assert!(err.contains("not found"), "{err}");
        let err = check_revealable_log(&db, &dir.join("unscanned.txt")).unwrap_err();
        assert!(err.contains("Not a scanned log"), "{err}");

        std::fs::remove_dir_all(&dir).unwrap();
    }
}
