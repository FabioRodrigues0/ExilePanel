// BD própria do ExilePanel — dados DO USER (conta/personagens), separada da
// BD de dados gerais de jogo. Wrapper Tauri sobre `core::db`.
use rusqlite::Connection;
use std::path::PathBuf;
use std::sync::Mutex;
use tauri::{AppHandle, Manager};

#[allow(unused_imports)]
pub use core::db::{in_read_txn, init_connection, migrate, open_file};

pub struct DbState(pub Mutex<Connection>);

fn db_path(app: &AppHandle) -> Result<PathBuf, String> {
    let dir = app
        .path()
        .app_data_dir()
        .map_err(|e| format!("data dir indisponível: {e}"))?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir.join("exilepanel.db"))
}

pub fn open(app: &AppHandle) -> Result<Connection, String> {
    open_file(db_path(app)?)
}

thread_local! {
    static READ_CONN: std::cell::RefCell<Option<(PathBuf, Connection)>> = const { std::cell::RefCell::new(None) };
}

pub fn with_read<T>(app: &AppHandle, f: impl FnOnce(&Connection) -> Result<T, String>) -> Result<T, String> {
    let path = db_path(app)?;
    READ_CONN.with(|cell| {
        let mut slot = cell.borrow_mut();
        if slot.as_ref().map_or(true, |(p, _)| *p != path) {
            let conn = Connection::open(&path).map_err(|e| e.to_string())?;
            conn.busy_timeout(std::time::Duration::from_secs(5)).map_err(|e| e.to_string())?;
            conn.set_prepared_statement_cache_capacity(256);
            *slot = Some((path, conn));
        }
        let conn = &slot.as_ref().unwrap().1;
        in_read_txn(conn, f)
    })
}
