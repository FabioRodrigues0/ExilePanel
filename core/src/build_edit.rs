//! Edição de build por "draft" (rascunho).
//!
//! Editar uma build (trocar item, mudar nível/qualidade de gem, alocar nó da
//! árvore) sem mexer no motor de cálculo: fazemos um *fork* da personagem para
//! uma personagem-rascunho `__draft__<nome>` (mesmas tabelas, só muda a chave
//! `character`/`name`), as edições mutam as linhas do rascunho, e o cálculo
//! corre com `calc::calculate(..., &draft_name, ...)` como para qualquer
//! personagem. Zero alterações ao `calc` — reutiliza 100% o que veio do Tauri,
//! e é game-agnostic de graça (tudo está keyed por `(game, character)`).
//!
//! O original fica intacto; o rascunho é descartável (`discard_draft`) ou
//! promovido a sério quando o user quiser guardar (ainda por ligar).

use rusqlite::{params, Connection};

/// Prefixo das personagens-rascunho. Nunca colide com nomes de import (GGG não
/// permite `_` no início? mesmo que permitisse, o prefixo duplo é improvável).
pub const DRAFT_PREFIX: &str = "__draft__";

/// Tabelas keyed por `(game, character)`. A coluna da identidade é `character`,
/// exceto em `characters` onde é `name`. `character_link_status` é copiada por
/// conveniência (o relink não depende dela, mas o fork deve ser total).
const CHILD_TABLES: &[&str] = &[
    "character_items",
    "character_socketed",
    "character_skills",
    "character_passives",
    "character_mod_lines",
    "character_choices",
    "character_config",
    "character_gem_effects",
    "character_link_status",
];

/// Nome da personagem-rascunho de `source`.
pub fn draft_name(source: &str) -> String {
    format!("{DRAFT_PREFIX}{source}")
}

/// `true` se `name` é um rascunho (começa pelo prefixo).
pub fn is_draft(name: &str) -> bool {
    name.starts_with(DRAFT_PREFIX)
}

/// Nome de origem de um rascunho (tira o prefixo). `None` se não for rascunho.
pub fn source_of(draft: &str) -> Option<&str> {
    draft.strip_prefix(DRAFT_PREFIX)
}

/// Colunas de uma tabela, pela ordem do schema (robusto a `ALTER TABLE ADD
/// COLUMN`: lê sempre o schema atual em vez de uma lista fixa).
pub(crate) fn columns(conn: &Connection, table: &str) -> Result<Vec<String>, String> {
    let mut st = conn
        .prepare(&format!("PRAGMA table_info(\"{table}\")"))
        .map_err(|e| e.to_string())?;
    let cols = st
        .query_map([], |r| r.get::<_, String>(1))
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    Ok(cols)
}

/// Copia as linhas de `(game, from)` para `(game, to)` numa tabela, substituindo
/// a coluna de identidade (`id_col`) por `to`. A lista de colunas vem do schema,
/// por isso aceita colunas novas sem edição aqui.
fn copy_rows(
    conn: &Connection,
    table: &str,
    id_col: &str,
    game: &str,
    from: &str,
    to: &str,
) -> Result<(), String> {
    let cols = columns(conn, table)?;
    if cols.is_empty() {
        return Ok(()); // tabela não existe neste schema
    }
    let col_list = cols
        .iter()
        .map(|c| format!("\"{c}\""))
        .collect::<Vec<_>>()
        .join(", ");
    // No SELECT, a coluna de identidade passa a ser o literal `to` (?3); as
    // restantes copiam o valor da própria linha (incluindo `game`).
    let select_list = cols
        .iter()
        .map(|c| if c == id_col { "?3".to_string() } else { format!("\"{c}\"") })
        .collect::<Vec<_>>()
        .join(", ");
    let sql = format!(
        "INSERT INTO \"{table}\" ({col_list}) \
         SELECT {select_list} FROM \"{table}\" WHERE game = ?1 AND \"{id_col}\" = ?2"
    );
    conn.execute(&sql, params![game, from, to])
        .map_err(|e| format!("copy {table}: {e}"))?;
    Ok(())
}

/// Apaga as linhas de `(game, character)` numa tabela.
fn delete_rows(conn: &Connection, table: &str, id_col: &str, game: &str, character: &str) -> Result<(), String> {
    // Tabela pode não existir em todos os schemas; ignora nesse caso.
    if columns(conn, table)?.is_empty() {
        return Ok(());
    }
    conn.execute(
        &format!("DELETE FROM \"{table}\" WHERE game = ?1 AND \"{id_col}\" = ?2"),
        params![game, character],
    )
    .map_err(|e| format!("delete {table}: {e}"))?;
    Ok(())
}

/// Faz (ou refaz) o fork de `source` para o seu rascunho. Idempotente: apaga um
/// rascunho anterior e volta a copiar do original. Devolve o nome do rascunho.
///
/// Tudo numa transação: ou o rascunho fica completo, ou nada muda.
pub fn fork_draft(conn: &Connection, game: &str, source: &str) -> Result<String, String> {
    if is_draft(source) {
        return Err("forking a draft is not allowed".into());
    }
    let draft = draft_name(source);
    copy_character(conn, game, source, &draft)?;
    Ok(draft)
}

/// Copia a personagem `from` → `to` (todas as tabelas), numa transação. Apaga
/// primeiro um `to` que já exista. Base do fork e das variantes.
pub fn copy_character(conn: &Connection, game: &str, from: &str, to: &str) -> Result<(), String> {
    conn.execute_batch("BEGIN IMMEDIATE").map_err(|e| e.to_string())?;
    let r = (|| {
        discard_rows(conn, game, to)?;
        copy_rows(conn, "characters", "name", game, from, to)?;
        for t in CHILD_TABLES {
            copy_rows(conn, t, "character", game, from, to)?;
        }
        Ok(())
    })();
    match r {
        Ok(()) => conn.execute_batch("COMMIT").map_err(|e| e.to_string()),
        Err(e) => {
            let _ = conn.execute_batch("ROLLBACK");
            Err(e)
        }
    }
}

