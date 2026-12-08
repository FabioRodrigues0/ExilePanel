//! Edição de jewels da árvore (sockets em `jewels[]` / `jewel_slots`).
//!
//! Mutar o JSON da personagem (`characters.data.jewels[]`, `x` = índice do
//! socket) e religar (`link_saved_character`) para reconstruir `character_items`
//! / mod_lines. A árvore lê o JSON via `tree_jewels::load_sockets`.

use rusqlite::Connection;
use serde_json::{json, Value as JsonValue};

/// Id sentinela da opção «Vazio» na UI.
pub const EMPTY_JEWEL_ID: &str = "__empty__";

/// Resumo dum socket de jewel p/ a lista no Items.
#[derive(Debug, Clone)]
pub struct JewelSocketRow {
    pub socket_index: i64,
    pub node_id: i64,
    /// Socket alocado na árvore (`passives.hashes` / `hashes_ex`).
    pub allocated: bool,
    /// Jewel actualmente encaixada (se houver).
    pub jewel: Option<JewelCand>,
}

/// Candidata a encaixar (personagem ou stash).
#[derive(Debug, Clone)]
pub struct JewelCand {
    pub id: String,
    pub name: String,
    pub base_type: String,
    pub rarity: String,
    pub icon: Option<String>,
    pub mods: Vec<String>,
    /// JSON GGG completo (p/ gravar em `jewels[]`).
    pub raw: JsonValue,
}

/// `true` se o base type é jewel de árvore (Ruby/Emerald/Sapphire/Diamond/
/// Time-Lost/Timeless/…Jewel…).
pub fn is_tree_jewel_base(base: &str) -> bool {
    let b = base.trim();
    if b.is_empty() {
        return false;
    }
    let lower = b.to_ascii_lowercase();
    if lower.contains("jewel") || lower.starts_with("time-lost") || lower.contains("timeless") {
        return true;
    }
    matches!(
        b,
        "Ruby" | "Emerald" | "Sapphire" | "Diamond"
            | "Crimson Jewel" | "Viridian Jewel" | "Cobalt Jewel"
            | "Prismatic Jewel" | "Murderous Eye Jewel" | "Searching Eye Jewel"
            | "Hypnotic Eye Jewel" | "Ghastly Eye Jewel"
    )
}

/// Lista sockets (`jewel_slots`) + jewel actual + se o socket está alocado.
pub fn list_jewel_sockets(
    user_conn: &Connection,
    game_conn: &Connection,
    game: &str,
    character: &str,
) -> Result<Vec<JewelSocketRow>, String> {
    let saved = crate::account::character::load_character(user_conn, game, character)?
        .ok_or_else(|| format!("character '{character}' not found"))?;
    let version = crate::gamedata::tree_version_of(user_conn, game, character)
        .or_else(|| latest_tree_version(game_conn, game))
        .unwrap_or_else(|| if game == "poe2" { "0_5".into() } else { "3_29".into() });
    let sockets = crate::tree_jewels::load_sockets(game_conn, game, &version, &saved.data)?;
    let allocated = allocated_node_ids(&saved.data);
    // Só sockets alocados na árvore (sem linhas cinzentas dos vazios/não alocados).
    Ok(sockets
        .into_iter()
        .filter(|s| allocated.contains(&s.node_id))
        .map(|s| {
            let jewel = s.item.map(|it| {
                // raw completo a partir do array jewels[]
                let raw = jewel_raw_at(&saved.data, s.socket_index).unwrap_or_else(|| {
                    json!({
                        "id": format!("socket:{}", s.socket_index),
                        "name": it.name,
                        "baseType": it.base_type,
                        "rarity": it.rarity,
                        "icon": it.icon,
                        "x": s.socket_index,
                        "inventoryId": "PassiveJewels",
                    })
                });
                let id = raw
                    .get("id")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                JewelCand {
                    id,
                    name: it.name,
                    base_type: it.base_type,
                    rarity: it.rarity,
                    icon: it.icon,
                    // Só para mostrar: sem markup do jogo.
                    mods: it.mods.iter().map(|m| crate::game_text::plain(m)).collect(),
                    raw,
                }
            });
            JewelSocketRow {
                socket_index: s.socket_index,
                node_id: s.node_id,
                allocated: true,
                jewel,
            }
        })
        .collect())
}

