//! Charm slots (PoE2): quantos a personagem tem, de onde vêm, ocupados e
//! vazios. Os slots somam todas as fontes (`CharmLimit` BASE: implícito /
//! explícitos do cinto, recompensas de quest, passivas, runas, outros items,
//! e a coluna `charm_limit` das bases), limitados pelo máximo do jogo — que vem
//! só da game DB (`exilepanelConstants.CharmSlotsMax`). Um OVERRIDE
//! ("Cannot use Charms" → 0) manda sobre a soma.
//!
//! Os valores entram no cálculo como stats `CharmLimit` (slots disponíveis),
//! `EmptyCharms` e `CharmsEquipped`, para as tags `PerStat` das linhas
//! "per empty Charm slot" / "per Charm slot".

use serde::Serialize;

/// Uma fonte de charm slots (como o breakdown: origem + valor).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CharmSlotSource {
    pub source: String,
    pub value: f64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct CharmSlotsOut {
    /// Slots que a personagem tem (soma das fontes, cortada pelo máximo).
    pub total: f64,
    /// Máximo do jogo (game DB).
    pub max: f64,
    /// Soma das fontes antes do corte.
    pub uncapped: f64,
    /// Charms equipados.
    pub occupied: f64,
    /// Slots disponíveis sem charm.
    pub empty: f64,
    /// Fontes (por ordem: bases, depois os mods pela ordem do cálculo).
    pub sources: Vec<CharmSlotSource>,
    /// Um OVERRIDE (ex. "Cannot use Charms") fixou o total.
    pub overridden: bool,
}

impl CharmSlotsOut {
    /// Origem de cada slot disponível (índice 0..total), pela ordem das
    /// fontes; `None` se o total veio de um OVERRIDE sem fonte por slot.
    pub fn slot_sources(&self) -> Vec<Option<String>> {
        let n = self.total.max(0.) as usize;
        let mut out = Vec::with_capacity(n);
        if !self.overridden {
            for s in &self.sources {
                for _ in 0..s.value.max(0.).round() as usize {
                    if out.len() < n {
                        out.push(Some(s.source.clone()));
                    }
                }
            }
        }
        out.resize(n, None);
        out
    }
}