// ── Item sets (variantes de equipamento DENTRO duma personagem) ──────────────
//
// O set ATIVO vive nas tabelas normais (character_items / character_socketed /
// character_mod_lines[owner_type='item']); os outros sets ficam guardados em
// `character_item_sets.data` (JSON das linhas). Trocar de set = serializar o
// atual para a sua linha e carregar o alvo nas tabelas. O `calc` não muda (lê
// sempre o set ativo). Duplicar = guardar o atual como set novo e passar a
// editá-lo, mantendo o anterior congelado.

use rusqlite::types::Value as SqlValue;
use serde_json::Value as J;

fn sql_to_json(v: SqlValue) -> J {
    match v {
        SqlValue::Null => J::Null,
        SqlValue::Integer(i) => J::from(i),
        SqlValue::Real(f) => J::from(f),
        SqlValue::Text(s) => J::String(s),
        SqlValue::Blob(_) => J::Null,
    }
}

fn json_to_sql(j: &J) -> SqlValue {
    match j {
        J::Null => SqlValue::Null,
        J::Bool(b) => SqlValue::Integer(*b as i64),
        J::Number(n) => {
            if let Some(i) = n.as_i64() {
                SqlValue::Integer(i)
            } else {
                SqlValue::Real(n.as_f64().unwrap_or(0.0))
            }
        }
        J::String(s) => SqlValue::Text(s.clone()),
        _ => SqlValue::Null,
    }
}

