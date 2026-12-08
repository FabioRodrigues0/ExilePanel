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
#[derive(Serialize, Clone, Debug, Default)]
pub struct ModLineView {
    pub line_index: i64,
    /// Bucket de origem na API (`implicitMods` → "implicit", `runeMods` →
    /// "rune", …). Para mostrar, usar [`ModLineView::display_kind`].
    pub kind: String,
    pub text: String,
    pub template: String,
    /// Valores (JSON de números) — p/ editar o roll sem mudar o template.
    pub values: String,
    pub active: bool,
    /// Flags verdadeiras da linha na API (`{"crafted": true}` → "crafted").
    /// O PoE1 marca craftados e o PoE2 desecrated assim, dentro dos explicit.
    pub flags: Vec<String>,
    /// Referência da ligação ao mod (runas: "<runa>/<slot>").
    pub link_ref: Option<String>,
    /// O cálculo não conta esta linha (ex.: Bonded sem o nó que a
    /// desbloqueia). Vem do resultado do cálculo: [`mark_inactive_bonded`].
    pub inactive: bool,
}

/// Tipo de mod para apresentação, pela ordem em que o jogo os mostra.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ModKind {
    Enchant,
    /// Vem de runa / soul core / idol encaixado num socket.
    Rune,
    /// Parte «Bonded» de uma runa (PoE2).
    Bonded,
    Implicit,
    Fractured,
    Explicit,
    Crafted,
    Desecrated,
}

impl ModKind {
    /// Secção do tooltip: enchant+socketed → implicit → explicit.
    pub fn section(self) -> u8 {
        match self {
            ModKind::Enchant | ModKind::Rune | ModKind::Bonded => 0,
            ModKind::Implicit => 1,
            _ => 2,
        }
    }
}

impl ModLineView {
    pub fn has_flag(&self, f: &str) -> bool {
        self.flags.iter().any(|x| x.eq_ignore_ascii_case(f))
    }

    /// Tipo de apresentação: bucket da API + flags (genérico PoE1/PoE2).
    pub fn display_kind(&self) -> ModKind {
        let k = self.kind.to_ascii_lowercase();
        match k.as_str() {
            "enchant" => return ModKind::Enchant,
            "rune" => return ModKind::Rune,
            "bonded" => return ModKind::Bonded,
            "implicit" => return ModKind::Implicit,
            _ => {}
        }
        if k == "fractured" || self.has_flag("fractured") {
            ModKind::Fractured
        } else if k == "crafted" || self.has_flag("crafted") {
            ModKind::Crafted
        } else if k == "desecrated" || self.has_flag("desecrated") {
            ModKind::Desecrated
        } else {
            ModKind::Explicit
        }
    }

    /// Esta linha vem do item encaixado chamado `name`? (ligação "<nome>/…").
    pub fn from_socketed(&self, name: &str) -> bool {
        self.link_ref
            .as_deref()
            .and_then(|r| r.split('/').next())
            .is_some_and(|r| r == name)
    }
}

/// Flags verdadeiras do JSON `{"crafted": true, …}` da coluna `flags`.
fn parse_flags(raw: Option<&str>) -> Vec<String> {
    let Some(raw) = raw else { return Vec::new() };
    let v: serde_json::Value = serde_json::from_str(raw).unwrap_or(serde_json::Value::Null);
    v.as_object()
        .into_iter()
        .flatten()
        .filter(|(_, b)| b.as_bool().unwrap_or(false))
        .map(|(k, _)| k.clone())
        .collect()
}

/// Item encaixado num socket (runa, soul core, gem, jewel…).
#[derive(Serialize, Clone, Debug, Default)]
pub struct SocketedView {
    pub name: String,
    /// "rune" | "soul_core" | "gem" | "support" | "jewel" | "other".
    pub kind: String,
    pub icon: Option<String>,
    /// Mods que este item dá ao item onde está (linhas do anfitrião ligadas
    /// a ele; se não houver, os mods do próprio item encaixado).
    pub mods: Vec<SocketedMod>,
}

/// Uma linha de mod de um item encaixado (Rune ou Bonded).
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct SocketedMod {
    pub kind: ModKind,
    pub text: String,
    /// O cálculo não a conta (ver [`ModLineView::inactive`]).
    pub inactive: bool,
}