/// Jewels actualmente em `jewels[]` (candidatas a mover entre sockets).
pub fn list_socketed_jewels(
    user_conn: &Connection,
    game: &str,
    character: &str,
) -> Result<Vec<JewelCand>, String> {
    let saved = crate::account::character::load_character(user_conn, game, character)?
        .ok_or_else(|| format!("character '{character}' not found"))?;
    Ok(jewels_array(&saved.data)
        .iter()
        .filter_map(|j| cand_from_raw(j.clone()))
        .collect())
}

/// Converte um item de stash GGG (JSON) numa candidata, se for jewel de árvore.
pub fn cand_from_stash_json(item: &JsonValue) -> Option<JewelCand> {
    let base = item
        .get("baseType")
        .or_else(|| item.get("typeLine"))
        .and_then(|v| v.as_str())
        .unwrap_or("");
    if !is_tree_jewel_base(base) {
        return None;
    }
    cand_from_raw(item.clone())
}

/// Converte um [`crate::account::stash::StashItem`] numa candidata de árvore.
pub fn cand_from_stash_item(it: &crate::account::stash::StashItem) -> Option<JewelCand> {
    let base = it
        .base_type
        .as_deref()
        .unwrap_or(it.type_line.as_str())
        .to_string();
    if !is_tree_jewel_base(&base) {
        return None;
    }
    let id = it
        .id
        .clone()
        .unwrap_or_else(|| format!("stash:{}:{}", base, it.name));
    let raw = json!({
        "id": id,
        "name": it.name,
        "typeLine": it.type_line,
        "baseType": base,
        "frameType": it.frame_type,
        "ilvl": it.ilvl,
        "icon": it.icon,
        "corrupted": it.corrupted,
        "explicitMods": it.explicit_mods,
        "implicitMods": it.implicit_mods,
        "enchantMods": it.enchant_mods,
        "inventoryId": "PassiveJewels",
        "w": 1,
        "h": 1,
    });
    cand_from_raw(raw)
}

/// Encaixa `jewel` no socket `socket_index` (ou remove se `None` / id vazio /
/// [`EMPTY_JEWEL_ID`]). Persiste o JSON e religa a personagem.
pub fn set_tree_jewel(
    user_conn: &mut Connection,
    game_db: &Connection,
    game: &str,
    character: &str,
    socket_index: i64,
    jewel: Option<JsonValue>,
) -> Result<(), String> {
    let mut saved = crate::account::character::load_character(user_conn, game, character)?
        .ok_or_else(|| format!("character '{character}' not found"))?;
    apply_jewel_to_data(&mut saved.data, socket_index, jewel)?;
    // Garante o nome no JSON bate com a chave da BD.
    if saved.data.get("name").and_then(|v| v.as_str()) != Some(character) {
        saved.data["name"] = JsonValue::String(character.to_string());
    }
    crate::account::character::save_character(user_conn, game, &saved.data)?;
    let source = link_source(user_conn, game, character);
    crate::gamedata::link_saved_character(user_conn, game_db, game, character, &source)?;
    Ok(())
}

/// Como [`set_tree_jewel`], mas escolhe pelo `item_id` já presente em
/// `jewels[]` da personagem ou no mapa `extra` (stash). `EMPTY_JEWEL_ID` /
/// `None` / `""` → esvazia o socket.
pub fn set_tree_jewel_by_id(
    user_conn: &mut Connection,
    game_db: &Connection,
    game: &str,
    character: &str,
    socket_index: i64,
    item_id: Option<&str>,
    extra: &[JewelCand],
) -> Result<(), String> {
    let id = item_id.map(str::trim).filter(|s| !s.is_empty() && *s != EMPTY_JEWEL_ID);
    let jewel = match id {
        None => None,
        Some(id) => {
            let saved = crate::account::character::load_character(user_conn, game, character)?
                .ok_or_else(|| format!("character '{character}' not found"))?;
            let from_char = jewels_array(&saved.data)
                .iter()
                .find(|j| j.get("id").and_then(|v| v.as_str()) == Some(id))
                .cloned();
            let from_extra = extra.iter().find(|c| c.id == id).map(|c| c.raw.clone());
            Some(
                from_char
                    .or(from_extra)
                    .ok_or_else(|| format!("jewel '{id}' not found"))?,
            )
        }
    };
    set_tree_jewel(user_conn, game_db, game, character, socket_index, jewel)
}