/// Exporta as linhas de uma tabela (p/ a personagem) como array JSON de objetos.
fn export_rows(conn: &Connection, table: &str, game: &str, ch: &str, filter: &str) -> Result<J, String> {
    let cols = columns(conn, table)?;
    let col_list = cols.iter().map(|c| format!("\"{c}\"")).collect::<Vec<_>>().join(",");
    let sql = format!("SELECT {col_list} FROM \"{table}\" WHERE game = ?1 AND character = ?2 {filter}");
    let mut st = conn.prepare(&sql).map_err(|e| e.to_string())?;
    let rows = st
        .query_map(params![game, ch], |r| {
            let mut obj = serde_json::Map::new();
            for (i, c) in cols.iter().enumerate() {
                obj.insert(c.clone(), sql_to_json(r.get::<_, SqlValue>(i)?));
            }
            Ok(J::Object(obj))
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    Ok(J::Array(rows))
}

/// Apaga as linhas (com `filter`) e reinsere as do array JSON.
fn import_rows(conn: &Connection, table: &str, game: &str, ch: &str, filter: &str, arr: &J) -> Result<(), String> {
    conn.execute(
        &format!("DELETE FROM \"{table}\" WHERE game = ?1 AND character = ?2 {filter}"),
        params![game, ch],
    )
    .map_err(|e| e.to_string())?;
    let cols = columns(conn, table)?;
    let col_list = cols.iter().map(|c| format!("\"{c}\"")).collect::<Vec<_>>().join(",");
    let ph = (1..=cols.len()).map(|i| format!("?{i}")).collect::<Vec<_>>().join(",");
    let sql = format!("INSERT INTO \"{table}\" ({col_list}) VALUES ({ph})");
    if let Some(a) = arr.as_array() {
        for row in a {
            let vals: Vec<SqlValue> = cols.iter().map(|c| json_to_sql(row.get(c).unwrap_or(&J::Null))).collect();
            conn.execute(&sql, rusqlite::params_from_iter(vals.iter()))
                .map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

const ITEM_MOD_FILTER: &str = "AND owner_type = 'item'";

/// Serializa o set ATIVO em JSON: items + socketed + mods de item + **gems**
/// (character_skills). Um set é a loadout de equipamento E de skills, por isso
/// duplicar/trocar cobre items e gems juntos (o user quis o mesmo sistema p/ as
/// gems).
fn export_set(conn: &Connection, game: &str, ch: &str) -> Result<String, String> {
    let obj = serde_json::json!({
        "items": export_rows(conn, "character_items", game, ch, "")?,
        "socketed": export_rows(conn, "character_socketed", game, ch, "")?,
        "item_mods": export_rows(conn, "character_mod_lines", game, ch, ITEM_MOD_FILTER)?,
        "skills": export_rows(conn, "character_skills", game, ch, "")?,
    });
    Ok(obj.to_string())
}

/// Carrega um set (JSON) para as tabelas ativas (substitui equipamento + gems).
fn import_set(conn: &Connection, game: &str, ch: &str, data: &str) -> Result<(), String> {
    let v: J = serde_json::from_str(data).map_err(|e| e.to_string())?;
    import_rows(conn, "character_items", game, ch, "", &v["items"])?;
    import_rows(conn, "character_socketed", game, ch, "", &v["socketed"])?;
    import_rows(conn, "character_mod_lines", game, ch, ITEM_MOD_FILTER, &v["item_mods"])?;
    // `skills` pode faltar em sets antigos (guardados antes das gems entrarem) —
    // nesse caso não mexe nas gems atuais.
    if v.get("skills").map(|s| s.is_array()).unwrap_or(false) {
        import_rows(conn, "character_skills", game, ch, "", &v["skills"])?;
    }
    Ok(())
}

/// Garante que existe pelo menos o set 'Default' (ativo, = equipamento atual).
pub fn ensure_default_set(conn: &Connection, game: &str, ch: &str) -> Result<(), String> {
    let count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM character_item_sets WHERE game = ?1 AND character = ?2",
            params![game, ch],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    if count == 0 {
        let data = export_set(conn, game, ch)?;
        conn.execute(
            "INSERT INTO character_item_sets (game, character, set_name, active, data, position) \
             VALUES (?1, ?2, 'Default', 1, ?3, 0)",
            params![game, ch, data],
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Lista os sets da personagem: (nome, ativo), por ordem.
pub fn list_sets(conn: &Connection, game: &str, ch: &str) -> Result<Vec<(String, bool)>, String> {
    ensure_default_set(conn, game, ch)?;
    let mut st = conn
        .prepare(
            "SELECT set_name, active FROM character_item_sets \
             WHERE game = ?1 AND character = ?2 ORDER BY position, created_at",
        )
        .map_err(|e| e.to_string())?;
    let v = st
        .query_map(params![game, ch], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)? != 0)))
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    Ok(v)
}

/// Nome do set ativo.
pub fn active_set(conn: &Connection, game: &str, ch: &str) -> Result<String, String> {
    ensure_default_set(conn, game, ch)?;
    conn.query_row(
        "SELECT set_name FROM character_item_sets WHERE game = ?1 AND character = ?2 AND active = 1",
        params![game, ch],
        |r| r.get(0),
    )
    .map_err(|e| e.to_string())
}

/// Duplica o set ATUAL num set novo (que passa a ser o ativo e editável); o
/// anterior fica congelado com o estado de agora. Devolve o nome novo.
pub fn duplicate_set(conn: &Connection, game: &str, ch: &str) -> Result<String, String> {
    ensure_default_set(conn, game, ch)?;
    let cur = active_set(conn, game, ch)?;
    let exists = |name: &str| -> bool {
        conn.query_row(
            "SELECT 1 FROM character_item_sets WHERE game = ?1 AND character = ?2 AND set_name = ?3",
            params![game, ch, name],
            |_| Ok(()),
        )
        .is_ok()
    };
    let base = format!("{cur} cópia");
    let mut name = base.clone();
    let mut n = 2;
    while exists(&name) {
        name = format!("{base} {n}");
        n += 1;
    }
    conn.execute_batch("BEGIN IMMEDIATE").map_err(|e| e.to_string())?;
    let r = (|| {
        let data = export_set(conn, game, ch)?;
        // Congela o estado atual no set anterior e desativa-o.
        conn.execute(
            "UPDATE character_item_sets SET data = ?3, active = 0 WHERE game = ?1 AND character = ?2 AND active = 1",
            params![game, ch, data],
        )
        .map_err(|e| e.to_string())?;
        let pos: i64 = conn
            .query_row(
                "SELECT COALESCE(MAX(position), 0) + 1 FROM character_item_sets WHERE game = ?1 AND character = ?2",
                params![game, ch],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())?;
        conn.execute(
            "INSERT INTO character_item_sets (game, character, set_name, active, data, position) \
             VALUES (?1, ?2, ?3, 1, ?4, ?5)",
            params![game, ch, name, data, pos],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    })();
    match r {
        Ok(()) => {
            conn.execute_batch("COMMIT").map_err(|e| e.to_string())?;
            Ok(name)
        }
        Err(e) => {
            let _ = conn.execute_batch("ROLLBACK");
            Err(e)
        }
    }
}

/// Troca o set ativo: guarda o estado atual no set corrente e carrega o `target`.
pub fn switch_set(conn: &Connection, game: &str, ch: &str, target: &str) -> Result<(), String> {
    ensure_default_set(conn, game, ch)?;
    let cur = active_set(conn, game, ch)?;
    if cur == target {
        return Ok(());
    }
    let target_data: String = conn
        .query_row(
            "SELECT data FROM character_item_sets WHERE game = ?1 AND character = ?2 AND set_name = ?3",
            params![game, ch, target],
            |r| r.get(0),
        )
        .map_err(|_| format!("set '{target}' doesn't exist"))?;
    conn.execute_batch("BEGIN IMMEDIATE").map_err(|e| e.to_string())?;
    let r = (|| {
        let cur_data = export_set(conn, game, ch)?;
        conn.execute(
            "UPDATE character_item_sets SET data = ?3, active = 0 WHERE game = ?1 AND character = ?2 AND set_name = (SELECT set_name FROM character_item_sets WHERE game = ?1 AND character = ?2 AND active = 1)",
            params![game, ch, cur_data],
        )
        .map_err(|e| e.to_string())?;
        import_set(conn, game, ch, &target_data)?;
        conn.execute(
            "UPDATE character_item_sets SET active = 1 WHERE game = ?1 AND character = ?2 AND set_name = ?3",
            params![game, ch, target],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    })();
    match r {
        Ok(()) => conn.execute_batch("COMMIT").map_err(|e| e.to_string()),
        Err(e) => {
            let _ = conn.execute_batch("ROLLBACK");
            Err(e)
        }
    }
}

/// Apaga um set (não o ativo nem o único).
pub fn delete_set(conn: &Connection, game: &str, ch: &str, name: &str) -> Result<(), String> {
    let sets = list_sets(conn, game, ch)?;
    if sets.len() <= 1 {
        return Err("can't delete the only set".into());
    }
    if sets.iter().any(|(n, active)| n == name && *active) {
        return Err("switch sets before deleting the active one".into());
    }
    conn.execute(
        "DELETE FROM character_item_sets WHERE game = ?1 AND character = ?2 AND set_name = ?3",
        params![game, ch, name],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// Apaga todas as linhas de um rascunho (sem transação própria — usado dentro
/// do fork e por `discard_draft`).
fn discard_rows(conn: &Connection, game: &str, draft: &str) -> Result<(), String> {
    delete_rows(conn, "characters", "name", game, draft)?;
    for t in CHILD_TABLES {
        delete_rows(conn, t, "character", game, draft)?;
    }
    Ok(())
}

/// Descarta o rascunho de `source` (o original fica intacto).
pub fn discard_draft(conn: &Connection, game: &str, source: &str) -> Result<(), String> {
    let draft = draft_name(source);
    conn.execute_batch("BEGIN IMMEDIATE").map_err(|e| e.to_string())?;
    let r = discard_rows(conn, game, &draft);
    match r {
        Ok(()) => conn.execute_batch("COMMIT").map_err(|e| e.to_string()),
        Err(e) => {
            let _ = conn.execute_batch("ROLLBACK");
            Err(e)
        }
    }
}

// ── Operações de edição (mutam as linhas de uma personagem — normalmente o
// rascunho). Cada uma é um UPDATE/INSERT/DELETE simples; o recálculo é feito
// pelo chamador com `calc::calculate`. ───────────────────────────────────────

/// Define o nível de uma gem (identificada pelo grupo+posição no grupo).
pub fn set_gem_level(
    conn: &Connection,
    game: &str,
    character: &str,
    group_index: i64,
    position: i64,
    level: i64,
) -> Result<(), String> {
    conn.execute(
        "UPDATE character_skills SET level = ?4 \
         WHERE game = ?1 AND character = ?2 AND group_index = ?3 AND position = ?5",
        params![game, character, group_index, level.max(1), position],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// Liga/desliga um efeito de uma gem com dois (`enableGlobal1/2` do PoB:
/// efeito 1 = o da gem, 2 = o `secondaryGrantedEffectId`). `gem_id` = o
/// `granted_effect_id` da gem.
pub fn set_gem_effect(
    conn: &Connection,
    game: &str,
    character: &str,
    gem_id: &str,
    effect: i64,
    enabled: bool,
) -> Result<(), String> {
    conn.execute(
        "INSERT INTO character_gem_effects (game, character, gem_id, effect, enabled) VALUES (?1, ?2, ?3, ?4, ?5) \
         ON CONFLICT(game, character, gem_id, effect) DO UPDATE SET enabled = excluded.enabled",
        params![game, character, gem_id, effect, enabled as i64],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// Estado dos efeitos de gems com dois (gem_id, efeito) → ligado. Sem linha =
/// default do PoB: efeito 1 ligado, 2 desligado (ver `gem_effect_on`).
pub fn gem_effects(conn: &Connection, game: &str, character: &str) -> std::collections::HashMap<(String, i64), bool> {
    conn.prepare_cached("SELECT gem_id, effect, enabled FROM character_gem_effects WHERE game = ?1 AND character = ?2")
        .and_then(|mut st| {
            st.query_map(params![game, character], |r| Ok(((r.get::<_, String>(0)?, r.get::<_, i64>(1)?), r.get::<_, i64>(2)? != 0)))?
                .collect()
        })
        .unwrap_or_default()
}

/// `gemInstance.enableGlobal{n}` com o default do import do PoB (ImportTab:
/// `enableGlobal1 = true`, o 2 fica nil).
pub fn gem_effect_on(map: &std::collections::HashMap<(String, i64), bool>, gem_id: &str, effect: i64) -> bool {
    map.get(&(gem_id.to_string(), effect)).copied().unwrap_or(effect == 1)
}

/// Define a qualidade de uma gem.
pub fn set_gem_quality(
    conn: &Connection,
    game: &str,
    character: &str,
    group_index: i64,
    position: i64,
    quality: i64,
) -> Result<(), String> {
    conn.execute(
        "UPDATE character_skills SET quality = ?4 \
         WHERE game = ?1 AND character = ?2 AND group_index = ?3 AND position = ?5",
        params![game, character, group_index, quality.clamp(0, 100), position],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// Remove uma gem (support ou ativa) do grupo.
pub fn remove_gem(
    conn: &Connection,
    game: &str,
    character: &str,
    group_index: i64,
    position: i64,
) -> Result<(), String> {
    conn.execute(
        "DELETE FROM character_skills \
         WHERE game = ?1 AND character = ?2 AND group_index = ?3 AND position = ?4",
        params![game, character, group_index, position],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// Aloca (`alloc=true`) ou desaloca um nó da árvore passiva. Alocar insere uma
/// linha simples (o calc trata qualquer linha como alocada); desalocar apaga-a.
pub fn set_passive(
    conn: &Connection,
    game: &str,
    character: &str,
    node_id: i64,
    alloc: bool,
) -> Result<(), String> {
    if alloc {
        conn.execute(
            "INSERT OR REPLACE INTO character_passives (game, character, node_id, kind, known) \
             VALUES (?1, ?2, ?3, 'Allocated', 1)",
            params![game, character, node_id],
        )
    } else {
        conn.execute(
            "DELETE FROM character_passives WHERE game = ?1 AND character = ?2 AND node_id = ?3",
            params![game, character, node_id],
        )
    }
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// Define a qualidade de um item.
/// Quality máxima de um item: valor de jogo da game DB
/// (`game_constants.exilepanelConstants.item_quality_cap`). Sem ele, erro
/// claro — nunca um limite inventado.
pub fn item_quality_cap(game_db: &Connection, game: &str) -> Result<i64, String> {
    game_db
        .query_row(
            "SELECT json_extract(data, '$.item_quality_cap') FROM game_constants WHERE game = ?1 AND name = 'exilepanelConstants'",
            [game],
            |r| r.get::<_, Option<f64>>(0),
        )
        .ok()
        .flatten()
        .map(|v| v as i64)
        .ok_or_else(|| {
            "The game DB is missing: exilepanelConstants.item_quality_cap — in the Admin, import the Gems levels and skills again (or add them as manual edits).".to_string()
        })
}

/// Muda a quality do item, entre 0 e o limite do jogo (`item_quality_cap`).
pub fn set_item_quality(
    conn: &Connection,
    game_db: &Connection,
    game: &str,
    character: &str,
    item_id: &str,
    quality: i64,
) -> Result<(), String> {
    let cap = item_quality_cap(game_db, game)?;
    conn.execute(
        "UPDATE character_items SET quality = ?4 WHERE game = ?1 AND character = ?2 AND item_id = ?3",
        params![game, character, item_id, quality.clamp(0, cap)],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// Equipa `item_id` no slot de equipamento `slot` da personagem (draft). Tira do
/// slot qualquer OUTRO item que lá esteja (passa para `container='pool'`), e
/// mete o item escolhido em `container='equipment'` nesse slot.
///
/// `x` distingue frascos/charms (todos com `slot="Flask"`): só o ocupante desse
/// índice é desequipado. `None` = comportamento clássico (único por slot).
pub fn set_slot_item(
    conn: &Connection,
    game: &str,
    character: &str,
    slot: &str,
    item_id: &str,
) -> Result<(), String> {
    set_slot_item_at(conn, game, character, slot, None, item_id)
}

/// Como [`set_slot_item`], com índice `x` opcional (frascos/charms).
pub fn set_slot_item_at(
    conn: &Connection,
    game: &str,
    character: &str,
    slot: &str,
    x: Option<i64>,
    item_id: &str,
) -> Result<(), String> {
    if let Some(xi) = x {
        conn.execute(
            "UPDATE character_items SET container = 'pool' \
             WHERE game = ?1 AND character = ?2 AND container = 'equipment' \
               AND slot = ?3 AND COALESCE(x, 0) = ?4 AND item_id != ?5",
            params![game, character, slot, xi, item_id],
        )
        .map_err(|e| e.to_string())?;
        conn.execute(
            "UPDATE character_items SET container = 'equipment', slot = ?3, x = ?4 \
             WHERE game = ?1 AND character = ?2 AND item_id = ?5",
            params![game, character, slot, xi, item_id],
        )
        .map_err(|e| e.to_string())?;
    } else {
        conn.execute(
            "UPDATE character_items SET container = 'pool' \
             WHERE game = ?1 AND character = ?2 AND container = 'equipment' AND slot = ?3 AND item_id != ?4",
            params![game, character, slot, item_id],
        )
        .map_err(|e| e.to_string())?;
        conn.execute(
            "UPDATE character_items SET container = 'equipment', slot = ?3 \
             WHERE game = ?1 AND character = ?2 AND item_id = ?4",
            params![game, character, slot, item_id],
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Slot de equipamento a partir do `item_class` do parser (best-effort). `None`
/// se não der para mapear (gem, frasco especial, etc.).
fn slot_for_class(item_class: &str) -> Option<&'static str> {
    let c = item_class.to_lowercase();
    let has = |s: &str| c.contains(s);
    if has("body") || has("armour") && has("chest") {
        Some("BodyArmour")
    } else if has("helmet") || has("helm") || has("hood") || has("mask") || has("circlet") {
        Some("Helm")
    } else if has("glove") || has("gauntlet") || has("mitt") {
        Some("Gloves")
    } else if has("boot") || has("greave") || has("shoe") {
        Some("Boots")
    } else if has("belt") || has("sash") {
        Some("Belt")
    } else if has("amulet") || has("talisman") {
        Some("Amulet")
    } else if has("ring") {
        Some("Ring")
    } else if has("shield") || has("buckler") || has("focus") || has("quiver") {
        Some("Offhand")
    } else if has("wand") || has("bow") || has("staff") || has("stave") || has("sword")
        || has("axe") || has("mace") || has("dagger") || has("claw") || has("sceptre")
        || has("spear") || has("flail") || has("crossbow") || has("weapon")
    {
        Some("Weapon")
    } else {
        None
    }
}

/// Insere um item no POOL (container='pool', NÃO entra no calc) a partir de um
/// item colado do jogo já parseado. `item_id` = "user:<ts>" para a UI distinguir
/// os itens do utilizador (apagáveis) dos da API. Grava as linhas de mod como
/// texto (template=texto) — o calc só as resolve quando o importer texto→template
/// existir; até lá o item mostra-se e é gerível, mas não contribui stats.
pub fn add_pool_item(
    conn: &Connection,
    game: &str,
    character: &str,
    parsed: &crate::price_check::parser::ParsedItem,
) -> Result<String, String> {
    let slot = slot_for_class(&parsed.item_class)
        .ok_or_else(|| format!("Couldn't recognise the item slot ({})", parsed.item_class))?;
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let item_id = format!("user:{ts}");
    let data = serde_json::json!({
        "name": parsed.name,
        "baseType": parsed.base_type,
        "rarity": parsed.rarity,
    })
    .to_string();
    conn.execute(
        "INSERT INTO character_items \
           (game, character, item_id, container, slot, rarity, name, base_type, ilvl, quality, corrupted, data) \
         VALUES (?1, ?2, ?3, 'pool', ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        params![
            game,
            character,
            item_id,
            slot,
            parsed.rarity,
            parsed.name,
            parsed.base_type,
            parsed.item_level.map(|v| v as i64),
            parsed.quality.map(|v| v as i64).unwrap_or(0),
            parsed.corrupted as i64,
            data,
        ],
    )
    .map_err(|e| e.to_string())?;

    for (i, m) in parsed.mods.iter().enumerate() {
        let kind = if m.is_implicit { "implicit" } else { "explicit" };
        conn.execute(
            "INSERT INTO character_mod_lines \
               (game, character, owner_type, owner_id, line_index, kind, text, template, \"values\", stat_status, active) \
             VALUES (?1, ?2, 'item', ?3, ?4, ?5, ?6, ?6, '[]', 'unresolved', 1)",
            params![game, character, item_id, i as i64, kind, m.text],
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(item_id)
}

/// Apaga um item (adicionado pelo utilizador) da personagem (draft) e as suas
/// linhas de mod, para não deixar órfãos. Itens vindos da API não são apagados
/// pela UI (só os `source='user'`), mas esta função apaga o `item_id` dado.
pub fn delete_user_item(
    conn: &Connection,
    game: &str,
    character: &str,
    item_id: &str,
) -> Result<(), String> {
    conn.execute(
        "DELETE FROM character_mod_lines \
         WHERE game = ?1 AND character = ?2 AND owner_type = 'item' AND owner_id = ?3",
        params![game, character, item_id],
    )
    .map_err(|e| e.to_string())?;
    conn.execute(
        "DELETE FROM character_items WHERE game = ?1 AND character = ?2 AND item_id = ?3",
        params![game, character, item_id],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// Atualiza os valores (`values`, JSON de números) de uma linha de mod de um
/// item/fonte — usado para re-rolar um mod sem mudar o template. O calc
/// re-deriva o stat a partir de `template` + `values`.
pub fn set_mod_values(
    conn: &Connection,
    game: &str,
    character: &str,
    owner_type: &str,
    owner_id: &str,
    line_index: i64,
    values_json: &str,
) -> Result<(), String> {
    conn.execute(
        "UPDATE character_mod_lines SET \"values\" = ?6 \
         WHERE game = ?1 AND character = ?2 AND owner_type = ?3 AND owner_id = ?4 AND line_index = ?5",
        params![game, character, owner_type, owner_id, line_index, values_json],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// Liga/desliga uma linha de mod (coluna `active`) — para testar o efeito de um
/// mod sem o apagar.
pub fn set_mod_active(
    conn: &Connection,
    game: &str,
    character: &str,
    owner_type: &str,
    owner_id: &str,
    line_index: i64,
    active: bool,
) -> Result<(), String> {
    conn.execute(
        "UPDATE character_mod_lines SET active = ?6 \
         WHERE game = ?1 AND character = ?2 AND owner_type = ?3 AND owner_id = ?4 AND line_index = ?5",
        params![game, character, owner_type, owner_id, line_index, active as i64],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

// ── Edição de supports (gems) ────────────────────────────────────────────────

/// Snapshot JSON das linhas de `character_skills` (array de objectos). Guardado
/// em memória no app (como `imported_allocated` da árvore) — não há tabela.
pub fn snapshot_skills(conn: &Connection, game: &str, character: &str) -> Result<String, String> {
    let rows = export_rows(conn, "character_skills", game, character, "")?;
    Ok(rows.to_string())
}

/// Restaura `character_skills` a partir dum snapshot JSON (apaga as linhas
/// actuais e reinsere). Transaccional.
pub fn restore_skills(
    conn: &Connection,
    game: &str,
    character: &str,
    snapshot_json: &str,
) -> Result<(), String> {
    let arr: J = serde_json::from_str(snapshot_json).map_err(|e| e.to_string())?;
    conn.execute_batch("BEGIN IMMEDIATE").map_err(|e| e.to_string())?;
    let r = import_rows(conn, "character_skills", game, character, "", &arr);
    match r {
        Ok(()) => conn.execute_batch("COMMIT").map_err(|e| e.to_string()),
        Err(e) => {
            let _ = conn.execute_batch("ROLLBACK");
            Err(e)
        }
    }
}

/// Próxima `position` livre no grupo (MAX+1, ou 0 se vazio).
fn next_position(conn: &Connection, game: &str, character: &str, group_index: i64) -> Result<i64, String> {
    conn.query_row(
        "SELECT COALESCE(MAX(position), -1) + 1 FROM character_skills \
         WHERE game = ?1 AND character = ?2 AND group_index = ?3",
        params![game, character, group_index],
        |r| r.get(0),
    )
    .map_err(|e| e.to_string())
}

/// `item_id` sintético estável p/ contribuição (`owner_type=support`).
fn synthetic_item_id() -> String {
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    format!("edit:{ts}")
}

/// Adiciona um support ao grupo na próxima posição livre. `level` tipicamente =
/// nível da skill activa do grupo (ou `natural_max_level` da gem). Devolve o
/// `item_id` sintético.
pub fn add_support(
    conn: &Connection,
    game: &str,
    character: &str,
    group_index: i64,
    name: &str,
    granted_effect_id: &str,
    level: i64,
    quality: i64,
) -> Result<String, String> {
    let position = next_position(conn, game, character, group_index)?;
    let item_id = synthetic_item_id();
    conn.execute(
        "INSERT INTO character_skills \
           (game, character, group_index, position, item_id, host_item_id, source, \
            name, granted_effect_id, support, level, quality) \
         VALUES (?1, ?2, ?3, ?4, ?5, NULL, 'edit', ?6, ?7, 1, ?8, ?9)",
        params![
            game,
            character,
            group_index,
            position,
            item_id,
            name,
            granted_effect_id,
            level.max(1),
            quality.clamp(0, 100),
        ],
    )
    .map_err(|e| e.to_string())?;
    Ok(item_id)
}

/// Troca o support em `(group_index, position)` por outro (mesmo sítio). Devolve
/// o novo `item_id` sintético.
pub fn swap_support(
    conn: &Connection,
    game: &str,
    character: &str,
    group_index: i64,
    position: i64,
    name: &str,
    granted_effect_id: &str,
    level: i64,
    quality: i64,
) -> Result<String, String> {
    // Confirma que a linha existe e é support (ou pelo menos uma gem no sítio).
    let exists: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM character_skills \
             WHERE game = ?1 AND character = ?2 AND group_index = ?3 AND position = ?4",
            params![game, character, group_index, position],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    if exists == 0 {
        return Err(format!("position {position} doesn't exist in group {group_index}"));
    }
    let item_id = synthetic_item_id();
    conn.execute(
        "UPDATE character_skills SET \
           item_id = ?5, name = ?6, granted_effect_id = ?7, support = 1, \
           level = ?8, quality = ?9, source = 'edit' \
         WHERE game = ?1 AND character = ?2 AND group_index = ?3 AND position = ?4",
        params![
            game,
            character,
            group_index,
            position,
            item_id,
            name,
            granted_effect_id,
            level.max(1),
            quality.clamp(0, 100),
        ],
    )
    .map_err(|e| e.to_string())?;
    Ok(item_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seed(conn: &Connection) {
        crate::db::migrate(conn).unwrap();
        conn.execute(
            "INSERT INTO characters (game, name, class, level, data) VALUES ('poe1','Hero','Ranger',90,'{}')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO character_skills (game, character, group_index, position, name, support, level, quality) \
             VALUES ('poe1','Hero',0,0,'Lightning Arrow',0,20,20)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO character_passives (game, character, node_id, kind) VALUES ('poe1','Hero',1234,'Allocated')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO character_mod_lines (game, character, owner_type, owner_id, line_index, kind, text, template, \"values\") \
             VALUES ('poe1','Hero','item','ring1',0,'explicit','+10 to Strength','+# to Strength','[10]')",
            [],
        )
        .unwrap();
    }

    fn count(conn: &Connection, table: &str, character: &str) -> i64 {
        let col = if table == "characters" { "name" } else { "character" };
        conn.query_row(
            &format!("SELECT COUNT(*) FROM {table} WHERE game='poe1' AND {col}=?1"),
            params![character],
            |r| r.get(0),
        )
        .unwrap()
    }

    #[test]
    fn fork_copies_all_tables() {
        let conn = Connection::open_in_memory().unwrap();
        seed(&conn);
        let draft = fork_draft(&conn, "poe1", "Hero").unwrap();
        assert_eq!(draft, "__draft__Hero");
        assert!(is_draft(&draft));
        assert_eq!(source_of(&draft), Some("Hero"));
        assert_eq!(count(&conn, "characters", &draft), 1);
        assert_eq!(count(&conn, "character_skills", &draft), 1);
        assert_eq!(count(&conn, "character_passives", &draft), 1);
        assert_eq!(count(&conn, "character_mod_lines", &draft), 1);
    }

    #[test]
    fn edits_hit_draft_only_leaving_source_intact() {
        let conn = Connection::open_in_memory().unwrap();
        seed(&conn);
        let draft = fork_draft(&conn, "poe1", "Hero").unwrap();

        set_gem_level(&conn, "poe1", &draft, 0, 0, 1).unwrap();
        set_gem_quality(&conn, "poe1", &draft, 0, 0, 0).unwrap();
        set_passive(&conn, "poe1", &draft, 1234, false).unwrap();
        set_passive(&conn, "poe1", &draft, 5678, true).unwrap();
        set_mod_values(&conn, "poe1", &draft, "item", "ring1", 0, "[99]").unwrap();

        // Rascunho mudou.
        let (lvl, qual): (i64, i64) = conn
            .query_row(
                "SELECT level, quality FROM character_skills WHERE character=?1 AND group_index=0 AND position=0",
                params![draft],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!((lvl, qual), (1, 0));
        assert_eq!(count(&conn, "character_passives", &draft), 1); // -1234 +5678
        let vals: String = conn
            .query_row(
                "SELECT \"values\" FROM character_mod_lines WHERE character=?1 AND line_index=0",
                params![draft],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(vals, "[99]");

        // Original intacto.
        let (lvl0, qual0): (i64, i64) = conn
            .query_row(
                "SELECT level, quality FROM character_skills WHERE character='Hero' AND group_index=0 AND position=0",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!((lvl0, qual0), (20, 20));
        let node: i64 = conn
            .query_row(
                "SELECT node_id FROM character_passives WHERE character='Hero'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(node, 1234);
    }

    #[test]
    fn refork_is_idempotent() {
        let conn = Connection::open_in_memory().unwrap();
        seed(&conn);
        fork_draft(&conn, "poe1", "Hero").unwrap();
        set_gem_level(&conn, "poe1", "__draft__Hero", 0, 0, 1).unwrap();
        // Refork deve voltar ao estado do original (nível 20).
        fork_draft(&conn, "poe1", "Hero").unwrap();
        let lvl: i64 = conn
            .query_row(
                "SELECT level FROM character_skills WHERE character='__draft__Hero'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(lvl, 20);
        assert_eq!(count(&conn, "character_skills", "__draft__Hero"), 1);
    }

    #[test]
    fn discard_removes_draft_keeps_source() {
        let conn = Connection::open_in_memory().unwrap();
        seed(&conn);
        fork_draft(&conn, "poe1", "Hero").unwrap();
        discard_draft(&conn, "poe1", "Hero").unwrap();
        assert_eq!(count(&conn, "characters", "__draft__Hero"), 0);
        assert_eq!(count(&conn, "character_skills", "__draft__Hero"), 0);
        assert_eq!(count(&conn, "characters", "Hero"), 1);
    }

    fn item_quality(conn: &Connection, item_id: &str) -> i64 {
        conn.query_row(
            "SELECT quality FROM character_items WHERE game='poe1' AND character='Hero' AND item_id=?1",
            params![item_id],
            |r| r.get(0),
        )
        .unwrap()
    }

    #[test]
    fn item_sets_duplicate_switch_isolates_edits() {
        let conn = Connection::open_in_memory().unwrap();
        seed(&conn);
        conn.execute(
            "INSERT INTO character_items (game,character,item_id,container,slot,quality,data) \
             VALUES ('poe1','Hero','w1','equipment','Weapon',10,'{}')",
            [],
        )
        .unwrap();

        ensure_default_set(&conn, "poe1", "Hero").unwrap();
        assert_eq!(active_set(&conn, "poe1", "Hero").unwrap(), "Default");

        // Duplica → edita a cópia (qualidade 10→30).
        let dup = duplicate_set(&conn, "poe1", "Hero").unwrap();
        assert_eq!(active_set(&conn, "poe1", "Hero").unwrap(), dup);
        let game_db = Connection::open_in_memory().unwrap();
        game_db
            .execute_batch(
                "CREATE TABLE game_constants (game TEXT, name TEXT, data TEXT);
                 INSERT INTO game_constants VALUES ('poe1','exilepanelConstants','{\"item_quality_cap\":100}');",
            )
            .unwrap();
        set_item_quality(&conn, &game_db, "poe1", "Hero", "w1", 30).unwrap();
        assert_eq!(item_quality(&conn, "w1"), 30);

        // Volta ao Default → qualidade original (10) restaurada.
        switch_set(&conn, "poe1", "Hero", "Default").unwrap();
        assert_eq!(item_quality(&conn, "w1"), 10);

        // Volta à cópia → a edição (30) persiste.
        switch_set(&conn, "poe1", "Hero", &dup).unwrap();
        assert_eq!(item_quality(&conn, "w1"), 30);

        assert_eq!(list_sets(&conn, "poe1", "Hero").unwrap().len(), 2);
    }

    // O limite de quality vem da game DB; sem ele, erro (sem limite inventado).
    #[test]
    fn item_quality_cap_comes_from_game_db() {
        let game_db = Connection::open_in_memory().unwrap();
        game_db
            .execute_batch(
                "CREATE TABLE game_constants (game TEXT, name TEXT, data TEXT);
                 INSERT INTO game_constants VALUES ('poe2','exilepanelConstants','{\"item_quality_cap\":50}');",
            )
            .unwrap();
        assert_eq!(item_quality_cap(&game_db, "poe2").unwrap(), 50);
        let err = item_quality_cap(&game_db, "poe1").unwrap_err();
        assert!(err.contains("exilepanelConstants.item_quality_cap"), "{err}");
    }

    #[test]
    fn add_swap_remove_support_only_touches_group() {
        let conn = Connection::open_in_memory().unwrap();
        seed(&conn);
        // Segundo grupo (activo) — não deve ser tocado.
        conn.execute(
            "INSERT INTO character_skills (game, character, group_index, position, name, support, level, quality, granted_effect_id) \
             VALUES ('poe1','Hero',1,0,'Fireball',0,20,0,'fb')",
            [],
        )
        .unwrap();

        let id = add_support(&conn, "poe1", "Hero", 0, "Added Chaos Damage", "supp_chaos", 20, 0).unwrap();
        assert!(id.starts_with("edit:"));
        let (name, pos, geid, supp): (String, i64, String, i64) = conn
            .query_row(
                "SELECT name, position, granted_effect_id, support FROM character_skills \
                 WHERE character='Hero' AND group_index=0 AND support=1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap();
        assert_eq!(name, "Added Chaos Damage");
        assert_eq!(pos, 1);
        assert_eq!(geid, "supp_chaos");
        assert_eq!(supp, 1);

        swap_support(&conn, "poe1", "Hero", 0, 1, "Faster Attacks", "supp_fa", 18, 5).unwrap();
        let (name2, lvl, qual): (String, i64, i64) = conn
            .query_row(
                "SELECT name, level, quality FROM character_skills \
                 WHERE character='Hero' AND group_index=0 AND position=1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(name2, "Faster Attacks");
        assert_eq!((lvl, qual), (18, 5));

        remove_gem(&conn, "poe1", "Hero", 0, 1).unwrap();
        assert_eq!(count(&conn, "character_skills", "Hero"), 2); // LA + Fireball
        let fb: String = conn
            .query_row(
                "SELECT name FROM character_skills WHERE character='Hero' AND group_index=1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(fb, "Fireball");
    }

    #[test]
    fn restore_skills_reverts_add_swap_remove_and_level() {
        let conn = Connection::open_in_memory().unwrap();
        seed(&conn);
        let snap = snapshot_skills(&conn, "poe1", "Hero").unwrap();

        add_support(&conn, "poe1", "Hero", 0, "Added Fire", "af", 20, 0).unwrap();
        swap_support(&conn, "poe1", "Hero", 0, 1, "Added Cold", "ac", 15, 0).unwrap();
        set_gem_level(&conn, "poe1", "Hero", 0, 0, 5).unwrap();
        remove_gem(&conn, "poe1", "Hero", 0, 1).unwrap();

        restore_skills(&conn, "poe1", "Hero", &snap).unwrap();
        assert_eq!(count(&conn, "character_skills", "Hero"), 1);
        let (name, lvl, qual): (String, i64, i64) = conn
            .query_row(
                "SELECT name, level, quality FROM character_skills WHERE character='Hero'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(name, "Lightning Arrow");
        assert_eq!((lvl, qual), (20, 20));
    }
}
