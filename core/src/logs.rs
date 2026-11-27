use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ErrorLogRow {
    pub id: i64,
    pub occurred_at: String,
    pub context: String,
    pub message: String,
}

pub fn log_client_error(conn: &Connection, context: &str, message: &str) -> Result<(), String> {
    conn.execute(
        "INSERT INTO error_logs (context, message) VALUES (?1, ?2)",
        rusqlite::params![context, message],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn list_error_logs(conn: &Connection) -> Result<Vec<ErrorLogRow>, String> {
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

pub fn clear_error_logs(conn: &Connection) -> Result<(), String> {
    conn.execute("DELETE FROM error_logs", [])
        .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn count_error_logs(conn: &Connection) -> Result<i64, String> {
    conn.query_row("SELECT COUNT(*) FROM error_logs", [], |row| row.get(0))
        .optional()
        .map_err(|e| e.to_string())
        .map(|v| v.unwrap_or(0))
}