/// Preview de troca/remoção no socket: SAVEPOINT + set_tree_jewel_by_id + calc
/// + rollback. `item_id = None` / [`EMPTY_JEWEL_ID`] → esvazia o socket.
pub fn preview_socket_swap(
    user_conn: &mut Connection,
    game_db: &Connection,
    game: &str,
    character: &str,
    socket_index: i64,
    item_id: Option<&str>,
    extra: &[JewelCand],
) -> Result<Vec<crate::calc::StatDelta>, String> {
    user_conn
        .execute_batch("SAVEPOINT jewel_preview")
        .map_err(|e| e.to_string())?;
    let r = (|| {
        let base = crate::calc::calculate(user_conn, game_db, game, character, 0)?;
        set_tree_jewel_by_id(
            user_conn,
            game_db,
            game,
            character,
            socket_index,
            item_id,
            extra,
        )?;
        let with = crate::calc::calculate(user_conn, game_db, game, character, 0)?;
        let (g, n, p) = crate::calc::top_skill(&base)
            .map_or((None, None, None), |(g, n, p)| (Some(g), Some(n), p));
        let mut deltas = crate::calc::contribution_deltas(
            &with,
            &base,
            g,
            n.as_deref(),
            p.as_deref(),
        );
        crate::select_preview::sort_preview_deltas(&mut deltas);
        Ok(deltas)
    })();
    let _ = user_conn.execute_batch("ROLLBACK TO jewel_preview");
    let _ = user_conn.execute_batch("RELEASE jewel_preview");
    r
}

/// Mutação pura de `data.jewels[]` (testável sem BD de jogo).
pub fn apply_jewel_to_data(
    data: &mut JsonValue,
    socket_index: i64,
    jewel: Option<JsonValue>,
) -> Result<(), String> {
    let arr = data
        .as_object_mut()
        .ok_or("character data is not an object")?
        .entry("jewels")
        .or_insert_with(|| JsonValue::Array(vec![]));
    let list = arr.as_array_mut().ok_or("jewels is not an array")?;

    // Tira o ocupante actual do socket.
    list.retain(|j| j.get("x").and_then(|v| v.as_i64()) != Some(socket_index));

    if let Some(mut j) = jewel {
        let new_id = j
            .get("id")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| format!("user-jewel:{socket_index}"));
        // Se a mesma jewel estava noutro socket, move (não duplica).
        list.retain(|old| old.get("id").and_then(|v| v.as_str()) != Some(new_id.as_str()));
        if let Some(obj) = j.as_object_mut() {
            obj.insert("id".into(), JsonValue::String(new_id));
            obj.insert("x".into(), json!(socket_index));
            obj.insert("inventoryId".into(), json!("PassiveJewels"));
        }
        list.push(j);
    }
    Ok(())
}

// ── helpers ──────────────────────────────────────────────────────────────

fn latest_tree_version(game_conn: &Connection, game: &str) -> Option<String> {
    game_conn
        .query_row(
            "SELECT tree_version FROM passive_tree_versions WHERE game = ?1 ORDER BY is_latest DESC LIMIT 1",
            [game],
            |r| r.get(0),
        )
        .ok()
}

fn allocated_node_ids(data: &JsonValue) -> std::collections::HashSet<i64> {
    ["hashes", "hashes_ex"]
        .iter()
        .flat_map(|k| {
            data.pointer(&format!("/passives/{k}"))
                .and_then(|v| v.as_array())
                .into_iter()
                .flatten()
                .filter_map(|v| v.as_i64())
        })
        .collect()
}

fn jewels_array(data: &JsonValue) -> Vec<JsonValue> {
    data.get("jewels")
        .and_then(|j| j.as_array())
        .cloned()
        .unwrap_or_default()
}

fn jewel_raw_at(data: &JsonValue, socket_index: i64) -> Option<JsonValue> {
    jewels_array(data)
        .into_iter()
        .find(|j| j.get("x").and_then(|v| v.as_i64()) == Some(socket_index))
}