/// Marca como inactivas as linhas Bonded que o cálculo não contou
/// (`CalcResult::inactive_bonded`: (item_id, texto)); as restantes voltam a
/// activas. Idempotente — pode correr a cada resultado novo.
pub fn mark_inactive_bonded(items: &mut [ItemView], inactive: &[(String, String)]) {
    for it in items {
        let off = |text: &str| inactive.iter().any(|(id, t)| *id == it.item_id && t == text);
        for m in &mut it.mods {
            m.inactive = m.display_kind() == ModKind::Bonded && off(&m.text);
        }
        for s in &mut it.sockets {
            for m in s.item.iter_mut().flat_map(|i| i.mods.iter_mut()) {
                m.inactive = m.kind == ModKind::Bonded && off(&m.text);
            }
        }
    }
}

/// Um socket do item.
#[derive(Serialize, Clone, Debug, Default)]
pub struct SocketView {
    /// Grupo de links (PoE1: sockets seguidos com o mesmo grupo estão ligados).
    pub group: i64,
    /// Cor do socket no PoE1 (`sColour`: R/G/B/W/A/DV); `None` no PoE2.
    pub colour: Option<String>,
    /// Tipo do socket no PoE2 (`type`: "rune", …); `None` no PoE1.
    pub kind: Option<String>,
    pub item: Option<SocketedView>,
}

impl SocketView {
    /// Está ligado ao socket seguinte (mesmo grupo, só PoE1)?
    pub fn linked_to(&self, next: &SocketView) -> bool {
        self.colour.is_some() && next.colour.is_some() && self.group == next.group
    }
}

