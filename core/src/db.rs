use rusqlite::Connection;
use std::path::Path;

pub fn open_file(path: impl AsRef<Path>) -> Result<Connection, String> {
    let path = path.as_ref();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let conn = Connection::open(path).map_err(|e| e.to_string())?;
    init_connection(&conn)?;
    Ok(conn)
}

pub fn init_connection(conn: &Connection) -> Result<(), String> {
    conn.execute_batch("PRAGMA foreign_keys = ON;").map_err(|e| e.to_string())?;
    conn.pragma_update(None, "journal_mode", "WAL").map_err(|e| e.to_string())?;
    conn.busy_timeout(std::time::Duration::from_secs(5)).map_err(|e| e.to_string())?;
    migrate(conn)?;
    Ok(())
}

pub fn in_read_txn<T>(conn: &Connection, f: impl FnOnce(&Connection) -> Result<T, String>) -> Result<T, String> {
    if !conn.is_autocommit() {
        return f(conn);
    }
    conn.execute_batch("BEGIN").map_err(|e| e.to_string())?;
    let out = f(conn);
    if conn.execute_batch("COMMIT").is_err() {
        conn.execute_batch("ROLLBACK").ok();
    }
    out
}

pub fn migrate(conn: &Connection) -> Result<(), String> {
    conn.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS account_value_snapshots (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            taken_at TEXT NOT NULL DEFAULT (datetime('now')),
            game TEXT NOT NULL,
            league TEXT NOT NULL,
            total_primary REAL NOT NULL,
            total_secondary REAL NOT NULL,
            primary_currency TEXT NOT NULL,
            secondary_currency TEXT NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_account_value_snapshots_game_league
            ON account_value_snapshots (game, league, taken_at);

        CREATE TABLE IF NOT EXISTS account_value_snapshot_items (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            snapshot_id INTEGER NOT NULL REFERENCES account_value_snapshots(id) ON DELETE CASCADE,
            name TEXT NOT NULL,
            icon TEXT,
            quantity INTEGER NOT NULL,
            unit_value REAL NOT NULL,
            total_value REAL NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_account_value_snapshot_items_snapshot
            ON account_value_snapshot_items (snapshot_id);
        CREATE INDEX IF NOT EXISTS idx_account_value_snapshot_items_name
            ON account_value_snapshot_items (name);

        CREATE TABLE IF NOT EXISTS error_logs (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            occurred_at TEXT NOT NULL DEFAULT (datetime('now')),
            context TEXT NOT NULL,
            message TEXT NOT NULL,
            synced INTEGER NOT NULL DEFAULT 0
        );
        CREATE INDEX IF NOT EXISTS idx_error_logs_occurred_at
            ON error_logs (occurred_at);

        CREATE TABLE IF NOT EXISTS characters (
            game TEXT NOT NULL CHECK (game IN ('poe1', 'poe2')),
            name TEXT NOT NULL,
            class TEXT NOT NULL,
            level INTEGER NOT NULL,
            league TEXT,
            data TEXT NOT NULL,
            imported_at TEXT NOT NULL DEFAULT (datetime('now')),
            PRIMARY KEY (game, name)
        );
        CREATE TABLE IF NOT EXISTS character_items (
            game TEXT NOT NULL, character TEXT NOT NULL, item_id TEXT NOT NULL,
            container TEXT NOT NULL,
            slot TEXT, x INTEGER, y INTEGER,
            parent_item_id TEXT, socket_index INTEGER,
            rarity TEXT, name TEXT, base_type TEXT, ilvl INTEGER, quality INTEGER,
            corrupted INTEGER NOT NULL DEFAULT 0,
            base_known INTEGER NOT NULL DEFAULT 0,
            unique_known INTEGER NOT NULL DEFAULT 0,
            armour INTEGER, evasion INTEGER, energy_shield INTEGER, ward INTEGER, spirit INTEGER,
            data TEXT NOT NULL,
            PRIMARY KEY (game, character, item_id)
        );
        CREATE TABLE IF NOT EXISTS character_socketed (
            game TEXT NOT NULL, character TEXT NOT NULL, host_item_id TEXT NOT NULL,
            socket_index INTEGER NOT NULL, socket_group INTEGER,
            kind TEXT NOT NULL,
            item_id TEXT, name TEXT,
            PRIMARY KEY (game, character, host_item_id, socket_index)
        );
        CREATE TABLE IF NOT EXISTS character_skills (
            game TEXT NOT NULL, character TEXT NOT NULL,
            group_index INTEGER NOT NULL, position INTEGER NOT NULL,
            item_id TEXT, host_item_id TEXT, source TEXT,
            name TEXT NOT NULL, granted_effect_id TEXT,
            support INTEGER NOT NULL DEFAULT 0, level INTEGER, quality INTEGER,
            PRIMARY KEY (game, character, group_index, position)
        );
        CREATE TABLE IF NOT EXISTS character_passives (
            game TEXT NOT NULL, character TEXT NOT NULL, node_id INTEGER NOT NULL,
            kind TEXT NOT NULL,
            weapon_set INTEGER, mastery_effect INTEGER,
            override_source TEXT,
            known INTEGER NOT NULL DEFAULT 1,
            PRIMARY KEY (game, character, node_id)
        );
        CREATE TABLE IF NOT EXISTS character_mod_lines (
            game TEXT NOT NULL, character TEXT NOT NULL,
            owner_type TEXT NOT NULL,
            owner_id TEXT NOT NULL, line_index INTEGER NOT NULL,
            kind TEXT NOT NULL,
            text TEXT NOT NULL, template TEXT NOT NULL,
            "values" TEXT NOT NULL,
            stat_status TEXT,
            flags TEXT,
            link_kind TEXT, link_ref TEXT, link_detail TEXT,
            active INTEGER NOT NULL DEFAULT 1,
            PRIMARY KEY (game, character, owner_type, owner_id, line_index)
        );
        CREATE INDEX IF NOT EXISTS idx_character_mod_lines_template ON character_mod_lines (game, template);
        CREATE TABLE IF NOT EXISTS character_choices (
            game TEXT NOT NULL, character TEXT NOT NULL, kind TEXT NOT NULL, value TEXT,
            PRIMARY KEY (game, character, kind)
        );
        CREATE TABLE IF NOT EXISTS character_config (
            game TEXT NOT NULL, character TEXT NOT NULL, input TEXT NOT NULL,
            PRIMARY KEY (game, character)
        );
        -- `enableGlobal1/2` do PoB por gem (efeito 1 = o da gem, 2 = o
        -- `secondaryGrantedEffectId`, ex. Vaal Haste / Haste). Sem linha =
        -- default do import do PoB (1 ligado, 2 desligado). Fora de
        -- character_skills pra sobreviver ao reimport.
        CREATE TABLE IF NOT EXISTS character_gem_effects (
            game TEXT NOT NULL, character TEXT NOT NULL, gem_id TEXT NOT NULL,
            effect INTEGER NOT NULL, enabled INTEGER NOT NULL,
            PRIMARY KEY (game, character, gem_id, effect)
        );
        CREATE TABLE IF NOT EXISTS character_link_status (
            game TEXT NOT NULL, character TEXT NOT NULL,
            linked_at TEXT NOT NULL, source TEXT NOT NULL, tree_version TEXT,
            report TEXT NOT NULL,
            PRIMARY KEY (game, character)
        );
        -- Item sets (variantes de equipamento dentro duma personagem). O set
        -- ATIVO vive nas tabelas character_items/socketed/mod_lines(item); os
        -- outros ficam guardados aqui em JSON (`data`) e trocam-se por swap, por
        -- isso o calc não muda (lê sempre o set ativo nas tabelas normais).
        CREATE TABLE IF NOT EXISTS character_item_sets (
            game TEXT NOT NULL, character TEXT NOT NULL, set_name TEXT NOT NULL,
            active INTEGER NOT NULL DEFAULT 0,
            data TEXT NOT NULL DEFAULT '',
            position INTEGER NOT NULL DEFAULT 0,
            created_at TEXT NOT NULL DEFAULT (datetime('now')),
            PRIMARY KEY (game, character, set_name)
        );
        "#,
    )
    .map_err(|e| e.to_string())?;

    for sql in [
        "ALTER TABLE character_items ADD COLUMN weapon TEXT",
        "ALTER TABLE character_items ADD COLUMN flask TEXT",
        "ALTER TABLE character_items ADD COLUMN source TEXT DEFAULT 'api'",
        // Última vez que a build foi aberta na app (ecrã Builds ordena por isto).
        "ALTER TABLE characters ADD COLUMN last_opened TEXT",
    ] {
        if let Err(e) = conn.execute(sql, []) {
            if !e.to_string().contains("duplicate column") {
                return Err(e.to_string());
            }
        }
    }
    crate::account::valuation::migrate(conn)?;
    crate::account::stashsage::migrate(conn)?;
    Ok(())
}
