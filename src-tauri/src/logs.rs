// Log de erros local (M11, ver SPEC.md) — guarda em SQLite (`error_logs`,
// ver db.rs) o texto de qualquer erro que o frontend apanhe (tanto os que
// vêm do backend via rejeição do `invoke` quanto erros só do frontend).
// `context` identifica de onde veio (ex.: "stashes.calculate_currency",
// "price_check.hotkey") — sem isso um log só com a mensagem não dá pra
// saber que parte da app falhou.
//
// O user pediu também envio pra uma BD centralizada quando houver internet,
// pra conseguir ver erros de OUTROS users quando a app tiver mais que um
// (`error_logs.synced` já existe pronto pra isso) — não implementado ainda,
// precisa de decidir que backend recebe isto (endpoint próprio? serviço
// tipo Sentry?), ver SPEC.md "Por decidir".
use rusqlite::OptionalExtension;
use tauri::{AppHandle, Manager};

use crate::db::DbState;

#[derive(serde::Serialize)]
pub struct ErrorLogRow {
    pub id: i64,
    pub occurred_at: String,
    pub context: String,
    pub message: String,
}

#[tauri::command]
pub fn log_client_error(app: AppHandle, context: String, message: String) -> Result<(), String> {
    let db = app.state::<DbState>();
    let conn = db.0.lock().unwrap();
    conn.execute(
        "INSERT INTO error_logs (context, message) VALUES (?1, ?2)",
        rusqlite::params![context, message],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

// Mais recentes primeiro — é o que interessa ver primeiro numa lista de
// debug. Limite de 500 evita a UI (e a query) crescerem sem fim numa conta
// usada há meses; log antigo a mais deixa de interessar pra debug do dia a
// dia (o objetivo aqui é diagnóstico, não auditoria completa).
#[tauri::command]
pub fn list_error_logs(app: AppHandle) -> Result<Vec<ErrorLogRow>, String> {
    let db = app.state::<DbState>();
    let conn = db.0.lock().unwrap();
    let mut stmt = conn
        .prepare(
            "SELECT id, occurred_at, context, message
             FROM error_logs
             ORDER BY occurred_at DESC, id DESC
             LIMIT 500",
        )
        .map_err(|e| e.to_string())?;

    let rows = stmt
        .query_map([], |row| {
            Ok(ErrorLogRow {
                id: row.get(0)?,
                occurred_at: row.get(1)?,
                context: row.get(2)?,
                message: row.get(3)?,
            })
        })
        .map_err(|e| e.to_string())?;

    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn clear_error_logs(app: AppHandle) -> Result<(), String> {
    let db = app.state::<DbState>();
    let conn = db.0.lock().unwrap();
    conn.execute("DELETE FROM error_logs", [])
        .map_err(|e| e.to_string())?;
    Ok(())
}

// Usado só pelo badge de contagem em Settings (mostrar "12 erros" sem
// carregar as 500 linhas todas pra UI só pra contar).
#[tauri::command]
pub fn count_error_logs(app: AppHandle) -> Result<i64, String> {
    let db = app.state::<DbState>();
    let conn = db.0.lock().unwrap();
    conn.query_row("SELECT COUNT(*) FROM error_logs", [], |row| row.get(0))
        .optional()
        .map_err(|e| e.to_string())
        .map(|v| v.unwrap_or(0))
}
