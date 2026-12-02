//! Read-model da build a partir das tabelas normalizadas (`character_skills`,
//! `character_items`, `character_mod_lines`, `character_passives`) — a MESMA
//! fonte que o `calc` lê e que o `build_edit` muta.
//!
//! Os ecrãs de edição (Items / Gems / Árvore) desenham a partir daqui, não do
//! `data` JSON cru do import. Assim display + cálculo + edição partilham uma só
//! fonte: editar uma linha (via `build_edit`) muda logo o que se vê e o que se
//! calcula. Game-agnostic (tudo keyed por `(game, character)`).

use rusqlite::{params, Connection};
use serde::Serialize;

/// Uma gem num grupo de socket (ativa ou support).
#[derive(Serialize, Clone, Debug)]
pub struct GemView {
    pub group: i64,
    pub position: i64,
    pub name: String,
    pub support: bool,
    pub level: i64,
    pub quality: i64,
    /// Se a gem está corrompida (vem de character_items.corrupted onde rarity='gem').
    pub corrupted: bool,
    /// `granted_effect_id` (p/ ícone / lookup no Admin), se existir.
    pub granted_effect_id: Option<String>,
    /// Item onde a gem está socketada (p/ agrupar por item/arma).
    pub host_item_id: Option<String>,
    /// `item_id` da gem em `character_skills` — o `owner_id` p/ a contribuição
    /// de suporte (`owner_type="support", owner_id=item_id`).
    pub item_id: Option<String>,
}

/// Um grupo de vista: uma skill activa + os seus supports.
///
/// `group` é o `group_index` real na BD (edits / calc / swap usam isto).
/// Quando o grupo cru tem N activas (PoE1 linkados, ou import antigo PoE2),
/// o read-model parte-o em N cards; a selecção na UI é `(group, active_position)`.
#[derive(Serialize, Clone, Debug)]
pub struct GemGroup {
    pub group: i64,
    /// Posição da active deste card em `character_skills` (chave de UI com `group`).
    pub active_position: i64,
    pub gems: Vec<GemView>,
}

impl GemGroup {
    /// Gem ativa principal do grupo (primeira não-support), se houver.
    pub fn main(&self) -> Option<&GemView> {
        self.gems.iter().find(|g| !g.support)
    }

    /// Supports reais (`support=true`) — nunca skills activas do mesmo socket-group.
    pub fn supports(&self) -> impl Iterator<Item = &GemView> {
        self.gems.iter().filter(|g| g.support)
    }
}

/// Parte grupos crus com N activas em N grupos de vista. Supports do grupo cru
/// ligam-se a **cada** active (PoE1: Enlighten aparece nas 3 skills).
fn split_multi_active(raw: Vec<GemGroup>) -> Vec<GemGroup> {
    let mut out = Vec::with_capacity(raw.len());
    for g in raw {
        let actives: Vec<GemView> = g.gems.iter().filter(|x| !x.support).cloned().collect();
        let supports: Vec<GemView> = g.gems.iter().filter(|x| x.support).cloned().collect();
        if actives.len() <= 1 {
            let active_position = actives
                .first()
                .map(|a| a.position)
                .or_else(|| g.gems.first().map(|x| x.position))
                .unwrap_or(0);
            out.push(GemGroup {
                group: g.group,
                active_position,
                gems: g.gems,
            });
            continue;
        }
        for active in actives {
            let active_position = active.position;
            let mut gems = Vec::with_capacity(1 + supports.len());
            gems.push(active);
            gems.extend(supports.iter().cloned());
            out.push(GemGroup {
                group: g.group,
                active_position,
                gems,
            });
        }
    }
    out
}

