// Log de erros local — wrapper Tauri sobre `core::logs`.
use tauri::{AppHandle, Manager};

use crate::db::DbState;
pub use core::logs::ErrorLogRow;

#[tauri::command]
pub fn log_client_error(app: AppHandle, context: String, message: String) -> Result<(), String> {
    let db = app.state::<DbState>();
    let conn = db.0.lock().unwrap();
    core::logs::log_client_error(&conn, &context, &message)
}

#[tauri::command]
pub fn list_error_logs(app: AppHandle) -> Result<Vec<ErrorLogRow>, String> {
    let db = app.state::<DbState>();
    let conn = db.0.lock().unwrap();
    core::logs::list_error_logs(&conn)
}

#[tauri::command]
pub fn clear_error_logs(app: AppHandle) -> Result<(), String> {
    let db = app.state::<DbState>();
    let conn = db.0.lock().unwrap();
    core::logs::clear_error_logs(&conn)
}

#[tauri::command]
pub fn count_error_logs(app: AppHandle) -> Result<i64, String> {
    let db = app.state::<DbState>();
    let conn = db.0.lock().unwrap();
    core::logs::count_error_logs(&conn)
}