/// Sockets do JSON cru do item (`sockets` + `socketedItems[].socket`).
pub fn parse_sockets(data: &serde_json::Value) -> Vec<SocketView> {
    let mut out: Vec<SocketView> = data["sockets"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
        .map(|(i, s)| SocketView {
            group: s["group"].as_i64().unwrap_or(i as i64),
            colour: s["sColour"].as_str().filter(|c| !c.is_empty()).map(str::to_string),
            kind: s["type"].as_str().filter(|c| !c.is_empty()).map(str::to_string),
            item: None,
        })
        .collect();
    for it in data["socketedItems"].as_array().into_iter().flatten() {
        // Sem `socket` não está num socket (ex.: skill concedida pela base).
        let Some(idx) = it["socket"].as_u64().map(|x| x as usize) else { continue };
        let Some(slot) = out.get_mut(idx) else { continue };
        let name = crate::game_text::plain(
            it["typeLine"].as_str().or_else(|| it["baseType"].as_str()).unwrap_or_default(),
        );
        let mut mods = Vec::new();
        for key in ["implicitMods", "explicitMods"] {
            for m in it[key].as_array().into_iter().flatten() {
                let t = m.as_str().or_else(|| m["description"].as_str()).unwrap_or_default();
                for l in t.split('\n').map(str::trim).filter(|l| !l.is_empty()) {
                    mods.push(SocketedMod {
                        kind: ModKind::Rune,
                        text: crate::game_text::plain(l),
                        inactive: false,
                    });
                }
            }
        }
        slot.item = Some(SocketedView {
            name,
            kind: crate::account::character_link::socket_kind(it).to_string(),
            // A arte que o jogo desenha dentro do socket; senão o ícone do item.
            icon: [&it["socketedIcon"], &it["icon"]]
                .into_iter()
                .find_map(|v| v.as_str().filter(|s| !s.is_empty()))
                .map(str::to_string),
            mods,
        });
    }
    out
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
    /// Sockets do item, pela ordem do jogo (vazio se não tem).
    pub sockets: Vec<SocketView>,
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
                    .filter_map(|pair| pair.as_array()?.first()?.as_str().map(crate::game_text::plain))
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
                    let name = crate::game_text::plain(p.get("name")?.as_str()?);
                    let values = first_val(p);
                    // «Recovers {0} Life over {1} Seconds» → frase já com os valores.
                    let (name, values) = match crate::game_text::fill_placeholders(&name, &values) {
                        Some(full) => (full, Vec::new()),
                        None => (name, values),
                    };
                    Some(PropView {
                        name,
                        display_mode: p.get("displayMode").and_then(|x| x.as_i64()).unwrap_or(0),
                        values,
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
                        name: crate::game_text::plain(p.get("name")?.as_str()?),
                        value: first_val(p).into_iter().next().unwrap_or_default(),
                        suffix: p.get("suffix").and_then(|x| x.as_str()).map(crate::game_text::plain),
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
            let sockets = data
                .as_deref()
                .and_then(|d| serde_json::from_str::<serde_json::Value>(d).ok())
                .map(|v| parse_sockets(&v))
                .unwrap_or_default();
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
                sockets,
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
            "SELECT owner_id, line_index, kind, text, template, \"values\", active, flags, link_ref \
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
                    flags: parse_flags(r.get::<_, Option<String>>(7)?.as_deref()),
                    link_ref: r.get(8)?,
                    inactive: false,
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
    // Mods de cada runa/soul core = as linhas do anfitrião ligadas a ela
    // (o que de facto se aplica a ESTE item); sem ligação, ficam os do JSON.
    for it in &mut out {
        let ItemView { sockets, mods, .. } = it;
        for s in sockets.iter_mut() {
            let Some(si) = s.item.as_mut() else { continue };
            let linked: Vec<SocketedMod> = mods
                .iter()
                .filter(|m| m.active && m.from_socketed(&si.name))
                .map(|m| SocketedMod { kind: m.display_kind(), text: m.text.clone(), inactive: false })
                .collect();
            if !linked.is_empty() {
                si.mods = linked;
            }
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

    fn insert_item(c: &Connection, game: &str, id: &str, data: &str) {
        c.execute(
            "INSERT INTO character_items (game,character,item_id,container,slot,rarity,name,base_type,ilvl,quality,data) \
             VALUES (?1,'Hero',?2,'equipment','Helm','Rare','X','Y',80,0,?3)",
            params![game, id, data],
        )
        .unwrap();
    }

    fn insert_line(c: &Connection, game: &str, id: &str, i: i64, kind: &str, text: &str, flags: Option<&str>, link: Option<&str>) {
        c.execute(
            "INSERT INTO character_mod_lines (game,character,owner_type,owner_id,line_index,kind,text,template,\"values\",flags,link_ref) \
             VALUES (?1,'Hero','item',?2,?3,?4,?5,?5,'[]',?6,?7)",
            params![game, id, i, kind, text, flags, link],
        )
        .unwrap();
    }

    /// Cada tipo de mod chega ao read-model distinguível: bucket da API e
    /// flags (crafted no PoE1, desecrated no PoE2).
    #[test]
    fn items_mod_kinds_from_bucket_and_flags() {
        let c = conn();
        insert_item(&c, "poe1", "h1", "{}");
        let lines: &[(&str, &str, Option<&str>, ModKind)] = &[
            ("enchant", "E", None, ModKind::Enchant),
            ("rune", "R", Some("Iron Rune/armour"), ModKind::Rune),
            ("bonded", "B", Some("Iron Rune/armour"), ModKind::Bonded),
            ("implicit", "I", None, ModKind::Implicit),
            ("fractured", "F", None, ModKind::Fractured),
            ("explicit", "F2", Some(r#"{"fractured":true}"#), ModKind::Fractured),
            ("explicit", "X", None, ModKind::Explicit),
            ("crafted", "C", None, ModKind::Crafted),
            ("explicit", "C2", Some(r#"{"crafted":true}"#), ModKind::Crafted),
            ("desecrated", "D", None, ModKind::Desecrated),
            ("explicit", "D2", Some(r#"{"desecrated":true}"#), ModKind::Desecrated),
            ("explicit", "N", Some(r#"{"crafted":false}"#), ModKind::Explicit),
            ("utility", "U", None, ModKind::Explicit),
        ];
        for (i, (kind, text, extra, _)) in lines.iter().enumerate() {
            let (flags, link) = match extra {
                Some(e) if e.starts_with('{') => (Some(*e), None),
                Some(e) => (None, Some(*e)),
                None => (None, None),
            };
            insert_line(&c, "poe1", "h1", i as i64, kind, text, flags, link);
        }
        let items = items(&c, "poe1", "Hero").unwrap();
        let it = items.iter().find(|i| i.item_id == "h1").unwrap();
        assert_eq!(it.mods.len(), lines.len());
        for (m, (_, text, _, want)) in it.mods.iter().zip(lines) {
            assert_eq!(&m.text, text);
            assert_eq!(m.display_kind(), *want, "{text}");
        }
        assert_eq!(ModKind::Rune.section(), 0);
        assert_eq!(ModKind::Implicit.section(), 1);
        assert_eq!(ModKind::Desecrated.section(), 2);
    }

    /// PoE2: sockets de runa, vazio vs ocupado; os mods da runa são as linhas
    /// do anfitrião ligadas a ela; um socketedItem sem `socket` é ignorado.
    #[test]
    fn items_poe2_rune_sockets() {
        let c = conn();
        let data = serde_json::json!({
            "sockets": [{"group": 0, "type": "rune"}, {"group": 1, "type": "rune"}, {"group": 2, "type": "rune"}],
            "socketedItems": [
                {"typeLine": "Granted Skill", "frameTypeId": "Gem"},
                {"typeLine": "Greater Glacial Rune", "frameType": 5, "socket": 0, "icon": "https://x/rune.png",
                 "explicitMods": [{"description": "Armour: +18% to [Resistances|Cold Resistance]"}]},
                {"typeLine": "Soul Core of Tacati", "frameType": 5, "socket": 2,
                 "explicitMods": ["Armour: +11% to [Chaos|Chaos] Resistance"]}
            ]
        });
        c.execute(
            "INSERT INTO character_items (game,character,item_id,container,slot,rarity,name,base_type,ilvl,quality,data) \
             VALUES ('poe2','Hero','h2','equipment','Helm','Rare','X','Y',80,0,?1)",
            params![data.to_string()],
        )
        .unwrap();
        insert_line(&c, "poe2", "h2", 0, "rune", "+18% to Cold Resistance", None, Some("Greater Glacial Rune/armour"));
        insert_line(&c, "poe2", "h2", 1, "bonded", "+20 to maximum Life", None, Some("Greater Glacial Rune/armour"));
        insert_line(&c, "poe2", "h2", 2, "explicit", "+50 to maximum Life", None, None);
        let items = items(&c, "poe2", "Hero").unwrap();
        let it = items.iter().find(|i| i.item_id == "h2").unwrap();
        assert_eq!(it.sockets.len(), 3);
        assert!(it.sockets.iter().all(|s| s.kind.as_deref() == Some("rune") && s.colour.is_none()));
        let s0 = it.sockets[0].item.as_ref().unwrap();
        assert_eq!(s0.name, "Greater Glacial Rune");
        assert_eq!(s0.kind, "rune");
        assert_eq!(s0.icon.as_deref(), Some("https://x/rune.png"));
        assert_eq!(
            s0.mods,
            vec![
                SocketedMod { kind: ModKind::Rune, text: "+18% to Cold Resistance".into(), inactive: false },
                SocketedMod { kind: ModKind::Bonded, text: "+20 to maximum Life".into(), inactive: false },
            ]
        );
        assert!(it.sockets[1].item.is_none(), "socket vazio");
        let s2 = it.sockets[2].item.as_ref().unwrap();
        assert_eq!(s2.kind, "soul_core");
        // Sem linhas ligadas no anfitrião → mods do próprio item, sem markup.
        assert_eq!(s2.mods[0].text, "Armour: +11% to Chaos Resistance");
        assert!(!it.sockets[0].linked_to(&it.sockets[1]), "PoE2 não tem links");
    }

    /// Bonded sem o nó: o resultado do cálculo marca-as inactivas (linha do
    /// item e mod da runa no socket); com o nó (lista vazia) ficam activas.
    #[test]
    fn mark_inactive_bonded_follows_calc() {
        let c = conn();
        let data = serde_json::json!({
            "sockets": [{"group": 0, "type": "rune"}],
            "socketedItems": [{"typeLine": "Iron Rune", "frameType": 5, "socket": 0}]
        });
        insert_item(&c, "poe2", "h4", &data.to_string());
        insert_line(&c, "poe2", "h4", 0, "rune", "+10 to Armour", None, Some("Iron Rune/armour"));
        insert_line(&c, "poe2", "h4", 1, "bonded", "+20 to maximum Life", None, Some("Iron Rune/armour"));
        // Mesmo texto noutro item e como explicit: não é tocado.
        insert_line(&c, "poe2", "h4", 2, "explicit", "+20 to maximum Life", None, None);
        let mut items = items(&c, "poe2", "Hero").unwrap();
        let get = |v: &[ItemView]| v.iter().find(|i| i.item_id == "h4").unwrap().clone();

        mark_inactive_bonded(&mut items, &[("h4".into(), "+20 to maximum Life".into())]);
        let it = get(&items);
        assert_eq!(it.mods.iter().map(|m| m.inactive).collect::<Vec<_>>(), [false, true, false]);
        let sm = &it.sockets[0].item.as_ref().unwrap().mods;
        assert_eq!(sm.iter().map(|m| (m.kind, m.inactive)).collect::<Vec<_>>(), [(ModKind::Rune, false), (ModKind::Bonded, true)]);

        // Com o nó o cálculo conta tudo → nada inactivo.
        mark_inactive_bonded(&mut items, &[]);
        let it = get(&items);
        assert!(it.mods.iter().all(|m| !m.inactive));
        assert!(it.sockets[0].item.as_ref().unwrap().mods.iter().all(|m| !m.inactive));
    }

    /// PoE1: cores e links (grupos) e as gems encaixadas.
    #[test]
    fn items_poe1_socket_colours_and_links() {
        let c = conn();
        let data = serde_json::json!({
            "sockets": [
                {"group": 0, "sColour": "R"}, {"group": 0, "sColour": "G"},
                {"group": 1, "sColour": "B"}, {"group": 2, "sColour": "A"}
            ],
            "socketedItems": [
                {"typeLine": "Cleave", "frameType": 4, "socket": 0},
                {"typeLine": "Melee Physical Damage Support", "frameType": 4, "support": true, "socket": 1},
                {"typeLine": "Hypnotic Eye Jewel", "abyssJewel": true, "frameType": 2, "socket": 3}
            ]
        });
        insert_item(&c, "poe1", "h3", &data.to_string());
        let items = items(&c, "poe1", "Hero").unwrap();
        let s = &items.iter().find(|i| i.item_id == "h3").unwrap().sockets;
        let colours: Vec<_> = s.iter().map(|x| x.colour.clone().unwrap()).collect();
        assert_eq!(colours, ["R", "G", "B", "A"]);
        assert!(s[0].linked_to(&s[1]));
        assert!(!s[1].linked_to(&s[2]));
        assert_eq!(s[0].item.as_ref().unwrap().kind, "gem");
        assert_eq!(s[1].item.as_ref().unwrap().kind, "support");
        assert!(s[2].item.is_none());
        assert_eq!(s[3].item.as_ref().unwrap().kind, "jewel");
    }

    /// Propriedades, requisitos e itens encaixados chegam sem o markup do
    /// jogo; nomes com `{0}` ficam com os valores lá dentro.
    #[test]
    fn items_props_reqs_without_game_markup() {
        let c = conn();
        let data = serde_json::json!({
            "properties": [
                {"name": "[Talisman]", "values": [], "displayMode": 0},
                {"name": "[Physical] Damage", "values": [["28-156", 1]], "displayMode": 0},
                {"name": "[ElementalDamage|Elemental] Damage", "values": [["147-234", 4], ["120-172", 5]], "displayMode": 0},
                {"name": "[Critical|Critical Hit] Chance", "values": [["8.00%", 0]], "displayMode": 0},
                {"name": "Recovers {0} Life over {1} Seconds", "values": [["120", 0], ["3", 0]], "displayMode": 3}
            ],
            "requirements": [
                {"name": "Level", "values": [["77", 0]]},
                {"name": "[Strength|Str]", "values": [["102", 0]]},
                {"name": "[Intelligence|Int]", "values": [["72", 0]], "suffix": "[Gem|(gem)]"}
            ],
            "sockets": [{"group": 0, "type": "rune"}],
            "socketedItems": [{"typeLine": "[Rune|Iron Rune]", "frameType": 5, "socket": 0}]
        });
        insert_item(&c, "poe2", "w1", &data.to_string());
        let items = items(&c, "poe2", "Hero").unwrap();
        let it = items.iter().find(|i| i.item_id == "w1").unwrap();
        let names: Vec<_> = it.properties.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(
            names,
            ["Talisman", "Physical Damage", "Elemental Damage", "Critical Hit Chance", "Recovers 120 Life over 3 Seconds"]
        );
        assert_eq!(it.properties[2].values, ["147-234", "120-172"]);
        assert!(it.properties[4].values.is_empty());
        let reqs: Vec<_> = it.requirements.iter().map(|r| (r.name.as_str(), r.value.as_str())).collect();
        assert_eq!(reqs, [("Level", "77"), ("Str", "102"), ("Int", "72")]);
        assert_eq!(it.requirements[2].suffix.as_deref(), Some("(gem)"));
        assert_eq!(it.sockets[0].item.as_ref().unwrap().name, "Iron Rune");
        let no_markup = |t: &str| !t.contains('[') && !t.contains(']');
        assert!(it.properties.iter().all(|p| no_markup(&p.name) && p.values.iter().all(|v| no_markup(v))));
    }

    /// Item sem sockets (ou sem JSON) → lista vazia, sem rebentar.
    #[test]
    fn items_without_sockets() {
        let c = conn();
        let it = items(&c, "poe1", "Hero").unwrap();
        assert!(it.iter().find(|i| i.item_id == "ring1").unwrap().sockets.is_empty());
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