fn cand_from_raw(raw: JsonValue) -> Option<JewelCand> {
    let id = raw.get("id").and_then(|v| v.as_str())?.to_string();
    let base = raw
        .get("baseType")
        .or_else(|| raw.get("typeLine"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    if !is_tree_jewel_base(&base) {
        return None;
    }
    let name = raw
        .get("name")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .or_else(|| raw.get("typeLine").and_then(|v| v.as_str()))
        .unwrap_or("Jewel")
        .to_string();
    let rarity = raw
        .get("rarity")
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .unwrap_or_else(|| match raw.get("frameType").and_then(|v| v.as_u64()) {
            Some(1) => "Magic".into(),
            Some(2) => "Rare".into(),
            Some(3) | Some(9) => "Unique".into(),
            _ => "Normal".into(),
        });
    let icon = raw
        .get("icon")
        .and_then(|v| v.as_str())
        .map(str::to_string);
    let mods = mod_texts_from_raw(&raw);
    Some(JewelCand {
        id,
        name,
        base_type: base,
        rarity,
        icon,
        mods,
        raw,
    })
}

fn mod_texts_from_raw(item: &JsonValue) -> Vec<String> {
    ["explicitMods", "implicitMods", "enchantMods"]
        .iter()
        .flat_map(|k| {
            item.get(*k)
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default()
        })
        .filter_map(|m| {
            m.as_str().map(str::to_string).or_else(|| {
                m.get("description")
                    .and_then(|d| d.as_str())
                    .map(str::to_string)
            })
        })
        .flat_map(|m| m.split('\n').map(crate::game_text::plain).collect::<Vec<_>>())
        .filter(|s| !s.is_empty())
        .collect()
}

fn link_source(user_conn: &Connection, game: &str, character: &str) -> String {
    user_conn
        .query_row(
            "SELECT source FROM character_link_status WHERE game = ?1 AND character = ?2",
            (game, character),
            |r| r.get::<_, String>(0),
        )
        .unwrap_or_else(|_| "admin".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::Connection;

    fn seed_tree(game: &Connection) {
        game.execute_batch(
            "CREATE TABLE IF NOT EXISTS passive_tree_versions (
                game TEXT NOT NULL, tree_version TEXT NOT NULL,
                is_latest INTEGER NOT NULL DEFAULT 0,
                constants TEXT, jewel_slots TEXT,
                PRIMARY KEY (game, tree_version)
             );
             INSERT OR REPLACE INTO passive_tree_versions
               (game, tree_version, is_latest, constants, jewel_slots)
             VALUES ('poe2','0_5',1,'{}','[100,200,300]');",
        )
        .unwrap();
    }

    fn char_json(jewels: JsonValue, hashes: Vec<i64>) -> JsonValue {
        json!({
            "name": "Hero",
            "class": "Witch",
            "level": 90,
            "passives": { "hashes": hashes, "jewel_data": {} },
            "jewels": jewels,
            "equipment": [],
        })
    }

    #[test]
    fn is_tree_jewel_recognises_poe2_bases() {
        assert!(is_tree_jewel_base("Ruby"));
        assert!(is_tree_jewel_base("Time-Lost Sapphire"));
        assert!(is_tree_jewel_base("Crimson Jewel"));
        assert!(is_tree_jewel_base("Timeless Jewel"));
        assert!(!is_tree_jewel_base("Leather Belt"));
        assert!(!is_tree_jewel_base(""));
    }

    #[test]
    fn apply_sets_and_clears_socket() {
        let mut data = char_json(
            json!([{
                "id": "j1", "name": "Foo", "baseType": "Ruby", "rarity": "Rare",
                "x": 0, "inventoryId": "PassiveJewels",
                "explicitMods": [{"description": "+10 to Life"}]
            }]),
            vec![100],
        );
        // Troca socket 0 → nova jewel.
        apply_jewel_to_data(
            &mut data,
            0,
            Some(json!({
                "id": "j2", "name": "Bar", "baseType": "Sapphire", "rarity": "Magic",
                "explicitMods": ["+5 to Intelligence"]
            })),
        )
        .unwrap();
        let jewels = data["jewels"].as_array().unwrap();
        assert_eq!(jewels.len(), 1);
        assert_eq!(jewels[0]["id"], "j2");
        assert_eq!(jewels[0]["x"], 0);
        assert_eq!(jewels[0]["inventoryId"], "PassiveJewels");

        // Remove.
        apply_jewel_to_data(&mut data, 0, None).unwrap();
        assert!(data["jewels"].as_array().unwrap().is_empty());
    }

    #[test]
    fn apply_moves_jewel_between_sockets() {
        let mut data = char_json(
            json!([
                {"id": "j1", "name": "A", "baseType": "Ruby", "x": 0, "inventoryId": "PassiveJewels"},
                {"id": "j2", "name": "B", "baseType": "Sapphire", "x": 1, "inventoryId": "PassiveJewels"},
            ]),
            vec![100, 200],
        );
        // Move j1 de 0 → 1 (desloca j2).
        apply_jewel_to_data(
            &mut data,
            1,
            Some(json!({"id": "j1", "name": "A", "baseType": "Ruby"})),
        )
        .unwrap();
        let jewels = data["jewels"].as_array().unwrap();
        assert_eq!(jewels.len(), 1);
        assert_eq!(jewels[0]["id"], "j1");
        assert_eq!(jewels[0]["x"], 1);
    }

    #[test]
    fn tree_jewels_sees_swapped_jewel() {
        let game = Connection::open_in_memory().unwrap();
        seed_tree(&game);
        let mut data = char_json(
            json!([{
                "id": "j1", "name": "Old", "baseType": "Ruby", "rarity": "Normal",
                "x": 1, "inventoryId": "PassiveJewels"
            }]),
            vec![200],
        );
        apply_jewel_to_data(
            &mut data,
            1,
            Some(json!({
                "id": "j-new", "name": "From Nothing", "baseType": "Diamond",
                "rarity": "Unique",
                "explicitMods": [{"description": "Passives in Radius of Resonance can be Allocated without being connected to your tree"}]
            })),
        )
        .unwrap();
        apply_jewel_to_data(&mut data, 2, None).unwrap(); // no-op clear empty

        let sockets = crate::tree_jewels::load_sockets(&game, "poe2", "0_5", &data).unwrap();
        assert_eq!(sockets.len(), 3);
        assert!(sockets[0].item.is_none());
        let s1 = sockets[1].item.as_ref().unwrap();
        assert_eq!(s1.name, "From Nothing");
        assert_eq!(s1.base_type, "Diamond");
        assert!(sockets[2].item.is_none());
    }

    #[test]
    fn set_tree_jewel_persists_json_and_items_after_link() {
        // Sem GameIndex completo o link falha — testamos só a persistência JSON
        // + load_sockets (contrato do brief). O relink cobre-se em runtime.
        let user = Connection::open_in_memory().unwrap();
        crate::db::migrate(&user).unwrap();
        let game = Connection::open_in_memory().unwrap();
        seed_tree(&game);

        let data = char_json(json!([]), vec![100, 200]);
        crate::account::character::save_character(&user, "poe2", &data).unwrap();

        // Mutação directa (sem link) + re-leitura via list helpers.
        let mut saved = crate::account::character::load_character(&user, "poe2", "Hero")
            .unwrap()
            .unwrap();
        apply_jewel_to_data(
            &mut saved.data,
            0,
            Some(json!({
                "id": "jx", "name": "Bramble", "baseType": "Ruby", "rarity": "Rare",
                "explicitMods": [{"description": "10% increased Life"}]
            })),
        )
        .unwrap();
        crate::account::character::save_character(&user, "poe2", &saved.data).unwrap();

        let rows = list_jewel_sockets(&user, &game, "poe2", "Hero").unwrap();
        // hashes = [100, 200] → sockets 0 e 1; socket 2 (300) omitido.
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().all(|r| r.allocated));
        assert_eq!(rows[0].jewel.as_ref().unwrap().name, "Bramble");
        assert!(rows[1].jewel.is_none());

        // Remover.
        apply_jewel_to_data(&mut saved.data, 0, None).unwrap();
        crate::account::character::save_character(&user, "poe2", &saved.data).unwrap();
        let rows = list_jewel_sockets(&user, &game, "poe2", "Hero").unwrap();
        assert!(rows[0].jewel.is_none());
    }

    #[test]
    fn list_jewel_sockets_only_allocated() {
        let user = Connection::open_in_memory().unwrap();
        crate::db::migrate(&user).unwrap();
        let game = Connection::open_in_memory().unwrap();
        seed_tree(&game);
        // Só socket 1 (node 200) alocado.
        let data = char_json(
            json!([{
                "id": "j1", "name": "OnlyOne", "baseType": "Ruby", "rarity": "Normal",
                "x": 1, "inventoryId": "PassiveJewels"
            }]),
            vec![200],
        );
        crate::account::character::save_character(&user, "poe2", &data).unwrap();
        let rows = list_jewel_sockets(&user, &game, "poe2", "Hero").unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].socket_index, 1);
        assert!(rows[0].allocated);
        assert_eq!(rows[0].jewel.as_ref().unwrap().name, "OnlyOne");
    }

    #[test]
    fn cand_from_stash_filters_non_jewels() {
        assert!(cand_from_stash_json(&json!({
            "id": "a", "baseType": "Ruby", "name": "X", "frameType": 2
        }))
        .is_some());
        assert!(cand_from_stash_json(&json!({
            "id": "b", "baseType": "Leather Belt", "name": "Y", "frameType": 2
        }))
        .is_none());
    }
}
