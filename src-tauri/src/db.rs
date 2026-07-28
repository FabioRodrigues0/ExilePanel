// BD própria do ExilePanel — dados DO USER (conta/personagens), separada da
// BD de dados gerais de jogo (ExilePanelAdmin, ver SPEC.md "Base de dados de
// jogo"). Fica em `<app_data_dir>/exilepanel.db`, mesmo padrão de
// ExilePanelAdmin/src-tauri/src/db.rs (rusqlite bundled, migrate on open).
use rusqlite::Connection;
use std::path::PathBuf;
use std::sync::Mutex;
use tauri::{AppHandle, Manager};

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
    let conn = Connection::open(db_path(app)?).map_err(|e| e.to_string())?;
    // sqlite não aplica FKs por omissão (é por ligação, não por BD) — sem
    // isto, `ON DELETE CASCADE` em `account_value_snapshot_items` seria
    // ignorado silenciosamente.
    conn.execute_batch("PRAGMA foreign_keys = ON;")
        .map_err(|e| e.to_string())?;
    // WAL: os cálculos leem por ligações próprias (uma por thread, `with_read`)
    // enquanto esta escreve — em WAL leitores e escritor não se bloqueiam.
    // busy_timeout p/ o raro caso de dois escritores.
    conn.pragma_update(None, "journal_mode", "WAL").map_err(|e| e.to_string())?;
    conn.busy_timeout(std::time::Duration::from_secs(5)).map_err(|e| e.to_string())?;
    migrate(&conn)?;
    Ok(conn)
}

thread_local! {
    // Ligação de LEITURA por thread (cálculos). Antes os cálculos prendiam o
    // `DbState` (Mutex da ligação única) do princípio ao fim → serializavam
    // todos e qualquer comando que precisasse da BD esperava (samply
    // 2026-11-10: CPU nunca >1 core, 85% do tempo "busy" do tokio = espera).
    static READ_CONN: std::cell::RefCell<Option<(PathBuf, Connection)>> = const { std::cell::RefCell::new(None) };
}

/// Corre `f` com uma ligação de leitura própria desta thread, dentro de UMA
/// transação de leitura (snapshot consistente + um só lock/`access()` em vez
/// de um por query). Não toca no `DbState`.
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

/// `f` dentro de uma transação de leitura (se a ligação não estiver já numa).
pub fn in_read_txn<T>(conn: &Connection, f: impl FnOnce(&Connection) -> Result<T, String>) -> Result<T, String> {
    if !conn.is_autocommit() {
        return f(conn);
    }
    conn.execute_batch("BEGIN").map_err(|e| e.to_string())?;
    let out = f(conn);
    // Só leituras: COMMIT (ou ROLLBACK se algo correu mal) liberta o snapshot.
    if conn.execute_batch("COMMIT").is_err() {
        conn.execute_batch("ROLLBACK").ok();
    }
    out
}