/// Gems da personagem, agrupadas por `group_index` e ordenadas por posição.
/// Multi-activas no mesmo grupo cru → um card por active (ver `split_multi_active`).
pub fn gems(conn: &Connection, game: &str, character: &str) -> Result<Vec<GemGroup>, String> {
    let mut st = conn
        .prepare(
            "SELECT s.group_index, s.position, s.name, s.support, COALESCE(s.level,0), COALESCE(s.quality,0), \
                    s.granted_effect_id, s.host_item_id, s.item_id, COALESCE(i.corrupted, 0) \
             FROM character_skills s \
             LEFT JOIN character_items i ON i.game = s.game AND i.character = s.character AND i.item_id = s.item_id AND i.rarity = 'gem' \
             WHERE s.game = ?1 AND s.character = ?2 \
             ORDER BY s.group_index, s.position",
        )
        .map_err(|e| e.to_string())?;
    let rows = st
        .query_map(params![game, character], |r| {
            Ok(GemView {
                group: r.get(0)?,
                position: r.get(1)?,
                name: r.get(2)?,
                support: r.get::<_, i64>(3)? != 0,
                level: r.get(4)?,
                quality: r.get(5)?,
                granted_effect_id: r.get(6)?,
                host_item_id: r.get(7)?,
                item_id: r.get(8)?,
                corrupted: r.get::<_, i64>(9)? != 0,
            })
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;

    let mut groups: Vec<GemGroup> = Vec::new();
    for g in rows {
        match groups.last_mut() {
            Some(last) if last.group == g.group => last.gems.push(g),
            _ => groups.push(GemGroup {
                group: g.group,
                active_position: g.position,
                gems: vec![g],
            }),
        }
    }
    Ok(split_multi_active(groups))
}

/// Uma linha de mod de um item (explicit/implicit/…), com o texto já resolvido.
#[derive(Serialize, Clone, Debug)]
pub struct ModLineView {
    pub line_index: i64,
    pub kind: String,
    pub text: String,
    pub template: String,
    /// Valores (JSON de números) — p/ editar o roll sem mudar o template.
    pub values: String,
    pub active: bool,
}

/// Propriedade de item (Armadura/Escudo de Energia/Qualidade…) tal como vem do
/// JSON de import (formato GGG): nome + valores já em texto.
#[derive(Serialize, Clone, Debug, Default)]
pub struct PropView {
    pub name: String,
    pub values: Vec<String>,
    pub display_mode: i64,
}

/// Requisito de item ("Level 68 (gem)", "100 Str"…) do JSON de import.
#[derive(Serialize, Clone, Debug, Default)]
pub struct ReqView {
    pub name: String,
    pub value: String,
    pub suffix: Option<String>,
}

/// Um item equipado, com as suas linhas de mod.
#[derive(Serialize, Clone, Debug)]
pub struct ItemView {
    pub item_id: String,
    pub slot: Option<String>,
    pub rarity: Option<String>,
    pub name: Option<String>,
    pub base_type: Option<String>,
    pub ilvl: Option<i64>,
    pub quality: Option<i64>,
    pub corrupted: bool,
    /// URL/caminho do ícone (`data.$.icon` do import — URL GGG nas personagens
    /// da API; vazio nas de PoB).
    pub icon: Option<String>,
    /// Propriedades do JSON cru (p/ o tooltip estilo jogo). Vazio nas de PoB
    /// sem propriedades.
    pub properties: Vec<PropView>,
    /// Requisitos do JSON cru (nível/atributos).
    pub requirements: Vec<ReqView>,
    pub mods: Vec<ModLineView>,
    /// Container do item: 'equipment' (equipado, entra no calc) ou 'pool'
    /// (disponível/reserva, NÃO entra no calc). Usado pelas sub-tabs dos Items.
    pub container: String,
    /// Índice no inventário do slot (frascos/charms partilham `slot="Flask"` e
    /// distinguem-se por `x`: PoE1 flasks 0..4; PoE2 flasks 0..1, charms ≥2).
    pub x: Option<i64>,
}

/// Extrai `properties`/`requirements` do JSON cru de import (formato GGG).
fn parse_props_reqs(data: &str) -> (Vec<PropView>, Vec<ReqView>) {
    let v: serde_json::Value = serde_json::from_str(data).unwrap_or(serde_json::Value::Null);
    let first_val = |p: &serde_json::Value| -> Vec<String> {
        p.get("values")
            .and_then(|x| x.as_array())
            .map(|vs| {
                vs.iter()
                    .filter_map(|pair| pair.as_array()?.first()?.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default()
    };
    let props = v
        .get("properties")
        .and_then(|p| p.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|p| {
                    Some(PropView {
                        name: p.get("name")?.as_str()?.to_string(),
                        display_mode: p.get("displayMode").and_then(|x| x.as_i64()).unwrap_or(0),
                        values: first_val(p),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let reqs = v
        .get("requirements")
        .and_then(|p| p.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|p| {
                    Some(ReqView {
                        name: p.get("name")?.as_str()?.to_string(),
                        value: first_val(p).into_iter().next().unwrap_or_default(),
                        suffix: p.get("suffix").and_then(|x| x.as_str()).map(String::from),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    (props, reqs)
}

impl ItemView {
    /// Rótulo de display: nome do unique, senão a base.
    pub fn label(&self) -> String {
        match (&self.name, &self.base_type) {
            (Some(n), _) if !n.is_empty() => n.clone(),
            (_, Some(b)) => b.clone(),
            _ => self.item_id.clone(),
        }
    }
}

/// Items equipados (container 'equipment'), com as suas linhas de mod. Ordenados
/// por slot para um layout estável.
pub fn items(conn: &Connection, game: &str, character: &str) -> Result<Vec<ItemView>, String> {
    let mut st = conn
        .prepare(
            "SELECT item_id, slot, rarity, name, base_type, ilvl, quality, corrupted, \
                    json_extract(data, '$.icon'), data, container, x \
             FROM character_items \
             WHERE game = ?1 AND character = ?2 AND container IN ('equipment', 'pool') \
               AND COALESCE(slot, '') != '' AND COALESCE(rarity, '') != 'gem' \
             ORDER BY slot, x",
        )
        .map_err(|e| e.to_string())?;
    let mut out = st
        .query_map(params![game, character], |r| {
            let data: Option<String> = r.get::<_, Option<String>>(9)?;
            let (properties, requirements) =
                data.as_deref().map(parse_props_reqs).unwrap_or_default();
            Ok(ItemView {
                item_id: r.get(0)?,
                slot: r.get(1)?,
                rarity: r.get(2)?,
                name: r.get(3)?,
                base_type: r.get(4)?,
                ilvl: r.get(5)?,
                quality: r.get(6)?,
                corrupted: r.get::<_, i64>(7)? != 0,
                icon: r.get::<_, Option<String>>(8).ok().flatten().filter(|s| !s.is_empty()),
                properties,
                requirements,
                mods: Vec::new(),
                container: r.get::<_, Option<String>>(10)?.unwrap_or_else(|| "equipment".to_string()),
                x: r.get(11)?,
            })
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;

    // Linhas de mod por item (owner_type='item', owner_id=item_id).
    let mut ms = conn
        .prepare(
            "SELECT owner_id, line_index, kind, text, template, \"values\", active \
             FROM character_mod_lines \
             WHERE game = ?1 AND character = ?2 AND owner_type = 'item' \
             ORDER BY owner_id, line_index",
        )
        .map_err(|e| e.to_string())?;
    let lines = ms
        .query_map(params![game, character], |r| {
            Ok((
                r.get::<_, String>(0)?,
                ModLineView {
                    line_index: r.get(1)?,
                    kind: r.get(2)?,
                    text: r.get(3)?,
                    template: r.get(4)?,
                    values: r.get(5)?,
                    active: r.get::<_, i64>(6)? != 0,
                },
            ))
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    for (owner, line) in lines {
        if let Some(it) = out.iter_mut().find(|i| i.item_id == owner) {
            it.mods.push(line);
        }
    }
    Ok(out)
}

/// IDs dos nós da árvore passiva alocados pela personagem.
pub fn allocated(conn: &Connection, game: &str, character: &str) -> Result<Vec<i64>, String> {
    let mut st = conn
        .prepare("SELECT node_id FROM character_passives WHERE game = ?1 AND character = ?2")
        .map_err(|e| e.to_string())?;
    let ids = st
        .query_map(params![game, character], |r| r.get::<_, i64>(0))
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    Ok(ids)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build_edit;

    fn conn() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        crate::db::migrate(&c).unwrap();
        c.execute(
            "INSERT INTO characters (game,name,class,level,data) VALUES ('poe1','Hero','Ranger',90,'{}')",
            [],
        )
        .unwrap();
        // Grupo 0: skill ativa + 2 supports.
        for (pos, name, sup) in [(0, "Lightning Arrow", 0), (1, "Added Cold", 1), (2, "Mirage Archer", 1)] {
            c.execute(
                "INSERT INTO character_skills (game,character,group_index,position,name,support,level,quality) \
                 VALUES ('poe1','Hero',0,?1,?2,?3,20,10)",
                params![pos, name, sup],
            )
            .unwrap();
        }
        c.execute(
            "INSERT INTO character_items (game,character,item_id,container,slot,rarity,name,base_type,ilvl,quality,data) \
             VALUES ('poe1','Hero','ring1','equipment','Ring','Rare','Doom Coil','Amethyst Ring',80,0,'{}')",
            [],
        )
        .unwrap();
        c.execute(
            "INSERT INTO character_mod_lines (game,character,owner_type,owner_id,line_index,kind,text,template,\"values\") \
             VALUES ('poe1','Hero','item','ring1',0,'explicit','+20 to Strength','+# to Strength','[20]')",
            [],
        )
        .unwrap();
        c.execute(
            "INSERT INTO character_passives (game,character,node_id,kind) VALUES ('poe1','Hero',111,'Allocated'),('poe1','Hero',222,'Allocated')",
            [],
        )
        .unwrap();
        c
    }

    #[test]
    fn gems_group_and_order() {
        let c = conn();
        let g = gems(&c, "poe1", "Hero").unwrap();
        assert_eq!(g.len(), 1);
        assert_eq!(g[0].gems.len(), 3);
        assert_eq!(g[0].active_position, 0);
        assert_eq!(g[0].main().unwrap().name, "Lightning Arrow");
        assert!(g[0].gems[1].support);
        assert_eq!(g[0].supports().count(), 2);
    }

    /// Forma ChillieBlock (PoE1): 4 gems no mesmo socket-group — 3 activas +
    /// Enlighten. O read-model parte em 3 cards; cada um tem exactamente 1
    /// support; nenhuma active aparece como support.
    #[test]
    fn gems_split_poe1_multi_active_like_chillieblock() {
        let c = Connection::open_in_memory().unwrap();
        crate::db::migrate(&c).unwrap();
        c.execute(
            "INSERT INTO characters (game,name,class,level,data) VALUES ('poe1','CB','Witch',90,'{}')",
            [],
        )
        .unwrap();
        for (pos, name, sup) in [
            (0, "Enlighten Support", 1),
            (1, "Petrified Blood", 0),
            (2, "Vaal Haste", 0),
            (3, "Herald of Agony", 0),
        ] {
            c.execute(
                "INSERT INTO character_skills (game,character,group_index,position,name,support,level,quality) \
                 VALUES ('poe1','CB',4,?1,?2,?3,20,0)",
                params![pos, name, sup],
            )
            .unwrap();
        }
        let g = gems(&c, "poe1", "CB").unwrap();
        assert_eq!(g.len(), 3, "3 activas → 3 cards");
        let names: Vec<_> = g.iter().map(|x| x.main().unwrap().name.as_str()).collect();
        assert_eq!(names, ["Petrified Blood", "Vaal Haste", "Herald of Agony"]);
        for card in &g {
            assert_eq!(card.group, 4);
            let supports: Vec<_> = card.supports().map(|s| s.name.as_str()).collect();
            assert_eq!(supports, ["Enlighten Support"]);
            assert!(
                card.gems.iter().filter(|x| !x.support).count() == 1,
                "só 1 active por card"
            );
        }
    }

    /// Forma GemBorn/Spellslinger (import antigo: tudo no mesmo group_index).
    /// Activas aninhadas deixam de aparecer como supports do host.
    #[test]
    fn gems_split_poe2_meta_gem_actives_not_supports() {
        let c = Connection::open_in_memory().unwrap();
        crate::db::migrate(&c).unwrap();
        c.execute(
            "INSERT INTO characters (game,name,class,level,data) VALUES ('poe2','GB','Witch',90,'{}')",
            [],
        )
        .unwrap();
        for (pos, name, sup) in [
            (0, "Spellslinger", 0),
            (1, "Despair", 0),
            (2, "Ritualistic Curse", 1),
            (3, "Efficiency II", 1),
            (4, "Flame Wall", 0),
        ] {
            c.execute(
                "INSERT INTO character_skills (game,character,group_index,position,name,support,level,quality) \
                 VALUES ('poe2','GB',2,?1,?2,?3,20,0)",
                params![pos, name, sup],
            )
            .unwrap();
        }
        let g = gems(&c, "poe2", "GB").unwrap();
        assert_eq!(g.len(), 3);
        let names: Vec<_> = g.iter().map(|x| x.main().unwrap().name.as_str()).collect();
        assert_eq!(names, ["Spellslinger", "Despair", "Flame Wall"]);
        let ss = g.iter().find(|x| x.main().unwrap().name == "Spellslinger").unwrap();
        let supports: Vec<_> = ss.supports().map(|s| s.name.as_str()).collect();
        assert_eq!(supports, ["Ritualistic Curse", "Efficiency II"]);
        assert!(!ss.supports().any(|s| s.name == "Despair" || s.name == "Flame Wall"));
    }

    #[test]
    fn items_carry_mods() {
        let c = conn();
        let it = items(&c, "poe1", "Hero").unwrap();
        assert_eq!(it.len(), 1);
        assert_eq!(it[0].label(), "Doom Coil");
        assert_eq!(it[0].mods.len(), 1);
        assert_eq!(it[0].mods[0].text, "+20 to Strength");
    }

    #[test]
    fn allocated_nodes_listed() {
        let c = conn();
        let mut a = allocated(&c, "poe1", "Hero").unwrap();
        a.sort();
        assert_eq!(a, vec![111, 222]);
    }

    #[test]
    fn view_reflects_edits_on_draft() {
        let c = conn();
        let draft = build_edit::fork_draft(&c, "poe1", "Hero").unwrap();
        build_edit::set_gem_level(&c, "poe1", &draft, 0, 0, 25).unwrap();
        build_edit::set_passive(&c, "poe1", &draft, 333, true).unwrap();
        let g = gems(&c, "poe1", &draft).unwrap();
        assert_eq!(g[0].gems[0].level, 25);
        let mut a = allocated(&c, "poe1", &draft).unwrap();
        a.sort();
        assert_eq!(a, vec![111, 222, 333]);
        // Original intacto.
        assert_eq!(gems(&c, "poe1", "Hero").unwrap()[0].gems[0].level, 20);
    }
}

/// Cor/atributo de cada gem pelo `granted_effect_id` (coluna `skills.color`
/// do Admin, = `color` do grantedEffect do PoB): 1 STR, 2 DEX, 3 INT,
/// 4 branca. Genérico — vale para activas e supports.
pub fn gem_colors(
    game_db: &rusqlite::Connection,
    game: &str,
    geids: &[String],
) -> std::collections::HashMap<String, i64> {
    let mut out = std::collections::HashMap::new();
    let Ok(mut st) = game_db.prepare_cached("SELECT color FROM skills WHERE game = ?1 AND granted_effect_id = ?2") else {
        return out;
    };
    for g in geids {
        if out.contains_key(g) {
            continue;
        }
        if let Ok(Some(c)) = st.query_row(rusqlite::params![game, g], |r| r.get::<_, Option<i64>>(0)) {
            out.insert(g.clone(), c);
        }
    }
    out
}

/// Toggles `enableGlobal1/2` das gems Vaal do PoE1 (SkillsTab: "Enable
/// <efeito 1>:" / "Enable <efeito 2>:", mostrados nas gems `vaalGem`): por
/// `granted_effect_id` da gem → [(efeito, nome do efeito, ligado)]. Os
/// valores vêm de `character_gem_effects` (sem linha = default do PoB).
pub fn gem_effect_toggles(
    conn: &rusqlite::Connection,
    game_db: &rusqlite::Connection,
    game: &str,
    character: &str,
    geids: &[String],
) -> std::collections::HashMap<String, Vec<(i64, String, bool)>> {
    let mut out = std::collections::HashMap::new();
    if game != "poe1" {
        return out;
    }
    let state = crate::build_edit::gem_effects(conn, game, character);
    let Ok(mut st) = game_db.prepare_cached(
        "SELECT g.secondary_granted_effect_id, s1.name, s2.name FROM gems g \
         LEFT JOIN skills s1 ON s1.game = g.game AND s1.granted_effect_id = g.granted_effect_id \
         LEFT JOIN skills s2 ON s2.game = g.game AND s2.granted_effect_id = g.secondary_granted_effect_id \
         WHERE g.game = ?1 AND g.granted_effect_id = ?2 AND g.vaal_gem = 1",
    ) else {
        return out;
    };
    for id in geids {
        if out.contains_key(id) {
            continue;
        }
        let Ok((Some(sid), n1, n2)) = st.query_row(rusqlite::params![game, id], |r| {
            Ok((r.get::<_, Option<String>>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, Option<String>>(2)?))
        }) else {
            continue;
        };
        if sid.is_empty() {
            continue;
        }
        out.insert(
            id.clone(),
            vec![
                (1, n1.unwrap_or_else(|| id.clone()), crate::build_edit::gem_effect_on(&state, id, 1)),
                (2, n2.unwrap_or(sid), crate::build_edit::gem_effect_on(&state, id, 2)),
            ],
        );
    }
    out
}