/// Junta as fontes, aplica o OVERRIDE e o máximo, e conta vazios.
pub fn charm_slots(sources: Vec<CharmSlotSource>, override_total: Option<f64>, max: f64, occupied: f64) -> CharmSlotsOut {
    // Fontes com o mesmo nome (2 linhas do mesmo cinto) numa só.
    let mut merged: Vec<CharmSlotSource> = vec![];
    for s in sources.into_iter().filter(|s| s.value != 0.) {
        match merged.iter_mut().find(|m| m.source == s.source) {
            Some(m) => m.value += s.value,
            None => merged.push(s),
        }
    }
    let uncapped: f64 = merged.iter().map(|s| s.value).sum::<f64>().max(0.);
    let total = override_total.unwrap_or(uncapped).min(max).max(0.).floor();
    CharmSlotsOut {
        total,
        max,
        uncapped,
        occupied,
        empty: (total - occupied).max(0.),
        sources: merged,
        overridden: override_total.is_some(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn src(s: &str, v: f64) -> CharmSlotSource {
        CharmSlotSource { source: s.into(), value: v }
    }

    #[test]
    fn belt_without_slots() {
        let r = charm_slots(vec![src("Plain Belt", 0.)], None, 6., 0.);
        assert_eq!((r.total, r.empty, r.occupied), (0., 0., 0.));
        assert!(r.sources.is_empty());
        assert!(r.slot_sources().is_empty());
    }

    #[test]
    fn belt_plus_two_and_quest() {
        let r = charm_slots(vec![src("Belt", 2.), src("Quest rewards", 1.)], None, 6., 1.);
        assert_eq!((r.total, r.occupied, r.empty), (3., 1., 2.));
        assert_eq!(
            r.slot_sources(),
            vec![Some("Belt".into()), Some("Belt".into()), Some("Quest rewards".into())]
        );
    }

    #[test]
    fn same_source_merged() {
        let r = charm_slots(vec![src("Belt", 1.), src("Belt", 1.)], None, 6., 0.);
        assert_eq!(r.sources, vec![src("Belt", 2.)]);
    }

    #[test]
    fn capped_by_max() {
        let r = charm_slots(vec![src("Belt", 3.), src("Quest rewards", 1.), src("Passive: X", 4.)], None, 6., 2.);
        assert_eq!((r.uncapped, r.total, r.empty), (8., 6., 4.));
        assert_eq!(r.slot_sources().len(), 6);
        assert_eq!(r.slot_sources()[5], Some("Passive: X".into()));
    }

    #[test]
    fn missing_max_is_zero() {
        // Máximo em falta na game DB vale 0 (nota de dados em falta à parte).
        let r = charm_slots(vec![src("Belt", 2.)], None, 0., 0.);
        assert_eq!((r.total, r.empty), (0., 0.));
    }

    #[test]
    fn override_wins() {
        let r = charm_slots(vec![src("Belt", 2.)], Some(0.), 6., 1.);
        assert_eq!((r.total, r.empty, r.overridden), (0., 0., true));
        assert!(r.slot_sources().is_empty());
    }

    #[test]
    fn more_charms_than_slots() {
        let r = charm_slots(vec![src("Belt", 1.)], None, 6., 3.);
        assert_eq!((r.total, r.empty), (1., 0.));
    }

    // ---- Fluxo completo: personagens sintéticas (BD em memória) contra a
    // game DB do pacote, só leitura. Salta se o pacote não existir. ----

    use rusqlite::Connection;
    use serde_json::Value as JsonValue;

    fn game_db() -> Option<Connection> {
        let path = std::env::var("GAMEDATA_DB").ok().or_else(|| {
            ["../src-tauri/resources/gamedata.db", "src-tauri/resources/gamedata.db"]
                .into_iter()
                .find(|p| std::fs::metadata(p).is_ok_and(|m| m.len() > 0))
                .map(String::from)
        })?;
        let c = Connection::open_with_flags(
            format!("file:{path}?immutable=1"),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_URI,
        )
        .ok()?;
        // Só com o máximo dos charm slots na game DB.
        let has: bool = c
            .query_row(
                "SELECT json_extract(data, '$.CharmSlotsMax') IS NOT NULL FROM game_constants WHERE game = 'poe2' AND name = 'exilepanelConstants'",
                [],
                |r| r.get(0),
            )
            .unwrap_or(false);
        has.then_some(c)
    }

    type Lines<'a> = &'a [(&'a str, &'a str)];

    /// Personagem PoE2 sintética: items (id, slot, base, linhas
    /// (template, valores)), linhas de quest (texto) e Configuração.
    fn character(items: &[(&str, &str, &str, Lines)], quests: &[&str], config: &[(&str, JsonValue)]) -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        crate::db::migrate(&conn).unwrap();
        conn.execute("INSERT INTO characters (game, name, class, level, data) VALUES ('poe2', 'T', 'Witch', 70, '{}')", []).unwrap();
        conn.execute("INSERT INTO character_link_status (game, character, linked_at, source, report) VALUES ('poe2', 'T', 'now', 'test', '{}')", []).unwrap();
        let fill = |tpl: &str, vals: &str| {
            vals.trim_matches(|c| c == '[' || c == ']')
                .split(',')
                .filter(|v| !v.is_empty())
                .fold(tpl.to_string(), |acc, v| acc.replacen('#', v, 1))
        };
        for (id, slot, base, lines) in items {
            conn.execute(
                "INSERT INTO character_items (game, character, item_id, container, slot, name, base_type, data) VALUES ('poe2', 'T', ?1, 'equipment', ?2, '', ?3, '{}')",
                (id, slot, base),
            )
            .unwrap();
            for (li, (tpl, vals)) in lines.iter().enumerate() {
                conn.execute(
                    r#"INSERT INTO character_mod_lines (game, character, owner_type, owner_id, line_index, kind, text, template, "values") VALUES ('poe2', 'T', 'item', ?1, ?2, 'implicit', ?3, ?4, ?5)"#,
                    (id, li as i64, fill(tpl, vals), tpl, vals),
                )
                .unwrap();
            }
        }
        for (li, text) in quests.iter().enumerate() {
            let template: String = text.chars().map(|c| if c.is_ascii_digit() { '#' } else { c }).collect();
            let vals: Vec<f64> = text.split(|c: char| !c.is_ascii_digit()).filter_map(|n| n.parse().ok()).collect();
            conn.execute(
                r#"INSERT INTO character_mod_lines (game, character, owner_type, owner_id, line_index, kind, text, template, "values") VALUES ('poe2', 'T', 'quest', '', ?1, 'quest', ?2, ?3, ?4)"#,
                (li as i64, text, template, serde_json::to_string(&vals).unwrap()),
            )
            .unwrap();
        }
        for (var, v) in config {
            crate::calc::config::save_input(&conn, "poe2", "T", var, Some(v.clone())).unwrap();
        }
        conn
    }

    fn calc(conn: &Connection, gdb: &Connection) -> crate::calc::CalcResult {
        crate::calc::calculate(conn, gdb, "poe2", "T", 1).unwrap()
    }

    const BELT2: (&str, &str) = ("Has # Charm Slots", "[2]");
    const QUEST_CHARMS: [&str; 2] = ["30% increased Charm Charges gained", "+1 Charm Slot"];

    #[test]
    fn flow_belt_without_slots() {
        let Some(gdb) = game_db() else { return eprintln!("skip: sem gamedata.db") };
        let conn = character(&[("b", "Belt", "Test", &[("+# to maximum Life", "[50]")])], &[], &[]);
        let r = calc(&conn, &gdb);
        // Sem fontes nem charms: sem charm slots (e sem nota de dados em falta).
        assert!(r.charm_slots.is_none());
        assert!(!r.notes.iter().any(|n| n.contains("CharmSlotsMax")));
    }

    #[test]
    fn flow_belt_plus_two() {
        let Some(gdb) = game_db() else { return eprintln!("skip: sem gamedata.db") };
        let conn = character(&[("b", "Belt", "Test", &[BELT2]), ("c1", "Flask", "Thawing Charm", &[])], &[], &[]);
        let cs = calc(&conn, &gdb).charm_slots.unwrap();
        assert_eq!((cs.total, cs.occupied, cs.empty, cs.max), (2., 1., 1., 6.));
        assert_eq!(cs.slot_sources(), vec![Some("Test".into()), Some("Test".into())]);
    }

    #[test]
    fn flow_quest_plus_one_from_api() {
        let Some(gdb) = game_db() else { return eprintln!("skip: sem gamedata.db") };
        let conn = character(&[("b", "Belt", "Test", &[BELT2])], &QUEST_CHARMS, &[]);
        let r = calc(&conn, &gdb);
        let cs = r.charm_slots.as_ref().unwrap();
        assert_eq!((cs.total, cs.empty), (3., 3.));
        assert!(cs.sources.iter().any(|s| s.source == "Quest rewards" && s.value == 1.));
        // A opção de quest da Configuração mostra o que veio da personagem.
        let o = r.config.iter().find(|o| o.var.as_deref().is_some_and(|v| v.contains("Valley of the Titans"))).unwrap();
        assert!(o.auto.as_str().is_some_and(|v| v.contains("Charm Charges") && v.contains("+1 Charm Slot")), "{:?}", o.auto);
        assert_eq!(o.auto_reason.as_deref(), Some(crate::calc::config::QUEST_AUTO_REASON));
    }

    #[test]
    fn flow_quest_override_in_config() {
        let Some(gdb) = game_db() else { return eprintln!("skip: sem gamedata.db") };
        let var = "questAct 2Valley of the TitansMedallion";
        // Utilizador diz que não fez a quest: a linha da API sai, sem duplicar.
        let conn = character(&[("b", "Belt", "Test", &[BELT2])], &QUEST_CHARMS, &[(var, JsonValue::from("None"))]);
        assert_eq!(calc(&conn, &gdb).charm_slots.unwrap().total, 2.);
        // Escolhe a outra opção: conta +1 da Configuração, não +2.
        let other = "30% increased Charm Effect Duration\n\t+1 Charm Slot";
        let conn = character(&[("b", "Belt", "Test", &[BELT2])], &QUEST_CHARMS, &[(var, JsonValue::from(other))]);
        let cs = calc(&conn, &gdb).charm_slots.unwrap();
        assert_eq!(cs.total, 3.);
        assert!(cs.sources.iter().all(|s| s.source != "Quest rewards"));
    }

    #[test]
    fn flow_capped_by_game_max() {
        let Some(gdb) = game_db() else { return eprintln!("skip: sem gamedata.db") };
        let conn = character(
            &[("b", "Belt", "Test", &[("Has # Charm Slots", "[3]")]), ("a", "Amulet", "Test", &[("+# Charm Slots", "[4]")])],
            &QUEST_CHARMS,
            &[],
        );
        let cs = calc(&conn, &gdb).charm_slots.unwrap();
        assert_eq!((cs.uncapped, cs.total, cs.max), (8., 6., 6.));
    }

    #[test]
    fn flow_spirit_per_empty_slot() {
        let Some(gdb) = game_db() else { return eprintln!("skip: sem gamedata.db") };
        let spirit = |charms: usize| {
            let mut items: Vec<(&str, &str, &str, Lines)> = vec![
                ("b", "Belt", "Test", &[BELT2]),
                ("a", "Amulet", "Test", &[("+# to Spirit for each of your empty Charm slots", "[40]")]),
            ];
            for id in ["c1", "c2"].into_iter().take(charms) {
                items.push((id, "Flask", "Thawing Charm", &[]));
            }
            let r = calc(&character(&items, &[], &[]), &gdb);
            r.stats.get("Spirit").map_or(0., |s| s.value)
        };
        let (s0, s1, s2) = (spirit(0), spirit(1), spirit(2));
        assert_eq!(s0 - s2, 80., "2 slots vazios = +80 Spirit");
        assert_eq!(s1 - s2, 40., "1 slot vazio = +40 Spirit");
    }
}