// Uma linha por cálculo de valor de conta (`account::get_currency_value`,
// M9) — guarda o resultado pra não ter de recalcular só pra reabrir a tab
// (o cálculo bate na trade API/poe.ninja/GGG stash, pode levar minutos numa
// conta grande) e alimenta o gráfico de evolução do valor da conta (pedido
// do user 2026-09-11, mesma ideia do `WealthFullSnapshot` do Sidekick —
// ver reference/sidekick-src/.../Tables/WealthFullSnapshot.cs). `game`+
// `league` porque o valor não é comparável entre ligas/jogos diferentes —
// o histórico filtra sempre pelos dois.
pub(crate) fn migrate(conn: &Connection) -> Result<(), String> {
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

        -- Breakdown item-a-item de cada snapshot (pedido do user 2026-09-11:
        -- "e não é só guardado o valor final? e não o dos items também?") —
        -- mesma ideia do `WealthItem` do Sidekick, mas 1 linha por item POR
        -- snapshot (não upsert num estado atual) porque o objetivo é
        -- histórico: quantas Chaos Orbs tinha a conta em cada cálculo, não
        -- só agora. `ON DELETE CASCADE` porque uma linha de item sem o
        -- snapshot pai não faz sentido nenhum sozinha.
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

        -- Log de erros (M11, ver SPEC.md) — o frontend chama
        -- `log_client_error` em cada `catch` de invoke (ver logs.rs), tanto
        -- pra erros do backend (Result::Err chega ao JS como rejeição do
        -- invoke) quanto do próprio frontend. `synced` reservado pro envio
        -- centralizado futuro (user quer ver erros de OUTROS users quando
        -- houver multi-user) — ainda por decidir que backend recebe isto
        -- (precisa dum servidor, não é só código local), fica como coluna
        -- pronta mas sem uso por agora, nunca marcada 1.
        CREATE TABLE IF NOT EXISTS error_logs (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            occurred_at TEXT NOT NULL DEFAULT (datetime('now')),
            context TEXT NOT NULL,
            message TEXT NOT NULL,
            synced INTEGER NOT NULL DEFAULT 0
        );
        CREATE INDEX IF NOT EXISTS idx_error_logs_occurred_at
            ON error_logs (occurred_at);

        -- Personagens importadas da character API oficial (tab Personagens,
        -- 2026-10-18) — `data` = JSON cru da GGG (objeto `character`:
        -- equipment, jewels, passives, skills no PoE2), lido depois pelo
        -- Calculator. Reimportar substitui o snapshot (uma linha por
        -- personagem e jogo). Ver account/character.rs.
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
        -- Tabelas ligadas da personagem (passo 2 dos "dados ligados pra
        -- Calculator", 2026-10-20) — reconstruídas a partir de `characters.data`
        -- por account/character_link.rs, no import e no "Religar". A
        -- Calculator só lê estas, nunca texto. Ligações por chaves estáveis
        -- do jogo (template da stat line, mod do PoB, unique, node id,
        -- granted_effect_id), não pelos ids internos do Admin.
        CREATE TABLE IF NOT EXISTS character_items (
            game TEXT NOT NULL, character TEXT NOT NULL, item_id TEXT NOT NULL,
            container TEXT NOT NULL,       -- equipment | jewels | skills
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
            kind TEXT NOT NULL,            -- gem | support | rune | soul_core | jewel | other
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
            kind TEXT NOT NULL,            -- tree | cluster | anoint
            weapon_set INTEGER, mastery_effect INTEGER,
            override_source TEXT,          -- ggg (atributo escolhido) | timeless
            known INTEGER NOT NULL DEFAULT 1,
            PRIMARY KEY (game, character, node_id)
        );
        CREATE TABLE IF NOT EXISTS character_mod_lines (
            game TEXT NOT NULL, character TEXT NOT NULL,
            owner_type TEXT NOT NULL,      -- item | node | quest
            owner_id TEXT NOT NULL, line_index INTEGER NOT NULL,
            kind TEXT NOT NULL,            -- explicit | implicit | enchant | rune | bonded | crafted | quest | passive ...
            text TEXT NOT NULL, template TEXT NOT NULL,
            "values" TEXT NOT NULL,        -- números pela ordem dos `#`
            stat_status TEXT,              -- status da stat line no Admin (NULL = sem stat line)
            flags TEXT,
            link_kind TEXT, link_ref TEXT, link_detail TEXT,
            active INTEGER NOT NULL DEFAULT 1, -- 0 = não dá stats à personagem (gems, runes já somadas no pai)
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
        CREATE TABLE IF NOT EXISTS character_link_status (
            game TEXT NOT NULL, character TEXT NOT NULL,
            linked_at TEXT NOT NULL, source TEXT NOT NULL, tree_version TEXT,
            report TEXT NOT NULL,
            PRIMARY KEY (game, character)
        );
        "#,
    )
    .map_err(|e| e.to_string())?;
    // Colunas acrescentadas depois da tabela existir (SQLite não tem
    // `ADD COLUMN IF NOT EXISTS` — o erro "duplicate column" = já existe).
    // `weapon`: dano/crit/APS/block finais do item como a GGG os mostra
    // (JSON, ver character_link.rs `weapon_props`); NULL até "Religar".
    // `flask`: recuperação/duração/cargas de frascos e charms (JSON, ver
    // character_link.rs `flask_props`).
    for sql in [
        "ALTER TABLE character_items ADD COLUMN weapon TEXT",
        "ALTER TABLE character_items ADD COLUMN flask TEXT",
    ] {
        if let Err(e) = conn.execute(sql, []) {
            if !e.to_string().contains("duplicate column") {
                return Err(e.to_string());
            }
        }
    }
    Ok(())
}
