// Passo 2 dos "dados ligados pra Calculator" (decisão do user 2026-10-18):
// a Calculator nunca lê texto. A character API da GGG só dá texto dos mods,
// por isso cada personagem é ligada UMA vez (no import, e de novo com
// "Religar" quando a BD do Admin muda) e o resultado fica em tabelas:
//
//   character_items      — cada item (equipado, jewel, socketed), com o
//                          pai/socket quando está dentro de outro;
//   character_socketed   — o que está em cada socket (gem/support/rune/
//                          soul core/jewel) e o grupo de links;
//   character_skills     — gems por grupo (PoE2: `skills`; PoE1: gems nos
//                          items, agrupadas pelo `group` do socket), com o
//                          `granted_effect_id` do Admin;
//   character_passives   — nodes alocados (árvore, cluster, weapon set do
//                          PoE2, mastery escolhida, override);
//   character_mod_lines  — TODAS as linhas de stat da personagem (items,
//                          quest stats do PoE2, nodes trocados por Timeless
//                          Jewel / atributo escolhido): template (chave
//                          estável `game + template` das `stat_lines` do
//                          Admin), números pela ordem dos `#`, e de onde vem
//                          a linha (mod do PoB, linha do unique, rune,
//                          craft do master, enchant, implicit da base);
//   character_choices    — bandit / pantheon (PoE1);
//   character_link_status — quando foi ligada, contra que fonte, e o que
//                          ficou por ligar.
//
// Ligações por chaves estáveis do jogo (template, mod_id do PoB, nome do
// unique, node id, granted_effect_id) — os ids internos do Admin mudam a
// cada import. O JSON cru em `characters` fica como arquivo: religar
// reconstrói tudo a partir dele.
//
// Identificar o mod (não só a stat line) restringe candidatos como o user
// sugeriu: unique pelo nome, mágico pelos nomes de prefixo/sufixo no nome
// do item, base pelas tags dos pesos de spawn, ilvl pelo nível do mod, e o
// valor tem de caber no range de cada `#`. Mods com várias linhas (híbridos)
// só contam se TODAS as linhas estiverem no item.
use regex::Regex;
use rusqlite::{params, Connection};
use serde::Serialize;
use serde_json::{json, Value as JsonValue};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::OnceLock;

// ---------- Texto ----------

fn number_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    // Igual a ExilePanelAdmin/src-tauri/src/stat_lines.rs — o template tem
    // de sair exatamente igual dos dois lados.
    RE.get_or_init(|| Regex::new(r"\(-?\d+(?:\.\d+)?--?\d+(?:\.\d+)?\)|\d+(?:\.\d+)?").unwrap())
}

fn range_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^\((-?\d+(?:\.\d+)?)-(-?\d+(?:\.\d+)?)\)$").unwrap())
}

fn markup_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\[([^\]|]+)\|([^\]]+)\]|\[([^\]]+)\]").unwrap())
}

// Skills concedidas/triggered por um mod de item: "Trigger Level 20
// [ShieldShatter::20|Shield Shatter] when you Block", "Grants Level 20
// [X|Summon Skeletons] Skill". O id interno no markup (antes de `::`) = o
// `granted_effect_id` na BD de jogo; não há gem socketed, por isso o
// importador tem de criar a skill (senão não aparece na Build tab).
fn granted_skill_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)\b(trigger(?:s)?|grant(?:s)?|cast(?:s)?)\b.*?\blevel\s+(\d+)\b\s*\[([^\]]+)\]").unwrap()
    })
}

/// (granted_effect_id, nome visível, nível, triggered) de cada skill que os
/// mods do item concedem. Espelha `CalcSetup.lua` "Process extra skills
/// granted by items".
fn item_granted_skills(item: &JsonValue) -> Vec<(String, String, i64, bool)> {
    let mut out: Vec<(String, String, i64, bool)> = vec![];
    for f in [
        "implicitMods",
        "explicitMods",
        "craftedMods",
        "enchantMods",
        "fracturedMods",
        "scourgeMods",
        "crucibleMods",
        "veiledMods",
    ] {
        for m in item[f].as_array().into_iter().flatten() {
            // GGG devolve ora string ora `{"description": "..."}`.
            let Some(text) = m.as_str().or_else(|| m["description"].as_str()) else {
                continue;
            };
            let Some(cap) = granted_skill_re().captures(text) else { continue };
            let triggered = cap[1].to_ascii_lowercase().starts_with("trigger");
            let level: i64 = cap[2].parse().unwrap_or(1);
            let inner = &cap[3];
            let (idpart, name) = inner.split_once('|').unwrap_or((inner, inner));
            let id = idpart.split("::").next().unwrap_or(idpart).trim();
            let name = name.trim();
            if id.is_empty() || out.iter().any(|(i, ..)| i == id) {
                continue;
            }
            out.push((id.to_string(), name.to_string(), level, triggered));
        }
    }
    out
}

// `[Armour|Armour]` / `[Spirit]` -> texto visível (marcação da GGG).
pub fn clean(text: &str) -> String {
    markup_re()
        .replace_all(text, |c: &regex::Captures| {
            c.get(2).or_else(|| c.get(3)).unwrap().as_str().to_string()
        })
        .into_owned()
}

// Anotação "advanced mod descriptions" do jogo: o valor atual colado ao range
// do roll — "24(15-25)% increased…", "+53(48-60) to…", "17.9(13.1-18) …".
// Sem a tirar, o `number_re` casa o valor E o range como dois `#` ("##%") e o
// template não bate no das `stat_lines` ("#%") → o mod não mapeia (price check
// deixava de contar os stats do item novo). Fica só o valor. Um range NU
// "(15-25)" (sem dígito antes — como o Admin gera) não é tocado.
fn adv_range_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(\d(?:\.\d+)?)\s*\(-?\d+(?:\.\d+)?--?\d+(?:\.\d+)?\)").unwrap())
}

// Sufixo de fonte que o jogo cola ao fim do mod ("… Energy Shield (rune)",
// "(implicit)", "(enchant)") — não existe nas `stat_lines`, então sem o tirar o
// template não bate e o mod não mapeia. O Admin nunca os gera, por isso é
// seguro tirá-los sempre.
fn source_tag_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)\s*\((?:rune|implicit|enchant(?:ed)?|crafted|fractured|desecrated|augmented|veiled|scourge|synthesised|synthesized)\)\s*$").unwrap()
    })
}

fn flat(text: &str) -> String {
    let stripped = adv_range_re().replace_all(text, "$1");
    let stripped = source_tag_re().replace(&stripped, "");
    stripped.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn template(text: &str) -> String {
    number_re().replace_all(&flat(text), "#").into_owned()
}

pub fn numbers(text: &str) -> Vec<f64> {
    number_re()
        .find_iter(&flat(text))
        .filter_map(|m| m.as_str().parse().ok())
        .collect()
}

// Ranges de cada `#` duma linha do Admin ("(10-19)" ou número fixo).
fn ranges(text: &str) -> Vec<(f64, f64)> {
    number_re()
        .find_iter(&flat(text))
        .filter_map(|m| {
            let s = m.as_str();
            if let Some(c) = range_re().captures(s) {
                let a: f64 = c[1].parse().ok()?;
                let b: f64 = c[2].parse().ok()?;
                // Os números da personagem não têm sinal (o `-` fica no
                // template) — compara em módulo.
                let (a, b) = (a.abs(), b.abs());
                Some((a.min(b), a.max(b)))
            } else {
                let v: f64 = s.parse().ok()?;
                Some((v, v))
            }
        })
        .collect()
}

fn fits(values: &[f64], ranges: &[(f64, f64)], times: f64) -> bool {
    values.len() == ranges.len()
        && values.iter().zip(ranges).all(|(v, (lo, hi))| {
            let v = v / times;
            // Arredondamentos da GGG (36.5 vs 36.48...).
            v >= lo - 0.051 && v <= hi + 0.051
        })
}

// ---------- Índice dos dados de jogo ----------

#[derive(Debug)]
struct ModDef {
    // mod | master | rune | unique | enchant | base
    kind: &'static str,
    // Chave estável: "Item/AddedColdDamage5", "Adept Rune/armour", "master/12",
    // "<nome do unique>|<base>", "<slot>/<source>/<idx>", nome da base.
    reference: String,
    source: String,
    mod_type: Option<String>,
    affix: Option<String>,
    level: i64,
    weights: Vec<(String, f64)>,
    lines: Vec<usize>,
}

#[derive(Debug)]
struct DefLine {
    def: usize,
    line_index: i64,
    ranges: Vec<(f64, f64)>,
    bonded: bool,
    rune: Option<String>,
}

#[derive(Default)]
pub struct GameIndex {
    tree_version: Option<String>,
    stat_templates: HashMap<String, String>,
    defs: Vec<ModDef>,
    lines: Vec<DefLine>,
    by_template: HashMap<String, Vec<usize>>,
    uniques: HashMap<String, Vec<usize>>,
    base_tags: HashMap<String, Vec<String>>,
    base_def: HashMap<String, usize>,
    gems: HashMap<String, String>,
    // Ataques por omissão com várias variantes (Mace Strike 1H/2H/dupla,
    // Spear Stab com buckler): `gameId` → granted effect, e
    // (arma principal, secundária) → gameIds (CharacterMeleeSkills.lua).
    gem_by_game_id: HashMap<String, (String, String)>,
    melee: HashMap<(String, String), Vec<String>>,
    // base → item_type (Admin `base_items`), pra saber as armas.
    base_type: HashMap<String, String>,
    tree_nodes: HashSet<i64>,
    // node -> (nome, linhas de stat); mastery (node, efeito) -> linhas.
    node_stats: HashMap<i64, (String, Vec<String>)>,
    mastery: HashMap<(i64, i64), Vec<String>>,
    // Pras jewels de raio: node -> (x, y, tipo, de ascendancy) e a ordem
    // dos sockets (`jewel_data[x]` → `jewel_slots[x]`).
    node_geo: HashMap<i64, (f64, f64, String, bool)>,
    jewel_slots: Vec<i64>,
    // Nodes `isSwitchable` (PoE2): (node, classe base) -> linhas da versão
    // dessa classe (Admin `passive_node_choices` kind "class:<Classe>").
    class_option: HashMap<(i64, String), Vec<String>>,
    // Cluster jewels (PoE1): dados p/ gerar os subgraphs como o PoB.
    cluster: Option<std::sync::Arc<crate::cluster_jewels::ClusterData>>,
    // Árvore feita à mão (ex. PoE2 1.0 antes dos dados oficiais): id da
    // árvore que a personagem traz (versão anterior) -> id nesta versão.
    // Vazio nas árvores importadas. Ids sem par ficam como vêm (`known` = 0,
    // sem stats) — ver `tree_id_map`.
    prev_ids: HashMap<i64, i64>,
}

impl GameIndex {
    // Id de node da personagem -> id na árvore ligada.
    fn tree_id(&self, node: i64) -> i64 {
        self.prev_ids.get(&node).copied().unwrap_or(node)
    }
}

fn q<T>(
    conn: &Connection,
    sql: &str,
    game: &str,
    f: impl FnMut(&rusqlite::Row) -> rusqlite::Result<T>,
) -> Result<Vec<T>, String> {
    let mut stmt = conn.prepare(sql).map_err(|e| e.to_string())?;
    let rows = stmt.query_map([game], f).map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

/// Linhas de um texto de stat do PoB (separadas por `\n`), sem vazias.
fn split_lines(t: &str) -> Vec<String> {
    t.split('\n').map(str::trim).filter(|l| !l.is_empty()).map(String::from).collect()
}

fn json_strings(s: Option<String>) -> Vec<String> {
    s.and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
        .unwrap_or_default()
}

impl GameIndex {
    fn add_def(&mut self, def: ModDef) -> usize {
        self.defs.push(def);
        self.defs.len() - 1
    }

    fn add_line(&mut self, def: usize, line_index: i64, text: &str, _implicit: bool, bonded: bool) {
        let text = clean(text);
        let t = template(&text);
        if t.trim().is_empty() {
            return;
        }
        let rune = (self.defs[def].kind == "rune").then(|| {
            self.defs[def]
                .reference
                .split('/')
                .next()
                .unwrap_or("")
                .to_string()
        });
        self.lines.push(DefLine {
            def,
            line_index,
            ranges: ranges(&text),
            bonded,
            rune,
        });
        let i = self.lines.len() - 1;
        self.defs[def].lines.push(i);
        self.by_template.entry(t).or_default().push(i);
    }

    // Lê da BD de jogo (Admin ou pacote) tudo o que a ligação precisa.
    pub fn load(
        conn: &Connection,
        game: &str,
        tree_version: Option<String>,
    ) -> Result<GameIndex, String> {
        let mut ix = GameIndex {
            tree_version: tree_version.clone(),
            ..Default::default()
        };

        let stats = q(
            conn,
            "SELECT template, status FROM stat_lines WHERE game = ?1",
            game,
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
        )
        .map_err(|e| {
            format!("stat lines missing in the game DB (in the Admin: Stat lines tab → Gerar) — {e}")
        })?;
        if stats.is_empty() {
            return Err(format!(
                "{game} stat lines not generated yet (in the Admin: Stat lines tab → Gerar)"
            ));
        }
        ix.stat_templates = stats.into_iter().collect();

        // Mods do PoB.
        let mods = q(conn, "SELECT id, source, mod_id, mod_type, affix, COALESCE(level, 0) FROM mods WHERE game = ?1", game, |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, Option<String>>(3)?, r.get::<_, Option<String>>(4)?, r.get::<_, i64>(5)?))
        })?;
        let mut weights: HashMap<i64, Vec<(String, f64)>> = HashMap::new();
        for (id, tag, w) in q(
            conn,
            "SELECT w.mod_id, w.base_tag, COALESCE(w.weight, 0) FROM mod_weights w JOIN mods m ON m.id = w.mod_id WHERE m.game = ?1",
            game,
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, f64>(2)?)),
        )? {
            weights.entry(id).or_default().push((tag, w));
        }
        let mut def_of: HashMap<i64, usize> = HashMap::new();
        for (id, source, mod_id, mod_type, affix, level) in mods {
            let d = ix.add_def(ModDef {
                kind: "mod",
                reference: format!("{source}/{mod_id}"),
                source,
                mod_type,
                affix,
                level,
                weights: weights.remove(&id).unwrap_or_default(),
                lines: vec![],
            });
            def_of.insert(id, d);
        }
        for (id, li, text) in q(
            conn,
            "SELECT s.mod_id, s.line_index, s.description FROM mod_stat_lines s JOIN mods m ON m.id = s.mod_id WHERE m.game = ?1 ORDER BY s.mod_id, s.line_index",
            game,
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?)),
        )? {
            if let Some(&d) = def_of.get(&id) {
                ix.add_line(d, li, &text, false, false);
            }
        }

        // Crafts do master (PoE1).
        let mut def_of: HashMap<i64, usize> = HashMap::new();
        for (id, idx, mod_type, affix, level) in q(
            conn,
            "SELECT id, idx, mod_type, affix, COALESCE(level, 0) FROM mod_master WHERE game = ?1",
            game,
            |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, Option<String>>(2)?,
                    r.get::<_, Option<String>>(3)?,
                    r.get::<_, i64>(4)?,
                ))
            },
        )? {
            let d = ix.add_def(ModDef {
                kind: "master",
                reference: format!("master/{idx}"),
                source: "Master".into(),
                mod_type,
                affix,
                level,
                weights: vec![],
                lines: vec![],
            });
            def_of.insert(id, d);
        }
        for (id, li, text) in q(
            conn,
            "SELECT s.master_id, s.line_index, s.description FROM mod_master_stat_lines s JOIN mod_master m ON m.id = s.master_id WHERE m.game = ?1",
            game,
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?)),
        )? {
            if let Some(&d) = def_of.get(&id) {
                ix.add_line(d, li, &text, false, false);
            }
        }

        // Runes / soul cores (PoE2), por slot; `bonded` = linha bonded.
        let mut def_of: HashMap<i64, usize> = HashMap::new();
        for (id, name, slot, level) in q(
            conn,
            "SELECT id, rune_name, slot, COALESCE(level_req, 0) FROM mod_runes WHERE game = ?1",
            game,
            |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, i64>(3)?,
                ))
            },
        )? {
            let d = ix.add_def(ModDef {
                kind: "rune",
                reference: format!("{name}/{slot}"),
                source: "Rune".into(),
                mod_type: None,
                affix: None,
                level,
                weights: vec![],
                lines: vec![],
            });
            def_of.insert(id, d);
        }
        for (id, li, text, bonded) in q(
            conn,
            "SELECT s.rune_id, s.line_index, s.description, s.bonded FROM mod_rune_stat_lines s JOIN mod_runes m ON m.id = s.rune_id WHERE m.game = ?1",
            game,
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?, r.get::<_, i64>(3)? != 0)),
        )? {
            if let Some(&d) = def_of.get(&id) {
                ix.add_line(d, li, &text, false, bonded);
            }
        }

        // Uniques: um def por (nome, base), indexado pelo nome.
        let mut def_of: HashMap<i64, usize> = HashMap::new();
        for (id, name, base) in q(
            conn,
            "SELECT id, name, base_type FROM uniques WHERE game = ?1",
            game,
            |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            },
        )? {
            let d = ix.add_def(ModDef {
                kind: "unique",
                reference: format!("{name}|{base}"),
                source: "Unique".into(),
                mod_type: None,
                affix: None,
                level: 0,
                weights: vec![],
                lines: vec![],
            });
            ix.uniques.entry(name).or_default().push(d);
            def_of.insert(id, d);
        }
        for (id, li, text, implicit) in q(
            conn,
            "SELECT l.unique_id, l.line_index, l.text, l.is_implicit FROM unique_mod_lines l JOIN uniques u ON u.id = l.unique_id WHERE u.game = ?1",
            game,
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?, r.get::<_, i64>(3)? != 0)),
        )? {
            if let Some(&d) = def_of.get(&id) {
                ix.add_line(d, li, &text, implicit, false);
            }
        }

        // Enchants (PoE1: lab, anoints de amuleto...). Tabela pode não existir
        // em BDs antigas — não é fatal.
        let mut def_of: HashMap<i64, usize> = HashMap::new();
        if let Ok(rows) = q(
            conn,
            "SELECT id, slot, source, enchant_idx FROM enchants WHERE game = ?1",
            game,
            |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, i64>(3)?,
                ))
            },
        ) {
            for (id, slot, source, idx) in rows {
                let d = ix.add_def(ModDef {
                    kind: "enchant",
                    reference: format!("{slot}/{source}/{idx}"),
                    source,
                    mod_type: None,
                    affix: None,
                    level: 0,
                    weights: vec![],
                    lines: vec![],
                });
                def_of.insert(id, d);
            }
            for (id, li, text) in q(
                conn,
                "SELECT l.enchant_id, l.line_index, l.text FROM enchant_lines l JOIN enchants e ON e.id = l.enchant_id WHERE e.game = ?1",
                game,
                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?)),
            )? {
                if let Some(&d) = def_of.get(&id) {
                    ix.add_line(d, li, &text, false, false);
                }
            }
        }

        // Bases: tags (pesos de spawn) + implicit da base.
        for (name, tags, implicit, item_type) in q(
            conn,
            "SELECT name, tags, implicit, item_type FROM base_items WHERE game = ?1",
            game,
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, Option<String>>(2)?,
                    r.get::<_, Option<String>>(3)?,
                ))
            },
        )? {
            if let Some(t) = item_type {
                ix.base_type.insert(name.clone(), t);
            }
            ix.base_tags.insert(name.clone(), json_strings(tags));
            if let Some(imp) = implicit.filter(|s| !s.trim().is_empty()) {
                let d = ix.add_def(ModDef {
                    kind: "base",
                    reference: name.clone(),
                    source: "Base".into(),
                    mod_type: None,
                    affix: None,
                    level: 0,
                    weights: vec![],
                    lines: vec![],
                });
                for (i, line) in imp.split('\n').enumerate() {
                    ix.add_line(d, i as i64, line, true, false);
                }
                ix.base_def.insert(name, d);
            }
        }

        // Gems: nome visível -> granted_effect_id.
        for (name, base, effect) in q(conn, "SELECT name, base_type_name, granted_effect_id FROM gems WHERE game = ?1 AND granted_effect_id IS NOT NULL", game, |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, String>(2)?))
        })? {
            if let Some(b) = base {
                ix.gems.entry(b).or_insert_with(|| effect.clone());
            }
            ix.gems.entry(name).or_insert(effect);
        }
        // BD do Admin antiga (sem `game_id` / tabela) → fica só pelo nome.
        if let Ok(rows) = q(conn, "SELECT game_id, granted_effect_id, name FROM gems WHERE game = ?1 AND game_id IS NOT NULL AND granted_effect_id IS NOT NULL", game, |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))
        }) {
            for (gid, effect, name) in rows {
                ix.gem_by_game_id.insert(gid, (effect, name));
            }
        }
        if let Ok(rows) = q(conn, "SELECT main_type, off_type, game_id FROM character_melee_skills WHERE game = ?1 ORDER BY position", game, |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))
        }) {
            for (main, off, gid) in rows {
                ix.melee.entry((main, off)).or_default().push(gid);
            }
        }

        if let Some(v) = &tree_version {
            let mut stmt = conn
                .prepare("SELECT node_id FROM passive_nodes WHERE game = ?1 AND tree_version = ?2")
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map((game, v), |r| r.get::<_, i64>(0))
                .map_err(|e| e.to_string())?;
            ix.tree_nodes = rows.collect::<Result<_, _>>().map_err(|e| e.to_string())?;
            let mut stmt = conn
                .prepare(
                    "SELECT n.node_id, n.name, s.text FROM passive_nodes n LEFT JOIN passive_node_stats s ON s.node_ref = n.id
                     WHERE n.game = ?1 AND n.tree_version = ?2 ORDER BY n.node_id, s.line_index",
                )
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map((game, v), |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, Option<String>>(2)?,
                    ))
                })
                .map_err(|e| e.to_string())?;
            for row in rows {
                let (id, name, text) = row.map_err(|e| e.to_string())?;
                let e = ix.node_stats.entry(id).or_insert_with(|| (name, vec![]));
                // Uma entrada do PoB pode ter várias linhas ("A\nB", ex. Magebane:
                // "Dexterity provides no inherent bonus…\n+1% Chance to
                // Suppress…"); o PoB processa cada linha à parte.
                e.1.extend(text.into_iter().flat_map(|t| split_lines(&t)));
            }
            let mut stmt = conn
                .prepare(
                    "SELECT n.node_id, c.choice_id, c.stats FROM passive_node_choices c JOIN passive_nodes n ON n.id = c.node_ref
                     WHERE n.game = ?1 AND n.tree_version = ?2 AND c.choice_id IS NOT NULL",
                )
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map((game, v), |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, Option<String>>(2)?,
                    ))
                })
                .map_err(|e| e.to_string())?;
            for row in rows {
                let (node, choice, stats) = row.map_err(|e| e.to_string())?;
                ix.mastery.insert((node, choice), json_strings(stats).iter().flat_map(|t| split_lines(t)).collect());
            }
            if let Ok(mut stmt) = conn.prepare(
                "SELECT n.node_id, substr(c.kind, 7), c.stats FROM passive_node_choices c JOIN passive_nodes n ON n.id = c.node_ref
                 WHERE n.game = ?1 AND n.tree_version = ?2 AND c.kind LIKE 'class:%'",
            ) {
                if let Ok(rows) = stmt.query_map((game, v), |r| {
                    Ok(((r.get::<_, i64>(0)?, r.get::<_, String>(1)?), r.get::<_, Option<String>>(2)?))
                }) {
                    ix.class_option = rows.flatten().map(|(k, st)| (k, json_strings(st))).collect();
                }
            }
            // Posições (tree_layout_nodes) — sem elas não há efeitos de raio.
            if let Ok(mut stmt) = conn.prepare(
                "SELECT n.node_id, l.x, l.y, COALESCE(n.node_type, ''), n.ascendancy_name IS NOT NULL
                 FROM passive_nodes n JOIN tree_layout_nodes l ON l.game = n.game AND l.tree_version = n.tree_version AND l.node_id = n.node_id
                 WHERE n.game = ?1 AND n.tree_version = ?2",
            ) {
                if let Ok(rows) = stmt.query_map((game, v), |r| {
                    Ok((r.get::<_, i64>(0)?, (r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))
                }) {
                    ix.node_geo = rows.flatten().collect();
                }
            }
            let slots: Option<String> = conn
                .query_row(
                    "SELECT jewel_slots FROM passive_tree_versions WHERE game = ?1 AND tree_version = ?2",
                    (game, v),
                    |r| r.get(0),
                )
                .ok()
                .flatten();
            ix.jewel_slots = match slots.and_then(|s| serde_json::from_str::<JsonValue>(&s).ok()) {
                Some(JsonValue::Array(a)) => a.iter().filter_map(as_i64).collect(),
                Some(JsonValue::Object(o)) => {
                    let mut k: Vec<(i64, i64)> = o
                        .iter()
                        .filter_map(|(k, v)| Some((k.parse().ok()?, as_i64(v)?)))
                        .collect();
                    k.sort();
                    k.into_iter().map(|x| x.1).collect()
                }
                _ => vec![],
            };
            ix.cluster = crate::cluster_jewels::ClusterData::cached(conn, game, v);
            ix.prev_ids = crate::tree_id_map::prev_map(conn, game, v);
        }
        Ok(ix)
    }
}

// ---------- Linhas de um dono (item / quest / node) ----------

#[derive(Debug, Clone, Serialize)]
pub struct Line {
    pub kind: String,
    pub text: String,
    pub template: String,
    pub values: Vec<f64>,
    pub stat_status: Option<String>,
    pub flags: JsonValue,
    pub link_kind: Option<String>,
    pub link_ref: Option<String>,
    pub link_detail: Option<String>,
}

fn make_line(ix: &GameIndex, kind: &str, raw: &str, flags: JsonValue) -> Vec<Line> {
    let text = flat(&clean(raw));
    if text.is_empty() {
        return vec![];
    }
    // A GGG às vezes junta duas stats numa só entrada com `\n`; se o todo não
    // é um template conhecido, parte.
    let whole = template(&text);
    let parts: Vec<String> = if ix.stat_templates.contains_key(&whole) || !raw.contains('\n') {
        vec![text]
    } else {
        clean(raw)
            .split('\n')
            .map(flat)
            .filter(|s| !s.is_empty())
            .collect()
    };
    parts
        .into_iter()
        .map(|t| {
            let tpl = template(&t);
            Line {
                kind: kind.to_string(),
                values: numbers(&t),
                stat_status: ix.stat_templates.get(&tpl).cloned(),
                template: tpl,
                text: t,
                flags: flags.clone(),
                link_kind: None,
                link_ref: None,
                link_detail: None,
            }
        })
        .collect()
}

// PassiveTree.lua `ProcessStats`: linha que o PoB não percebe sozinha junta-se
// às seguintes até dar um template que percebe (o Admin gera esses templates
// combinados). A 1ª fica com o texto todo; as outras ficam inativas
// (`link_kind` "combined").
fn combine_lines(ix: &GameIndex, lines: &mut [Line]) {
    let good = |s: Option<&String>| s.is_some_and(|s| matches!(s.as_str(), "ok" | "fixed" | "unresolved"));
    let mut i = 0;
    while i < lines.len() {
        if !good(lines[i].stat_status.as_ref()) {
            for end in i + 1..lines.len().min(i + 7) {
                let text = lines[i..=end].iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join(" ");
                let tpl = template(&text);
                let Some(st) = ix.stat_templates.get(&tpl).filter(|s| good(Some(s))).cloned() else {
                    continue;
                };
                lines[i].values = numbers(&text);
                lines[i].text = text;
                lines[i].template = tpl;
                lines[i].stat_status = Some(st);
                for l in &mut lines[i + 1..=end] {
                    l.link_kind = Some("combined".into());
                }
                i = end;
                break;
            }
        }
        i += 1;
    }
}

// Contexto do item pra escolher entre mods candidatos.
struct ItemCtx<'a> {
    name: String,
    base: String,
    rarity: String,
    ilvl: i64,
    tags: &'a [String],
    // Runes socketed (nome -> quantas).
    runes: HashMap<String, usize>,
}

fn weight_for(def: &ModDef, tags: &[String]) -> Option<f64> {
    if def.weights.is_empty() {
        return None;
    }
    // Ordem do PoB perdeu-se na tabela: tag específica ganha à `default`.
    let specific = def
        .weights
        .iter()
        .filter(|(t, _)| t != "default" && tags.contains(t))
        .map(|(_, w)| *w)
        .fold(None, |a: Option<f64>, w| Some(a.map_or(w, |a| a.max(w))));
    specific.or_else(|| {
        def.weights
            .iter()
            .find(|(t, _)| t == "default")
            .map(|(_, w)| *w)
    })
}

fn prior(def: &ModDef, ctx: &ItemCtx, line: &Line) -> i64 {
    let mut p = 0;
    if let Some(w) = weight_for(def, ctx.tags) {
        p += if w > 0. { 4 } else { -4 };
    }
    if def.level > 0 && ctx.ilvl > 0 && def.level > ctx.ilvl {
        p -= 3;
    }
    if ctx.rarity == "magic" {
        if let Some(a) = def.affix.as_deref().filter(|a| !a.is_empty()) {
            if ctx.name.contains(a) {
                p += 8;
            }
        }
    }
    let desecrated = line
        .flags
        .get("desecrated")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    if desecrated == (def.source == "Desecrated") {
        p += if desecrated { 8 } else { 0 };
    } else if desecrated {
        p -= 2;
    }
    p += match def.source.as_str() {
        "Item" | "Explicit" | "Jewel" | "JewelAbyss" | "JewelCluster" | "JewelCharm" | "Flask"
        | "Charm" | "Tincture" => 2,
        "ItemExclusive" | "Exclusive" | "Corrupted" | "Corruption" => 1,
        _ => 0,
    };
    p
}

// Liga um conjunto de linhas (um "pool" do item) a defs de jogo. `allowed`
// diz que kinds de def servem pra este pool.
fn assign(
    ix: &GameIndex,
    ctx: &ItemCtx,
    lines: &mut [Line],
    allowed: &dyn Fn(&ModDef, &DefLine, &Line) -> bool,
    multiplier: &dyn Fn(&DefLine) -> usize,
) {
    // (def -> [(linha do item, linha do def)])
    let mut hits: HashMap<usize, Vec<(usize, usize)>> = HashMap::new();
    for (li, line) in lines.iter().enumerate() {
        if line.link_kind.is_some() {
            continue;
        }
        for &dl in ix.by_template.get(&line.template).into_iter().flatten() {
            let d = &ix.lines[dl];
            let def = &ix.defs[d.def];
            if !allowed(def, d, line) {
                continue;
            }
            let n = multiplier(d).max(1);
            if (1..=n).any(|k| fits(&line.values, &d.ranges, k as f64)) {
                hits.entry(d.def).or_default().push((li, dl));
            }
        }
    }
    // Completo = todas as linhas do def têm uma linha do item distinta.
    let mut ranked: Vec<(usize, bool, usize, i64)> = hits
        .iter()
        .map(|(&d, h)| {
            let def = &ix.defs[d];
            let covered: HashSet<usize> = h.iter().map(|(_, dl)| *dl).collect();
            let complete = covered.len() == def.lines.len();
            let p = h
                .iter()
                .map(|(li, _)| prior(def, ctx, &lines[*li]))
                .max()
                .unwrap_or(0);
            (d, complete, covered.len(), p)
        })
        .collect();
    ranked.sort_by(|a, b| {
        b.1.cmp(&a.1)
            .then(b.2.cmp(&a.2))
            .then(b.3.cmp(&a.3))
            .then(ix.defs[a.0].level.cmp(&ix.defs[b.0].level).reverse())
    });

    let mut used: HashSet<usize> = lines
        .iter()
        .enumerate()
        .filter(|(_, l)| l.link_kind.is_some())
        .map(|(i, _)| i)
        .collect();
    for (d, complete, _, _) in ranked {
        let def = &ix.defs[d];
        // Uniques podem ter variantes/linhas que não rolaram: não precisam
        // de estar completos. Os outros sim (híbridos).
        if !complete && def.kind != "unique" {
            continue;
        }
        let mut pick: Vec<(usize, usize)> = vec![];
        let mut taken_def: HashSet<usize> = HashSet::new();
        for &(li, dl) in &hits[&d] {
            if !used.contains(&li)
                && !taken_def.contains(&dl)
                && !pick.iter().any(|(l, _)| *l == li)
            {
                pick.push((li, dl));
                taken_def.insert(dl);
            }
        }
        if def.kind != "unique" && taken_def.len() != def.lines.len() {
            continue;
        }
        for (li, dl) in pick {
            used.insert(li);
            let d_line = &ix.lines[dl];
            let line = &mut lines[li];
            line.link_kind = Some(def.kind.to_string());
            line.link_ref = Some(def.reference.clone());
            let mut detail = json!({ "line": d_line.line_index });
            if let Some(t) = &def.mod_type {
                detail["type"] = json!(t);
            }
            if let Some(a) = def.affix.as_deref().filter(|a| !a.is_empty()) {
                detail["affix"] = json!(a);
            }
            if def.level > 0 {
                detail["level"] = json!(def.level);
            }
            if !fits(&line.values, &d_line.ranges, 1.) {
                detail["stacked"] = json!(true);
            }
            line.link_detail = Some(detail.to_string());
        }
    }
}

fn is_flag(line: &Line, f: &str) -> bool {
    line.flags.get(f).and_then(|v| v.as_bool()).unwrap_or(false)
}

fn rarity_of(item: &JsonValue) -> String {
    item["rarity"]
        .as_str()
        .or_else(|| item["frameTypeId"].as_str())
        .map(|s| s.to_lowercase())
        .or_else(|| {
            Some(
                match item["frameType"].as_i64()? {
                    0 => "normal",
                    1 => "magic",
                    2 => "rare",
                    3 => "unique",
                    4 => "gem",
                    _ => "other",
                }
                .to_string(),
            )
        })
        .unwrap_or_default()
}

// Liga todas as linhas de um item.
pub fn link_item(ix: &GameIndex, item: &JsonValue) -> Vec<Line> {
    let rarity = rarity_of(item);
    let base = item["baseType"]
        .as_str()
        .or_else(|| item["typeLine"].as_str())
        .unwrap_or_default()
        .to_string();
    let name = item["name"].as_str().unwrap_or_default().to_string();
    let empty: Vec<String> = vec![];
    let mut runes: HashMap<String, usize> = HashMap::new();
    for s in item["socketedItems"].as_array().into_iter().flatten() {
        if s["frameTypeId"].as_str() == Some("Currency") || s.get("socketedIcon").is_some() {
            *runes
                .entry(s["typeLine"].as_str().unwrap_or_default().to_string())
                .or_default() += 1;
        }
    }
    let ctx = ItemCtx {
        name: name.clone(),
        base: base.clone(),
        rarity: rarity.clone(),
        ilvl: item["ilvl"].as_i64().unwrap_or(0),
        tags: ix.base_tags.get(&base).unwrap_or(&empty),
        runes,
    };

    let mut lines: Vec<Line> = vec![];
    let obj = item.as_object();
    for (key, list) in obj.into_iter().flatten() {
        let Some(kind) = key.strip_suffix("Mods") else {
            continue;
        };
        let Some(list) = list.as_array() else {
            continue;
        };
        for m in list {
            let (text, flags) = match m {
                JsonValue::String(s) => (s.clone(), json!({})),
                JsonValue::Object(o) => (
                    o.get("description")
                        .and_then(|d| d.as_str())
                        .unwrap_or_default()
                        .to_string(),
                    o.get("flags").cloned().unwrap_or(json!({})),
                ),
                _ => continue,
            };
            // PoE2: "[ShamanOnlyMods|Bonded]: +80 to maximum Life" nos runeMods.
            let cleaned = clean(&text);
            if let Some(rest) = cleaned.strip_prefix("Bonded: ") {
                lines.extend(make_line(ix, "bonded", rest, flags));
            } else {
                lines.extend(make_line(ix, kind, &text, flags));
            }
        }
    }
    if rarity == "gem" || lines.is_empty() {
        return lines;
    }

    let is_unique = rarity == "unique" || rarity == "relic";
    let unique_defs: HashSet<usize> = if is_unique {
        ix.uniques
            .get(&name)
            .into_iter()
            .flatten()
            .copied()
            .collect()
    } else {
        HashSet::new()
    };
    let base_def = ix.base_def.get(&ctx.base).copied();
    let none = |_: &DefLine| 1usize;

    // Uniques: só as linhas do próprio unique (mesmo nome), implicits incluídos.
    if is_unique && !unique_defs.is_empty() {
        let (mut pool, idx) = split(&mut lines, |l| {
            matches!(
                l.kind.as_str(),
                "explicit" | "implicit" | "fractured" | "crafted"
            ) && !is_flag(l, "crafted")
        });
        assign(
            ix,
            &ctx,
            &mut pool,
            &|_, d, _| unique_defs.contains(&d.def),
            &none,
        );
        // Fora do range (unique antigo / legacy): liga pelo template só.
        for l in pool.iter_mut().filter(|l| l.link_kind.is_none()) {
            if let Some(&dl) = ix
                .by_template
                .get(&l.template)
                .into_iter()
                .flatten()
                .find(|&&dl| unique_defs.contains(&ix.lines[dl].def))
            {
                let def = &ix.defs[ix.lines[dl].def];
                l.link_kind = Some("unique".into());
                l.link_ref = Some(def.reference.clone());
                l.link_detail = Some(
                    json!({ "line": ix.lines[dl].line_index, "out_of_range": true }).to_string(),
                );
            }
        }
        merge(&mut lines, pool, idx);
    }

    // Implicits: o da base primeiro, depois mods (corrupted, eldritch,
    // synthesis, delve...).
    {
        let (mut pool, idx) = split(&mut lines, |l| {
            l.kind == "implicit" && l.link_kind.is_none()
        });
        if let Some(bd) = base_def {
            assign(ix, &ctx, &mut pool, &|_, d, _| d.def == bd, &none);
        }
        assign(ix, &ctx, &mut pool, &|def, _, _| def.kind == "mod", &none);
        merge(&mut lines, pool, idx);
    }

    // Explicit / fractured / crafted / desecrated / utility.
    {
        let (mut pool, idx) = split(&mut lines, |l| {
            matches!(
                l.kind.as_str(),
                "explicit" | "fractured" | "crafted" | "utility" | "veiled" | "crucible"
            ) && l.link_kind.is_none()
        });
        assign(
            ix,
            &ctx,
            &mut pool,
            &|def, _, line| {
                if is_flag(line, "crafted") || line.kind == "crafted" {
                    def.kind == "master" || def.kind == "mod"
                } else {
                    def.kind == "mod"
                }
            },
            &none,
        );
        merge(&mut lines, pool, idx);
    }

    // Enchants.
    {
        let (mut pool, idx) = split(&mut lines, |l| l.kind == "enchant" && l.link_kind.is_none());
        assign(
            ix,
            &ctx,
            &mut pool,
            &|def, _, _| def.kind == "enchant" || def.kind == "mod",
            &none,
        );
        merge(&mut lines, pool, idx);
    }

    // Runes (somadas pela GGG quando há várias iguais) e bonded.
    {
        let runes = &ctx.runes;
        let (mut pool, idx) = split(&mut lines, |l| {
            (l.kind == "rune" || l.kind == "bonded") && l.link_kind.is_none()
        });
        let mult = |d: &DefLine| {
            d.rune
                .as_ref()
                .and_then(|r| runes.get(r))
                .copied()
                .unwrap_or(1)
        };
        assign(
            ix,
            &ctx,
            &mut pool,
            &|def, d, line| {
                def.kind == "rune"
                    && d.bonded == (line.kind == "bonded")
                    && d.rune
                        .as_ref()
                        .is_some_and(|r| runes.is_empty() || runes.contains_key(r))
            },
            &mult,
        );
        merge(&mut lines, pool, idx);
    }
    lines
}

// Tira as linhas que cumprem `pred` (pra ligar à parte) e lembra a posição.
fn split(lines: &mut Vec<Line>, pred: impl Fn(&Line) -> bool) -> (Vec<Line>, Vec<usize>) {
    let idx: Vec<usize> = lines
        .iter()
        .enumerate()
        .filter(|(_, l)| pred(l))
        .map(|(i, _)| i)
        .collect();
    let pool = idx.iter().map(|&i| lines[i].clone()).collect();
    (pool, idx)
}

fn merge(lines: &mut [Line], pool: Vec<Line>, idx: Vec<usize>) {
    for (l, i) in pool.into_iter().zip(idx) {
        lines[i] = l;
    }
}

// ---------- Personagem inteira ----------

#[derive(Debug, Default, Serialize)]
pub struct LinkReport {
    pub items: usize,
    pub lines: usize,
    // Linhas com stat line conhecida (a Calculator consegue usar).
    pub lines_with_stat: usize,
    // Linhas de items, e quantas têm mod/unique/rune/... identificado
    // (quest/nodes não têm mod).
    pub item_lines: usize,
    pub lines_with_mod: usize,
    pub skills: usize,
    pub skills_unknown: usize,
    pub passives: usize,
    pub passives_unknown: usize,
    // Até 200 linhas sem stat line, pra rever.
    pub unlinked: Vec<String>,
    pub tree_version: Option<String>,
}

fn prop_number(item: &JsonValue, name: &str) -> Option<i64> {
    item["properties"]
        .as_array()?
        .iter()
        .find(|p| p["name"].as_str().map(clean).as_deref() == Some(name))
        .and_then(|p| {
            let v = p["values"].get(0)?.get(0)?.as_str()?;
            numbers(v).first().map(|n| *n as i64)
        })
}

// Dano/crit/APS/block finais de armas e escudos (já com qualidade e mods
// locais), pelo `type` numérico das properties (não depende da língua):
// 9 físico, 10 elemental, 11 chaos, 12 crit, 13 APS, 15 block. Nos
// elementais o `valueType` diz o elemento (4 fogo, 5 frio, 6 raio).
// Frascos e charms: valores finais das `properties` da GGG (já com
// qualidade e mods locais). Os nomes vêm com marcadores ("Recovers {0} Life
// over {1} Seconds"), por isso é o nome da propriedade, não texto livre.
fn flask_props(item: &JsonValue) -> Option<JsonValue> {
    let mut out = serde_json::Map::new();
    for p in item["properties"].as_array()? {
        let name = clean(p["name"].as_str().unwrap_or_default());
        let vals: Vec<f64> = p["values"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| numbers(v.get(0)?.as_str()?).first().copied())
            .collect();
        let v = |i: usize| vals.get(i).copied();
        match name.as_str() {
            "Flask" => {
                out.insert("kind".into(), "flask".into());
            }
            "Charm" => {
                out.insert("kind".into(), "charm".into());
            }
            "Recovers {0} Life over {1} Seconds" => {
                out.insert("Life".into(), v(0)?.into());
                out.insert("Duration".into(), v(1)?.into());
            }
            "Recovers {0} Mana over {1} Seconds" => {
                out.insert("Mana".into(), v(0)?.into());
                out.insert("Duration".into(), v(1)?.into());
            }
            "Lasts {0} Seconds" | "Lasts {0} Second" => {
                out.insert("Duration".into(), v(0)?.into());
            }
            "Consumes {0} of {1} Charges on use" => {
                out.insert("ChargesUsed".into(), v(0)?.into());
                out.insert("ChargesMax".into(), v(1)?.into());
            }
            "Currently has {0} Charges" => {
                out.insert("Charges".into(), v(0)?.into());
            }
            _ => {}
        }
    }
    // PoE1: sem propriedade "Flask" — basta ter recuperação/cargas.
    if out.is_empty() {
        return None;
    }
    if !out.contains_key("kind") {
        let charm = item["typeLine"].as_str().is_some_and(|t| t.contains("Charm"));
        out.insert("kind".into(), if charm { "charm" } else { "flask" }.into());
    }
    Some(JsonValue::Object(out))
}

fn weapon_props(item: &JsonValue) -> Option<JsonValue> {
    let mut out = serde_json::Map::new();
    for p in item["properties"].as_array()? {
        let vals = p["values"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        let range = |v: &JsonValue| {
            let n = numbers(v.get(0)?.as_str()?);
            Some(serde_json::json!([n.first()?, n.get(1).or(n.first())?]))
        };
        let first = || {
            vals.first()
                .and_then(|v| numbers(v.get(0)?.as_str()?).first().copied())
        };
        if p["name"].as_str() == Some("Reload Time") {
            if let Some(n) = first() {
                out.insert("ReloadTime".into(), n.into());
            }
        }
        match p["type"].as_i64() {
            Some(9) => {
                if let Some(r) = vals.first().and_then(range) {
                    out.insert("Physical".into(), r);
                }
            }
            Some(10) => {
                for v in vals {
                    let t = match v.get(1).and_then(|t| t.as_i64()) {
                        Some(4) => "Fire",
                        Some(5) => "Cold",
                        Some(6) => "Lightning",
                        _ => continue,
                    };
                    if let Some(r) = range(v) {
                        out.insert(t.into(), r);
                    }
                }
            }
            Some(11) => {
                if let Some(r) = vals.first().and_then(range) {
                    out.insert("Chaos".into(), r);
                }
            }
            Some(12) => {
                if let Some(n) = first() {
                    out.insert("CritChance".into(), n.into());
                }
            }
            Some(13) => {
                if let Some(n) = first() {
                    out.insert("AttackRate".into(), n.into());
                }
            }
            Some(15) => {
                if let Some(n) = first() {
                    out.insert("BlockChance".into(), n.into());
                }
            }
            _ => {}
        }
    }
    (!out.is_empty()).then(|| JsonValue::Object(out))
}

pub(crate) fn socket_kind(s: &JsonValue) -> &'static str {
    if s["frameTypeId"]
        .as_str()
        .map(|f| f.eq_ignore_ascii_case("gem"))
        .unwrap_or(false)
        || s["frameType"].as_i64() == Some(4)
    {
        if s["support"].as_bool().unwrap_or(false) {
            "support"
        } else {
            "gem"
        }
    } else if s["abyssJewel"].as_bool().unwrap_or(false)
        || s["typeLine"].as_str().is_some_and(|t| t.contains("Jewel"))
    {
        "jewel"
    } else if s["typeLine"]
        .as_str()
        .is_some_and(|t| t.contains("Soul Core") || t.contains("Talisman"))
    {
        "soul_core"
    } else if s["typeLine"].as_str().is_some_and(|t| t.contains("Rune")) {
        "rune"
    } else {
        "other"
    }
}

struct Writer<'a> {
    conn: &'a Connection,
    game: &'a str,
    character: &'a str,
    ix: &'a GameIndex,
    report: LinkReport,
    // Tipo da arma principal / secundária (weapon set I; II se o I não tem
    // arma), "Unarmed" se nada — pros ataques por omissão.
    hands: (String, String),
}

impl Writer<'_> {
    fn lines(
        &mut self,
        owner_type: &str,
        owner_id: &str,
        active: bool,
        lines: &[Line],
    ) -> Result<(), String> {
        for (i, l) in lines.iter().enumerate() {
            let active = active && l.link_kind.as_deref() != Some("combined");
            self.conn
                .execute(
                    r#"INSERT INTO character_mod_lines
                       (game, character, owner_type, owner_id, line_index, kind, text, template, "values", stat_status, flags, link_kind, link_ref, link_detail, active)
                       VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15)"#,
                    params![
                        self.game,
                        self.character,
                        owner_type,
                        owner_id,
                        i as i64,
                        l.kind,
                        l.text,
                        l.template,
                        serde_json::to_string(&l.values).unwrap(),
                        l.stat_status,
                        (l.flags.as_object().is_some_and(|o| !o.is_empty())).then(|| l.flags.to_string()),
                        l.link_kind,
                        l.link_ref,
                        l.link_detail,
                        active as i64
                    ],
                )
                .map_err(|e| e.to_string())?;
            if active {
                self.report.lines += 1;
                if l.stat_status.is_some() {
                    self.report.lines_with_stat += 1;
                } else if self.report.unlinked.len() < 200 {
                    self.report
                        .unlinked
                        .push(format!("{owner_type} {owner_id}: {}", l.text));
                }
                if owner_type == "item" {
                    self.report.item_lines += 1;
                    if l.link_kind.is_some() {
                        self.report.lines_with_mod += 1;
                    }
                }
            }
        }
        Ok(())
    }

    fn item(
        &mut self,
        item: &JsonValue,
        container: &str,
        parent: Option<(&str, i64)>,
        active: bool,
    ) -> Result<(), String> {
        let Some(id) = item["id"].as_str() else {
            return Ok(());
        };
        let rarity = rarity_of(item);
        let base = item["baseType"]
            .as_str()
            .or_else(|| item["typeLine"].as_str())
            .unwrap_or_default();
        let name = item["name"].as_str().filter(|s| !s.is_empty());
        let unique = (rarity == "unique" || rarity == "relic")
            && name.is_some_and(|n| self.ix.uniques.contains_key(n));
        self.conn
            .execute(
                r#"INSERT INTO character_items
                   (game, character, item_id, container, slot, x, y, parent_item_id, socket_index, rarity, name, base_type, ilvl,
                    quality, corrupted, base_known, unique_known, armour, evasion, energy_shield, ward, spirit, weapon, flask, data)
                   VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23,?24,?25)"#,
                params![
                    self.game,
                    self.character,
                    id,
                    container,
                    item["inventoryId"].as_str(),
                    item["x"].as_i64(),
                    item["y"].as_i64(),
                    parent.map(|p| p.0),
                    parent.map(|p| p.1),
                    rarity,
                    name,
                    base,
                    item["ilvl"].as_i64(),
                    prop_number(item, "Quality"),
                    item["corrupted"].as_bool().unwrap_or(false) as i64,
                    self.ix.base_tags.contains_key(base) as i64,
                    unique as i64,
                    // Defesas finais do item como a GGG as mostra (já com
                    // qualidade e mods locais) — a Calculator soma estas e
                    // ignora os mods locais de defesa do item.
                    prop_number(item, "Armour"),
                    prop_number(item, "Evasion Rating"),
                    prop_number(item, "Energy Shield"),
                    prop_number(item, "Ward"),
                    prop_number(item, "Spirit"),
                    weapon_props(item).map(|w| w.to_string()),
                    flask_props(item).map(|w| w.to_string()),
                    item.to_string(),
                ],
            )
            .map_err(|e| e.to_string())?;
        if rarity != "gem" {
            self.report.items += 1;
        }
        let lines = link_item(self.ix, item);
        // Gems descrevem a skill (não dão stats à personagem); runes/soul
        // cores já aparecem somados nos `runeMods` do item pai.
        let kind = parent.map(|_| socket_kind(item));
        let counts =
            active && rarity != "gem" && !matches!(kind, Some("rune" | "soul_core" | "other"));
        self.lines("item", id, counts, &lines)?;

        // Sockets: grupo de links vem de `sockets[socket].group`.
        let sockets = item["sockets"].as_array().cloned().unwrap_or_default();
        for (i, s) in item["socketedItems"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
        {
            let socket = s["socket"].as_i64().unwrap_or(i as i64);
            let group = sockets
                .get(socket as usize)
                .and_then(|x| x["group"].as_i64());
            let kind = socket_kind(s);
            self.conn
                .execute(
                    "INSERT INTO character_socketed (game, character, host_item_id, socket_index, socket_group, kind, item_id, name) VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
                    params![self.game, self.character, id, socket, group, kind, s["id"].as_str(), s["typeLine"].as_str()],
                )
                .map_err(|e| e.to_string())?;
            self.item(s, container, Some((id, socket)), active)?;
        }
        Ok(())
    }

    // ImportTab.lua (PoB2): Mace Strike / Spear Stab têm uma gem por
    // combinação de armas; escolhe-se em CharacterMeleeSkills pela arma
    // principal × secundária. Requisito de arma da própria skill ganha à
    // arma equipada (Facebreaker: "Mace Strike" de 1H sem maça).
    fn melee_variant(&self, name: &str, gem: &JsonValue) -> Option<String> {
        let required: Vec<String> = gem["weaponRequirements"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|r| r["values"].as_array().cloned().unwrap_or_default())
            .filter_map(|v| v.get(0)?.as_str().map(|s| s.trim_matches(['[', ']']).to_string()))
            .collect();
        let (mut main, mut off) = self.hands.clone();
        if let [req] = required.as_slice() {
            if *req != main && self.ix.melee.keys().any(|(m, _)| m == req) {
                main = req.clone();
            }
        }
        if !self.ix.melee.contains_key(&(main.clone(), off.clone())) {
            off = "Unarmed".into();
        }
        self.ix
            .melee
            .get(&(main, off))?
            .iter()
            .filter_map(|gid| self.ix.gem_by_game_id.get(gid))
            .find(|(_, n)| n == name)
            .map(|(e, _)| e.clone())
    }

    fn skill(
        &mut self,
        group: i64,
        position: i64,
        gem: &JsonValue,
        host: Option<&str>,
        source: &str,
    ) -> Result<(), String> {
        let name = gem["typeLine"]
            .as_str()
            .or_else(|| gem["baseType"].as_str())
            .unwrap_or_default();
        let base = gem["baseType"].as_str().unwrap_or(name);
        let melee = self.melee_variant(name, gem);
        let effect = melee
            .as_ref()
            .or_else(|| self.ix.gems.get(name))
            .or_else(|| self.ix.gems.get(base))
            .or_else(|| {
                // "Vaal X" / "X Support" / "X of Y" variam entre a API e o PoB.
                self.ix
                    .gems
                    .get(name.trim_end_matches(" Support"))
                    .or_else(|| self.ix.gems.get(&format!("{name} Support")))
            });
        self.report.skills += 1;
        if effect.is_none() {
            self.report.skills_unknown += 1;
        }
        self.conn
            .execute(
                r#"INSERT INTO character_skills (game, character, group_index, position, item_id, host_item_id, source, name, granted_effect_id, support, level, quality)
                   VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)"#,
                params![
                    self.game,
                    self.character,
                    group,
                    position,
                    gem["id"].as_str(),
                    host,
                    source,
                    name,
                    effect,
                    gem["support"].as_bool().unwrap_or(false) as i64,
                    prop_number(gem, "Level"),
                    prop_number(gem, "Quality"),
                ],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    // Skill concedida/triggered por um mod do item (sem gem socketed): o
    // `granted_effect_id` vem do markup do mod. item_id = None (não é gem).
    fn grant_skill(
        &mut self,
        group: i64,
        position: i64,
        effect_id: &str,
        name: &str,
        level: i64,
        host: Option<&str>,
        source: &str,
    ) -> Result<(), String> {
        self.report.skills += 1;
        self.conn
            .execute(
                r#"INSERT INTO character_skills (game, character, group_index, position, item_id, host_item_id, source, name, granted_effect_id, support, level, quality)
                   VALUES (?1,?2,?3,?4,NULL,?5,?6,?7,?8,0,?9,0)"#,
                params![
                    self.game,
                    self.character,
                    group,
                    position,
                    host,
                    source,
                    name,
                    effect_id,
                    level,
                ],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    fn passive(
        &mut self,
        node: i64,
        kind: &str,
        weapon_set: Option<i64>,
        mastery: Option<i64>,
    ) -> Result<(), String> {
        let node = if kind == "cluster" { node } else { self.ix.tree_id(node) };
        let known = self.ix.tree_nodes.is_empty()
            || kind == "cluster"
            || self.ix.tree_nodes.contains(&node);
        self.conn
            .execute(
                r#"INSERT INTO character_passives (game, character, node_id, kind, weapon_set, mastery_effect, known)
                   VALUES (?1,?2,?3,?4,?5,?6,?7)
                   ON CONFLICT(game, character, node_id) DO UPDATE SET
                       weapon_set = COALESCE(excluded.weapon_set, weapon_set),
                       mastery_effect = COALESCE(excluded.mastery_effect, mastery_effect)"#,
                params![self.game, self.character, node, kind, weapon_set, mastery, known as i64],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }
}

fn as_i64(v: &JsonValue) -> Option<i64> {
    v.as_i64()
        .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
}

pub fn clear(conn: &Connection, game: &str, character: &str) -> Result<(), String> {
    for t in [
        "character_items",
        "character_socketed",
        "character_skills",
        "character_passives",
        "character_mod_lines",
        "character_choices",
        "character_link_status",
    ] {
        conn.execute(
            &format!("DELETE FROM {t} WHERE game = ?1 AND character = ?2"),
            (game, character),
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(())
}

// Reconstrói as tabelas da personagem a partir do JSON cru. `overrides` =
// nodes convertidos por Timeless Jewels (calculados por timeless.rs).
// Corre dentro duma transação do chamador.
pub fn link_character(
    conn: &Connection,
    ix: &GameIndex,
    game: &str,
    data: &JsonValue,
    timeless: Option<&crate::timeless::TimelessResult>,
    source: &str,
) -> Result<LinkReport, String> {
    let character = data["name"].as_str().ok_or("character without a name")?;
    clear(conn, game, character)?;
    // Armas equipadas → tipo (PoB: Shield com tag buckler = "Buckler").
    let hands = {
        let eq = data["equipment"].as_array().cloned().unwrap_or_default();
        let kind = |slot: &str| -> Option<String> {
            let it = eq.iter().find(|i| i["inventoryId"] == slot)?;
            let base = it["baseType"].as_str()?;
            let t = ix.base_type.get(base)?;
            let buckler = ix.base_tags.get(base).is_some_and(|t| t.iter().any(|x| x == "buckler"));
            Some(if buckler { "Buckler".into() } else { t.clone() })
        };
        let (m1, o1) = (kind("Weapon"), kind("Offhand"));
        let (main, off) = if m1.is_none() && kind("Weapon2").is_some() {
            (kind("Weapon2"), kind("Offhand2"))
        } else {
            (m1, o1)
        };
        let main = main.unwrap_or_else(|| "Unarmed".into());
        // Arma de 2 mãos ocupa as duas (o PoB põe "Unarmed" na secundária).
        let off = off.filter(|o| o != "Shield" && o != "Quiver" && o != "Focus").unwrap_or_else(|| "Unarmed".into());
        (main, off)
    };
    let mut w = Writer {
        conn,
        game,
        character,
        ix,
        report: LinkReport {
            tree_version: ix.tree_version.clone(),
            ..Default::default()
        },
        hands,
    };

    for it in data["equipment"].as_array().into_iter().flatten() {
        w.item(it, "equipment", None, true)?;
    }
    for it in data["jewels"].as_array().into_iter().flatten() {
        w.item(it, "jewels", None, true)?;
    }
    // PoE1 3.30: items "Viscera" (Wickerman: VisceraHead/Arm/Body/Leg) vêm
    // à parte na API; estão equipados e os mods (implícitos) contam como os
    // do equipamento — o PoB põe-nos nos slots Head/Arm/Body/Leg.
    for it in data["wickerman"].as_array().into_iter().flatten() {
        w.item(it, "equipment", None, true)?;
    }

    // Skills. PoE2: `skills` — host = 1 grupo; só `support=true` nos
    // socketedItems são supports desse grupo. Activas aninhadas (meta-gems:
    // Spellslinger / Blasphemy / Cast on Dodge) viram grupo próprio com os
    // *seus* socketedItems. PoE1: gems nos items, um grupo por socket-group
    // (o read-model parte multi-activas; o calc aplica supports a cada active).
    let mut group = 0;
    if let Some(skills) = data["skills"].as_array() {
        for s in skills {
            w.item(s, "skills", None, false)?;
            let src = s["inventoryId"].as_str().unwrap_or("skills");
            w.skill(group, 0, s, None, src)?;
            let mut pos = 1i64;
            let mut nested_actives: Vec<&JsonValue> = Vec::new();
            for nested in s["socketedItems"].as_array().into_iter().flatten() {
                if nested["support"].as_bool().unwrap_or(false) {
                    w.skill(group, pos, nested, s["id"].as_str(), "skills")?;
                    pos += 1;
                } else {
                    // Active socketada (ex. Despair em Spellslinger) — não é support.
                    nested_actives.push(nested);
                }
            }
            group += 1;
            for active in nested_actives {
                w.skill(group, 0, active, s["id"].as_str(), "skills")?;
                let mut npos = 1i64;
                for nested2 in active["socketedItems"].as_array().into_iter().flatten() {
                    w.skill(group, npos, nested2, active["id"].as_str(), "skills")?;
                    npos += 1;
                }
                group += 1;
            }
        }
    }
    for it in data["equipment"].as_array().into_iter().flatten() {
        let sockets = it["sockets"].as_array().cloned().unwrap_or_default();
        let mut groups: Vec<(i64, Vec<&JsonValue>)> = vec![];
        for (i, s) in it["socketedItems"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
        {
            if !matches!(socket_kind(s), "gem" | "support") {
                continue;
            }
            let socket = s["socket"].as_i64().unwrap_or(i as i64);
            let g = sockets
                .get(socket as usize)
                .and_then(|x| x["group"].as_i64())
                .unwrap_or(socket);
            match groups.iter_mut().find(|(k, _)| *k == g) {
                Some((_, v)) => v.push(s),
                None => groups.push((g, vec![s])),
            }
        }
        let slot = it["inventoryId"].as_str().unwrap_or("");
        let gid = it["id"].as_str();
        // Só PoE1: no PoE2 as skills concedidas/triggered por item já vêm no
        // array `skills` da API; scanear os mods aqui duplicá-las-ia. No PoE1
        // (gems dentro dos items) não há outro sítio que as capte.
        let granted = if game == "poe1" {
            item_granted_skills(it)
        } else {
            vec![]
        };
        let has_active = it["socketedItems"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|s| socket_kind(s) == "gem");
        // Item só com supports + skill concedida (ex. escudo com "Trigger Level
        // X Shield Shatter when you Block"): a skill concedida é o ativo do
        // grupo e TODAS as supports do item suportam-na (CalcSetup.lua
        // `supportLists[slotName]`, links irrelevantes p/ skills de item). Sem
        // isto ficavam supports órfãs e a skill nunca aparecia na Build tab.
        if !granted.is_empty() && !has_active {
            let supports: Vec<&JsonValue> =
                groups.iter().flat_map(|(_, v)| v.iter().copied()).collect();
            for (effect_id, name, level, _triggered) in &granted {
                w.grant_skill(group, 0, effect_id, name, *level, gid, slot)?;
                for (pos, sup) in supports.iter().enumerate() {
                    w.skill(group, pos as i64 + 1, sup, gid, slot)?;
                }
                group += 1;
            }
            continue;
        }
        for (_, gems) in groups {
            for (pos, gem) in gems.iter().enumerate() {
                w.skill(group, pos as i64, gem, gid, slot)?;
            }
            group += 1;
        }
        // Skill concedida num item que também tem gem ativa socketed: grupo
        // próprio (as supports do slot ficam com a gem socketed).
        for (effect_id, name, level, _triggered) in &granted {
            w.grant_skill(group, 0, effect_id, name, *level, gid, slot)?;
            group += 1;
        }
    }

    // Passives.
    let p = &data["passives"];
    for n in p["hashes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(as_i64)
    {
        // Export do PoB: nodes de cluster já vêm com ids gerados (bit 16).
        let kind = if n >= crate::cluster_jewels::CLUSTER_ID_BASE { "cluster" } else { "tree" };
        w.passive(n, kind, None, None)?;
    }
    // GGG: `hashes_ex` usa ids próprios do subgraph (colidem com a árvore,
    // ex. 89) → traduzidos p/ os ids gerados à PoB.
    let hashes_ex: Vec<i64> = p["hashes_ex"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(as_i64)
        .collect();
    for n in crate::cluster_jewels::translate_hashes_ex(ix.cluster.as_deref(), data, &hashes_ex) {
        w.passive(n, "cluster", None, None)?;
    }
    // PoE2: nodes por weapon set ({"set1": [...], "set2": [...]}).
    if let Some(spec) = p["specialisations"].as_object() {
        for (k, list) in spec {
            let set = numbers(k).first().map(|n| *n as i64);
            for n in list.as_array().into_iter().flatten().filter_map(as_i64) {
                w.passive(n, "tree", set, None)?;
            }
        }
    }
    if let Some(m) = p["mastery_effects"].as_object() {
        for (node, effect) in m {
            if let (Ok(node), Some(effect)) = (node.parse::<i64>(), as_i64(effect)) {
                w.passive(node, "tree", None, Some(effect))?;
            }
        }
    }
    // Overrides da GGG (PoE2: atributo escolhido nos nodes +5) e Timeless.
    let mut overridden: HashMap<i64, (String, Vec<String>)> = HashMap::new();
    if let Some(o) = p["skill_overrides"].as_object() {
        for (node, v) in o {
            if let Ok(node) = node.parse::<i64>() {
                let stats = v["stats"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|s| s.as_str().map(str::to_string))
                    .collect();
                overridden.insert(ix.tree_id(node), ("ggg".into(), stats));
            }
        }
    }
    if let Some(t) = timeless {
        for (node, o) in &t.overrides {
            overridden
                .entry(*node)
                .or_insert_with(|| ("timeless".into(), o.stats.clone()));
        }
    }
    let mut allocated: HashSet<i64> = conn
        .prepare("SELECT node_id FROM character_passives WHERE game = ?1 AND character = ?2")
        .and_then(|mut s| s.query_map((game, character), |r| r.get(0))?.collect())
        .map_err(|e| e.to_string())?;
    // Anoints "Allocates X" (CalcSetup.lua `GrantedPassive`): o node conta
    // como alocado (stats, raio de jewels); a linha do item fica inativa.
    let anoints: Vec<(String, String)> = conn
        .prepare("SELECT owner_id, text FROM character_mod_lines WHERE game = ?1 AND character = ?2 AND owner_type = 'item' AND active = 1 AND text LIKE 'Allocates %'")
        .and_then(|mut s| s.query_map((game, character), |r| Ok((r.get(0)?, r.get(1)?)))?.collect())
        .map_err(|e| e.to_string())?;
    for (item, text) in anoints {
        let name = text.trim_start_matches("Allocates ").trim();
        // Anoints são notables (há nodes pequenos com o mesmo nome).
        let mut found: Vec<i64> = ix.node_stats.iter().filter(|(_, (n, _))| n.eq_ignore_ascii_case(name)).map(|(id, _)| *id).collect();
        found.sort_by_key(|id| (ix.node_geo.get(id).map(|g| g.2.as_str()) != Some("notable"), *id));
        let Some(&node) = found.first() else {
            continue;
        };
        if allocated.insert(node) {
            conn.execute(
                "INSERT OR IGNORE INTO character_passives (game, character, node_id, kind) VALUES (?1, ?2, ?3, 'anoint')",
                params![game, character, node],
            )
            .map_err(|e| e.to_string())?;
        }
        conn.execute(
            "UPDATE character_mod_lines SET active = 0 WHERE game = ?1 AND character = ?2 AND owner_type = 'item' AND owner_id = ?3 AND text = ?4",
            params![game, character, item, text],
        )
        .map_err(|e| e.to_string())?;
    }
    // Linhas de cada node alocado: override > stats do node na árvore (+ a
    // mastery escolhida no PoE1); nodes de cluster vêm do subgraph da jewel
    // no próprio JSON da GGG.
    let mut cluster: HashMap<i64, Vec<String>> = HashMap::new();
    // Efeito dos small passives das clusters ("Added Small Passive Skills
    // have X% increased Effect") → `flags.node_effect` como as Time-Lost.
    let mut cluster_effect: HashMap<i64, f64> = HashMap::new();
    if let Some(cd) = ix.cluster.as_deref() {
        let graph = crate::cluster_jewels::build_subgraphs(cd, data, None);
        for n in &graph.nodes {
            if let Some(e) = n.inc_effect {
                cluster_effect.insert(n.id, e);
            }
        }
        cluster = crate::cluster_jewels::character_cluster_stats(cd, data);
    }
    for jd in p["jewel_data"]
        .as_object()
        .into_iter()
        .flat_map(|o| o.values())
    {
        if ix.cluster.is_some() {
            break; // já gerado acima (ids à PoB)
        }
        for (id, n) in jd["subgraph"]["nodes"].as_object().into_iter().flatten() {
            if let Ok(id) = id.parse::<i64>() {
                cluster.insert(
                    id,
                    n["stats"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|s| s.as_str().map(str::to_string))
                        .collect(),
                );
            }
        }
    }
    let masteries: HashMap<i64, i64> = p["mastery_effects"]
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(k, v)| Some((ix.tree_id(k.parse().ok()?), as_i64(v)?)))
        .collect();
    // Classe base ("Druid2" → "Druid") pros nodes que mudam com a classe.
    let base_class = data["class"]
        .as_str()
        .unwrap_or_default()
        .trim_end_matches(|c: char| c.is_ascii_digit())
        .to_string();
    let mut nodes: Vec<i64> = allocated.iter().copied().collect();
    nodes.sort();
    for node in nodes {
        let (kind, stats): (&str, Vec<String>) = if let Some((src, stats)) = overridden.get(&node) {
            conn.execute("UPDATE character_passives SET override_source = ?3 WHERE game = ?1 AND character = ?2 AND node_id = ?4", params![game, character, src, node])
                .map_err(|e| e.to_string())?;
            ("passive", stats.clone())
        } else if let Some(effect) = masteries.get(&node) {
            (
                "mastery",
                ix.mastery
                    .get(&(node, *effect))
                    .cloned()
                    .unwrap_or_default(),
            )
        } else if let Some(stats) = cluster.get(&node) {
            ("passive", stats.clone())
        } else if let Some(stats) = ix.class_option.get(&(node, base_class.clone())) {
            ("passive", stats.clone())
        } else {
            (
                "passive",
                ix.node_stats
                    .get(&node)
                    .map(|n| n.1.clone())
                    .unwrap_or_default(),
            )
        };
        let mut lines: Vec<Line> = stats
            .iter()
            .flat_map(|s| make_line(ix, kind, s, json!({})))
            .collect();
        combine_lines(ix, &mut lines);
        w.lines("node", &node.to_string(), true, &lines)?;
    }
    // Jewels de raio (Time-Lost...): "Small/Notable Passive Skills in Radius
    // also grant X" → a linha X uma vez por node alocado no raio (como o
    // PoB, Data.lua jewel funcs; "small" = nodes Normal — sem os de atributo
    // do PoE2: o PoB conta-os, o jogo não (confirmado pelo user 2026-10-21,
    // mana regen da SparthaSetsuna). Dono "radius" + id da jewel; a linha original fica
    // inativa (já está expandida).
    static GRANT: OnceLock<Regex> = OnceLock::new();
    let grant_re = GRANT.get_or_init(|| {
        Regex::new(r"(?i)^(?:(Small|Notable) )?Passive Skills in Radius also grant:? (.+)$").unwrap()
    });
    // "X% increased Effect of Small/Notable Passive Skills in Radius"
    // (Time-Lost; ModParser jewel func + CalcSetup `buildModListForNode`):
    // nodes Normal não-atributo / Notable no raio, não-ascendancy → somado
    // por node em `flags.node_effect` (a Calculator escala os mods).
    static EFFECT: OnceLock<Regex> = OnceLock::new();
    let effect_re = EFFECT.get_or_init(|| {
        Regex::new(r"(?i)^(\d+)% increased Effect of (Small|Notable) Passive Skills in Radius$").unwrap()
    });
    let mut node_effect: HashMap<i64, f64> = cluster_effect
        .iter()
        .filter(|(n, _)| allocated.contains(n))
        .map(|(n, e)| (*n, *e))
        .collect();
    // CalcSetup `buildModListForNode`: cada node só recebe da PRIMEIRA
    // Time-Lost/Timeless que o cobre (`break`), pela ordem dos sockets
    // (ItemsTab: id do node do socket, crescente).
    let mut jewels: Vec<&JsonValue> = data["jewels"].as_array().into_iter().flatten().collect();
    jewels.sort_by_key(|j| j["x"].as_i64().and_then(|x| ix.jewel_slots.get(x as usize).copied()).unwrap_or(i64::MAX));
    let mut claimed: HashSet<i64> = HashSet::new();
    // Nodes dum weapon set (PoE2 `specialisations`): as linhas de raio deles
    // ficam com dono "<jewel>@set<N>" (a Calculator só as conta nesse set).
    let node_set: HashMap<i64, i64> = p["specialisations"]
        .as_object()
        .into_iter()
        .flatten()
        .flat_map(|(k, list)| {
            let set = numbers(k).first().map(|n| *n as i64).unwrap_or(0);
            list.as_array().into_iter().flatten().filter_map(as_i64).map(move |n| (ix.tree_id(n), set))
        })
        .collect();
    for j in jewels {
        let (Some(x), Some(id)) = (j["x"].as_i64(), j["id"].as_str()) else {
            continue;
        };
        let time_lost = j["baseType"].as_str().or(j["typeLine"].as_str()).is_some_and(|b| b.contains("Time-Lost") || b.contains("Timeless"));
        let jd = &p["jewel_data"][x.to_string()];
        let Some(radius) = jd["radius"].as_f64() else {
            continue;
        };
        let rmin = jd["radiusMin"].as_f64().unwrap_or(0.);
        let Some(&(sx, sy, _, _)) = ix.jewel_slots.get(x as usize).and_then(|s| ix.node_geo.get(s)) else {
            continue;
        };
        let mut grants: Vec<(Option<String>, String)> = vec![];
        let mut effects: Vec<(bool, f64)> = vec![];
        for k in ["implicitMods", "explicitMods", "craftedMods", "enchantMods", "fracturedMods", "desecratedMods"] {
            for m in j[k].as_array().into_iter().flatten() {
                let t = m.as_str().or_else(|| m["description"].as_str()).unwrap_or_default();
                for l in clean(t).lines() {
                    if let Some(c) = grant_re.captures(l.trim()) {
                        grants.push((c.get(1).map(|k| k.as_str().to_lowercase()), c[2].to_string()));
                    }
                    if let Some(c) = effect_re.captures(l.trim()) {
                        effects.push((c[2].eq_ignore_ascii_case("small"), c[1].parse().unwrap_or(0.)));
                    }
                }
            }
        }
        // Nodes no raio que esta jewel apanha (Time-Lost: os ainda livres).
        let mine: HashSet<i64> = allocated
            .iter()
            .copied()
            .filter(|node| {
                ix.node_geo.get(node).is_some_and(|(nx, ny, ty, asc)| {
                    let d = (nx - sx).hypot(ny - sy);
                    !*asc && d <= radius && d > rmin && (ty == "normal" || ty == "notable")
                })
            })
            .filter(|node| !time_lost || !claimed.contains(node))
            .collect();
        if time_lost && (!effects.is_empty() || !grants.is_empty()) {
            claimed.extend(mine.iter().copied());
        }
        if !effects.is_empty() {
            for &node in &mine {
                let Some((_, _, ty, _)) = ix.node_geo.get(&node) else { continue };
                for &(small, e) in &effects {
                    if (small && ty == "normal") || (!small && ty == "notable") {
                        *node_effect.entry(node).or_default() += e;
                    }
                }
            }
            conn.execute(
                "UPDATE character_mod_lines SET active = 0 WHERE game = ?1 AND character = ?2 AND owner_type = 'item' AND owner_id = ?3 AND text LIKE '%increased Effect of % Passive Skills in Radius'",
                params![game, character, id],
            )
            .map_err(|e| e.to_string())?;
        }
        if grants.is_empty() {
            continue;
        }
        let mut in_radius: Vec<i64> = mine.into_iter().collect();
        in_radius.sort();
        let mut by_set: BTreeMap<i64, Vec<Line>> = BTreeMap::new();
        for node in in_radius {
            let Some((_, _, ty, _)) = ix.node_geo.get(&node) else {
                continue;
            };
            let small = ty == "normal";
            let lines = by_set.entry(node_set.get(&node).copied().unwrap_or(0)).or_default();
            for (kind, text) in &grants {
                let ok = match kind.as_deref() {
                    Some("small") => small,
                    Some("notable") => ty == "notable",
                    _ => true,
                };
                if ok {
                    lines.extend(make_line(ix, "radius", text, json!({})));
                }
            }
        }
        for (set, lines) in &by_set {
            let owner = if *set > 0 { format!("{id}@set{set}") } else { id.to_string() };
            w.lines("radius", &owner, true, lines)?;
        }
        conn.execute(
            "UPDATE character_mod_lines SET active = 0 WHERE game = ?1 AND character = ?2 AND owner_type = 'item' AND owner_id = ?3 AND text LIKE '%Passive Skills in Radius also grant%'",
            params![game, character, id],
        )
        .map_err(|e| e.to_string())?;
    }

    // Mods de raio que dão linhas à personagem (`radius_transform`: Unnatural
    // Instinct «Grants all bonuses of Unallocated Small…», «X per N Attr on
    // (Un)Allocated Passives in Radius»). Dono "radius" + "<jewel>@radius"; as
    // linhas originais do item ficam inativas (já estão expandidas).
    if let Some(t) = timeless {
        for ex in &t.radius_extra {
            if ex.item_id.is_empty() {
                continue;
            }
            let lines: Vec<Line> = ex.lines.iter().flat_map(|s| make_line(ix, "radius", s, json!({}))).collect();
            w.lines("radius", &format!("{}@radius", ex.item_id), true, &lines)?;
            conn.execute(
                "UPDATE character_mod_lines SET active = 0 WHERE game = ?1 AND character = ?2 AND owner_type = 'item' AND owner_id = ?3 AND (text LIKE 'Grants all bonuses of Unallocated Small Passive Skills in Radius%' OR text LIKE '% per % on %Allocated Passives in Radius')",
                params![game, character, ex.item_id],
            )
            .map_err(|e| e.to_string())?;
        }
    }

    for (node, e) in node_effect {
        conn.execute(
            "UPDATE character_mod_lines SET flags = json_set(COALESCE(flags, '{}'), '$.node_effect', ?4) WHERE game = ?1 AND character = ?2 AND owner_type = 'node' AND owner_id = ?3",
            params![game, character, node.to_string(), e],
        )
        .map_err(|e| e.to_string())?;
    }

    // Node com socket de jewel que aumenta o efeito da jewel encaixada nele
    // («N% increased Effect of bonuses gained from Socketed Jewel»; texto
    // antigo «… Effect of the Socketed Jewel»). CalcSetup `SocketedJewelEffect`:
    // os mods da jewel DESSE socket escalam por 1 + ΣN/100 →
    // `flags.jewel_effect` nas linhas do item (a Calculator escala); a linha
    // do node fica inativa (já está aplicada).
    for j in data["jewels"].as_array().into_iter().flatten() {
        let (Some(x), Some(id)) = (j["x"].as_i64(), j["id"].as_str()) else {
            continue;
        };
        let Some(&socket) = ix.jewel_slots.get(x as usize) else { continue };
        if !allocated.contains(&socket) {
            continue;
        }
        let node_lines: Vec<(i64, String)> = conn
            .prepare("SELECT line_index, text FROM character_mod_lines WHERE game = ?1 AND character = ?2 AND owner_type = 'node' AND owner_id = ?3 AND active = 1")
            .and_then(|mut s| s.query_map(params![game, character, socket.to_string()], |r| Ok((r.get(0)?, r.get(1)?)))?.collect())
            .map_err(|e| e.to_string())?;
        let mut inc = 0.;
        for (idx, text) in node_lines {
            let Some(e) = socketed_jewel_effect(&text) else { continue };
            inc += e;
            conn.execute(
                "UPDATE character_mod_lines SET active = 0 WHERE game = ?1 AND character = ?2 AND owner_type = 'node' AND owner_id = ?3 AND line_index = ?4",
                params![game, character, socket.to_string(), idx],
            )
            .map_err(|e| e.to_string())?;
        }
        if inc != 0. {
            conn.execute(
                "UPDATE character_mod_lines SET flags = json_set(COALESCE(flags, '{}'), '$.jewel_effect', ?4) WHERE game = ?1 AND character = ?2 AND owner_type = 'item' AND owner_id = ?3",
                params![game, character, id, inc],
            )
            .map_err(|e| e.to_string())?;
        }
    }

    // Quest stats (PoE2).
    let quest: Vec<Line> = p["quest_stats"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|s| s.as_str())
        .flat_map(|s| make_line(ix, "quest", s, json!({})))
        .collect();
    if !quest.is_empty() {
        w.lines("quest", "", true, &quest)?;
    }

    let (count, unknown): (i64, i64) = conn
        .query_row("SELECT COUNT(*), COALESCE(SUM(known = 0), 0) FROM character_passives WHERE game = ?1 AND character = ?2", (game, character), |r| Ok((r.get(0)?, r.get(1)?)))
        .map_err(|e| e.to_string())?;
    w.report.passives = count as usize;
    w.report.passives_unknown = unknown as usize;

    // PoE1: bandit / pantheon.
    for k in ["bandit_choice", "pantheon_major", "pantheon_minor"] {
        if let Some(v) = p[k].as_str() {
            conn.execute(
                "INSERT INTO character_choices (game, character, kind, value) VALUES (?1,?2,?3,?4)",
                params![game, character, k, v],
            )
            .map_err(|e| e.to_string())?;
        }
    }

    let report = w.report;
    conn.execute(
        "INSERT INTO character_link_status (game, character, linked_at, source, tree_version, report) VALUES (?1,?2,datetime('now'),?3,?4,?5)",
        params![game, character, source, ix.tree_version, serde_json::to_string(&report).unwrap()],
    )
    .map_err(|e| e.to_string())?;
    Ok(report)
}

#[derive(Debug, Serialize)]
pub struct LinkStatus {
    pub linked_at: String,
    pub source: String,
    pub report: JsonValue,
}

pub fn link_status(
    conn: &Connection,
    game: &str,
    character: &str,
) -> Result<Option<LinkStatus>, String> {
    use rusqlite::OptionalExtension;
    conn.query_row("SELECT linked_at, source, report FROM character_link_status WHERE game = ?1 AND character = ?2", (game, character), |r| {
        Ok(LinkStatus { linked_at: r.get(0)?, source: r.get(1)?, report: serde_json::from_str(&r.get::<_, String>(2)?).unwrap_or(JsonValue::Null) })
    })
    .optional()
    .map_err(|e| e.to_string())
}

/// «N% increased Effect of bonuses gained from Socketed Jewel» (árvore 0_5)
/// ou «N% increased Effect of the Socketed Jewel» (texto antigo) → N.
fn socketed_jewel_effect(text: &str) -> Option<f64> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(r"(?i)^(\d+(?:\.\d+)?)% increased Effect of (?:bonuses gained from )?(?:the )?Socketed Jewels?$").unwrap()
    });
    re.captures(text.trim()).and_then(|c| c[1].parse().ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn socketed_jewel_effect_text() {
        assert_eq!(socketed_jewel_effect("100% increased Effect of bonuses gained from Socketed Jewel"), Some(100.));
        assert_eq!(socketed_jewel_effect("50% increased Effect of the Socketed Jewel"), Some(50.));
        // Outros "Effect of" não são o efeito da jewel encaixada.
        assert_eq!(socketed_jewel_effect("15% increased Effect of Small Passive Skills in Radius"), None);
        assert_eq!(socketed_jewel_effect("Can Socket a non-Unique Basic Jewel into the Phylactery"), None);
    }

    #[test]
    fn granted_skills_from_item_mods() {
        // Forma objeto (como a API GGG devolve aqui) + markup com id::nível.
        let shield = json!({
            "explicitMods": [
                {"description": "Trigger Level 20 [ShieldShatter::20|Shield Shatter] when you Block"},
                {"description": "+92 to maximum Life"},
            ]
        });
        assert_eq!(
            item_granted_skills(&shield),
            vec![("ShieldShatter".to_string(), "Shield Shatter".to_string(), 20, true)]
        );
        // Forma string + "Grants Level" (não triggered).
        let amulet = json!({ "implicitMods": ["Grants Level 15 [Clarity|Clarity] Skill"] });
        assert_eq!(
            item_granted_skills(&amulet),
            vec![("Clarity".to_string(), "Clarity".to_string(), 15, false)]
        );
        // Falsos positivos: "Level" sem grant/trigger não conta.
        let plain = json!({ "explicitMods": [
            "+1 to Level of all [Fire|Fire] Spell Skill Gems",
            "Socketed Gems are Supported by Level 20 [Faster Casting|Faster Casting]",
        ] });
        assert!(item_granted_skills(&plain).is_empty());
    }

    #[test]
    fn templates_match_admin() {
        assert_eq!(
            template("Adds (3-4) to (5-8) Cold damage to Attacks"),
            "Adds # to # Cold damage to Attacks"
        );
        assert_eq!(
            template("Regenerate 36.5 Life\nper second"),
            "Regenerate # Life per second"
        );
        assert_eq!(
            clean(
                "72% increased [Armour|Armour], [Evasion|Evasion] and [EnergyShield|Energy Shield]"
            ),
            "72% increased Armour, Evasion and Energy Shield"
        );
        assert_eq!(clean("+100 to [Spirit]"), "+100 to Spirit");
        assert_eq!(ranges("Adds 1 to (2-3) Cold"), vec![(1., 1.), (2., 3.)]);
        assert_eq!(ranges("(-10--5)% reduced"), vec![(5., 10.)]);
        assert!(fits(&[36.5], &[(32.1, 48.)], 1.));
        assert!(fits(&[20.], &[(8., 10.)], 2.));
        assert!(!fits(&[20.], &[(8., 10.)], 1.));
    }

    // Índice mínimo construído à mão: tier certo pelo range, híbrido só se
    // as duas linhas estão no item, magic pelo nome do afixo, unique pelo
    // nome, rune somada.
    // Mace Strike: maça 2H sozinha → variante 2H; duas maças → dupla;
    // requisito "[Two Hand Mace]" da skill ganha à arma equipada.
    #[test]
    fn mace_strike_variant_by_weapons() {
        let mut ix = GameIndex::default();
        for (gid, e) in [("D1H", "Melee1HMacePlayer"), ("D2H", "Melee2HMacePlayer"), ("DMM", "MeleeMaceMacePlayer")] {
            ix.gem_by_game_id.insert(gid.into(), (e.into(), "Mace Strike".into()));
        }
        for (m, o, g) in [
            ("One Hand Mace", "Unarmed", "D1H"),
            ("One Hand Mace", "One Hand Mace", "DMM"),
            ("Two Hand Mace", "Unarmed", "D2H"),
            ("Two Hand Mace", "One Hand Mace", "DMM"),
        ] {
            ix.melee.insert((m.into(), o.into()), vec![g.into()]);
        }
        let conn = Connection::open_in_memory().unwrap();
        let w = |main: &str, off: &str| Writer {
            conn: &conn,
            game: "poe2",
            character: "x",
            ix: &ix,
            report: LinkReport::default(),
            hands: (main.into(), off.into()),
        };
        let gem = serde_json::json!({});
        assert_eq!(w("Two Hand Mace", "Unarmed").melee_variant("Mace Strike", &gem).as_deref(), Some("Melee2HMacePlayer"));
        assert_eq!(w("One Hand Mace", "Unarmed").melee_variant("Mace Strike", &gem).as_deref(), Some("Melee1HMacePlayer"));
        assert_eq!(w("One Hand Mace", "One Hand Mace").melee_variant("Mace Strike", &gem).as_deref(), Some("MeleeMaceMacePlayer"));
        // Secundária sem entrada (escudo já virou Unarmed; foco etc.) → Unarmed.
        assert_eq!(w("One Hand Mace", "Sceptre").melee_variant("Mace Strike", &gem).as_deref(), Some("Melee1HMacePlayer"));
        let req = serde_json::json!({ "weaponRequirements": [{ "values": [["[Two Hand Mace]", 0]] }] });
        assert_eq!(w("One Hand Mace", "Unarmed").melee_variant("Mace Strike", &req).as_deref(), Some("Melee2HMacePlayer"));
        assert_eq!(w("Bow", "Unarmed").melee_variant("Mace Strike", &gem), None);
    }

    fn mini_index() -> GameIndex {
        let mut ix = GameIndex::default();
        for t in [
            "+# to maximum Life",
            "#% increased Armour",
            "+# to Armour",
            "#% increased Armour, Evasion and Energy Shield",
            "+#% to Fire Resistance",
        ] {
            ix.stat_templates.insert(t.into(), "ok".into());
        }
        let mk = |ix: &mut GameIndex,
                  kind: &'static str,
                  r: &str,
                  affix: Option<&str>,
                  level: i64,
                  weights: Vec<(&str, f64)>,
                  lines: &[&str]| {
            let d = ix.add_def(ModDef {
                kind,
                reference: r.into(),
                source: if kind == "mod" {
                    "Item".into()
                } else {
                    "Unique".into()
                },
                mod_type: None,
                affix: affix.map(str::to_string),
                level,
                weights: weights
                    .into_iter()
                    .map(|(t, w)| (t.to_string(), w))
                    .collect(),
                lines: vec![],
            });
            for (i, l) in lines.iter().enumerate() {
                ix.add_line(d, i as i64, l, false, false);
            }
            d
        };
        mk(
            &mut ix,
            "mod",
            "Item/Life1",
            Some("Hale"),
            1,
            vec![("gloves", 1.), ("default", 0.)],
            &["+(10-19) to maximum Life"],
        );
        mk(
            &mut ix,
            "mod",
            "Item/Life2",
            Some("Healthy"),
            10,
            vec![("gloves", 1.), ("default", 0.)],
            &["+(20-29) to maximum Life"],
        );
        mk(
            &mut ix,
            "mod",
            "Item/LifeRing",
            Some("Hale"),
            1,
            vec![("ring", 1.), ("default", 0.)],
            &["+(10-19) to maximum Life"],
        );
        mk(
            &mut ix,
            "mod",
            "Item/Hybrid",
            None,
            1,
            vec![("gloves", 1.)],
            &["+(10-15) to Armour", "+(10-19) to maximum Life"],
        );
        mk(
            &mut ix,
            "mod",
            "Item/Fire1",
            Some("of the Whelpling"),
            1,
            vec![("gloves", 1.)],
            &["+(6-10)% to Fire Resistance"],
        );
        let u = mk(
            &mut ix,
            "unique",
            "Grip|Iron Gloves",
            None,
            0,
            vec![],
            &["+(50-60) to maximum Life", "(30-40)% increased Armour"],
        );
        ix.uniques.insert("Grip".into(), vec![u]);
        let r = ix.add_def(ModDef {
            kind: "rune",
            reference: "Iron Rune/armour".into(),
            source: "Rune".into(),
            mod_type: None,
            affix: None,
            level: 0,
            weights: vec![],
            lines: vec![],
        });
        ix.add_line(
            r,
            0,
            "(12-14)% increased Armour, Evasion and Energy Shield",
            false,
            false,
        );
        ix.base_tags.insert(
            "Iron Gloves".into(),
            vec!["gloves".into(), "armour".into(), "default".into()],
        );
        ix
    }

    #[test]
    fn links_tiers_hybrids_magic_unique_and_runes() {
        let ix = mini_index();
        let rare = json!({
            "rarity": "Rare", "name": "Doom Grip", "baseType": "Iron Gloves", "ilvl": 80,
            "explicitMods": [{"description": "+25 to maximum Life"}, {"description": "+8% to [Fire|Fire] Resistance"}, {"description": "+99 to Armour"}]
        });
        let l = link_item(&ix, &rare);
        assert_eq!(l[0].link_ref.as_deref(), Some("Item/Life2"));
        assert_eq!(l[1].link_ref.as_deref(), Some("Item/Fire1"));
        assert_eq!(l[1].stat_status.as_deref(), Some("ok"));
        // Fora de todos os ranges: stat line sim, mod não.
        assert!(l[2].link_ref.is_none() && l[2].stat_status.is_some());

        // Híbrido: as duas linhas presentes.
        let hybrid = json!({"rarity": "Rare", "name": "X", "baseType": "Iron Gloves", "explicitMods": [{"description": "+12 to Armour"}, {"description": "+15 to maximum Life"}]});
        let l = link_item(&ix, &hybrid);
        assert_eq!(l[0].link_ref.as_deref(), Some("Item/Hybrid"));
        assert_eq!(l[1].link_ref.as_deref(), Some("Item/Hybrid"));

        // Magic: o afixo no nome desempata; base de luvas tira o do anel.
        let magic = json!({"rarity": "Magic", "name": "Hale Iron Gloves", "baseType": "Iron Gloves", "explicitMods": [{"description": "+15 to maximum Life"}]});
        assert_eq!(
            link_item(&ix, &magic)[0].link_ref.as_deref(),
            Some("Item/Life1")
        );

        let unique = json!({"rarity": "Unique", "name": "Grip", "baseType": "Iron Gloves", "explicitMods": [{"description": "+55 to maximum Life"}, {"description": "45% increased Armour"}]});
        let l = link_item(&ix, &unique);
        assert_eq!(l[0].link_ref.as_deref(), Some("Grip|Iron Gloves"));
        assert!(l[1]
            .link_detail
            .as_deref()
            .unwrap()
            .contains("out_of_range"));

        let runed = json!({
            "rarity": "Rare", "name": "Y", "baseType": "Iron Gloves",
            "runeMods": ["26% increased [Armour|Armour], [Evasion|Evasion] and [EnergyShield|Energy Shield]"],
            "socketedItems": [{"typeLine": "Iron Rune", "frameTypeId": "Currency"}, {"typeLine": "Iron Rune", "frameTypeId": "Currency"}]
        });
        let l = link_item(&ix, &runed);
        assert_eq!(l[0].link_kind.as_deref(), Some("rune"));
        assert!(l[0].link_detail.as_deref().unwrap().contains("stacked"));
    }

    // Cada bucket de mods da API dá o seu `kind`; crafted/desecrated em
    // `explicitMods` chegam como flags (PoE1/PoE2) e não se perdem.
    #[test]
    fn link_item_keeps_mod_kinds_and_flags() {
        let ix = GameIndex::default();
        let item = json!({
            "rarity": "Rare", "name": "Z", "baseType": "Iron Gloves",
            "enchantMods": ["+1 to Level of Socketed Gems"],
            "implicitMods": ["+10 to Strength"],
            "fracturedMods": ["+30 to maximum Life"],
            "craftedMods": ["+15% to Fire Resistance"],
            "desecratedMods": ["+12 to Dexterity"],
            "explicitMods": [
                {"description": "+20 to Intelligence"},
                {"description": "+9% to Cold Resistance", "flags": {"crafted": true}},
                {"description": "+11% to Chaos Resistance", "flags": {"desecrated": true}}
            ],
            "runeMods": ["+12% to Lightning Resistance", "[ShamanOnlyMods|Bonded]: +20 to maximum Mana"]
        });
        let l = link_item(&ix, &item);
        let kind = |t: &str| l.iter().find(|x| x.text.contains(t)).map(|x| x.kind.clone()).unwrap();
        assert_eq!(kind("Level of Socketed"), "enchant");
        assert_eq!(kind("Strength"), "implicit");
        assert_eq!(kind("maximum Life"), "fractured");
        assert_eq!(kind("Fire Resistance"), "crafted");
        assert_eq!(kind("Dexterity"), "desecrated");
        assert_eq!(kind("Intelligence"), "explicit");
        assert_eq!(kind("Lightning Resistance"), "rune");
        assert_eq!(kind("maximum Mana"), "bonded");
        let flag = |t: &str, f: &str| l.iter().find(|x| x.text.contains(t)).unwrap().flags[f] == json!(true);
        assert!(flag("Cold Resistance", "crafted"));
        assert!(flag("Chaos Resistance", "desecrated"));
    }

    // Liga as personagens reais do user contra uma BD tipo Admin com stat
    // lines: `LINK_TEST_DB=~/.cache/ep-pack/stat-test.db
    // LINK_TEST_CHARS=<exilepanel.db> cargo test real_characters -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn real_characters() {
        let game_db = Connection::open(std::env::var("LINK_TEST_DB").unwrap()).unwrap();
        let chars = Connection::open(std::env::var("LINK_TEST_CHARS").unwrap()).unwrap();
        let out = Connection::open_in_memory().unwrap();
        crate::db::migrate(&out).unwrap();
        let mut stmt = chars
            .prepare("SELECT game, name, data FROM characters ORDER BY game, name")
            .unwrap();
        let rows: Vec<(String, String, String)> = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        let mut indexes: HashMap<String, GameIndex> = HashMap::new();
        for (game, name, data) in rows {
            let ix = indexes.entry(game.clone()).or_insert_with(|| {
                let v = crate::gamedata::pick_version(&game_db, &game, false)
                    .ok()
                    .map(|v| v.0);
                GameIndex::load(&game_db, &game, v).unwrap()
            });
            let data: JsonValue = serde_json::from_str(&data).unwrap();
            let r = link_character(&out, ix, &game, &data, None, "test").unwrap();
            println!(
                "{game} {name}: items {} | linhas {} stat {} ({:.0}%) mod {} ({:.0}%) | skills {} (?{}) | passives {} (?{})",
                r.items,
                r.lines,
                r.lines_with_stat,
                100. * r.lines_with_stat as f64 / r.lines.max(1) as f64,
                r.lines_with_mod,
                100. * r.lines_with_mod as f64 / r.item_lines.max(1) as f64,
                r.skills,
                r.skills_unknown,
                r.passives,
                r.passives_unknown
            );
            for u in r.unlinked.iter().take(8) {
                println!("    sem stat: {u}");
            }
        }
        let mut stmt = out
            .prepare(
                "SELECT l.game, l.kind || ' ' || COALESCE(i.rarity, '') || ' ' || COALESCE(i.base_type, '') || ' ' || COALESCE(i.name, ''), l.text
                 FROM character_mod_lines l JOIN character_items i ON i.game = l.game AND i.character = l.character AND i.item_id = l.owner_id
                 WHERE l.owner_type = 'item' AND l.active = 1 AND l.stat_status IS NOT NULL AND l.link_kind IS NULL ORDER BY l.game DESC LIMIT 80",
            )
            .unwrap();
        for r in stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })
            .unwrap()
        {
            let (g, k, t) = r.unwrap();
            println!("  sem mod: {g} {k}: {t}");
        }
    }

    fn empty_ix() -> GameIndex {
        GameIndex::default()
    }

    fn link_skills_db(game: &str, data: JsonValue) -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        crate::db::migrate(&conn).unwrap();
        let name = data["name"].as_str().unwrap();
        conn.execute(
            "INSERT INTO characters (game,name,class,level,data) VALUES (?1,?2,'X',90,'{}')",
            params![game, name],
        )
        .unwrap();
        link_character(&conn, &empty_ix(), game, &data, None, "test").unwrap();
        conn
    }

    fn skill_rows(conn: &Connection, game: &str, character: &str) -> Vec<(i64, i64, String, bool)> {
        let mut st = conn
            .prepare(
                "SELECT group_index, position, name, support FROM character_skills \
                 WHERE game=?1 AND character=?2 ORDER BY group_index, position",
            )
            .unwrap();
        st.query_map(params![game, character], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get::<_, i64>(3)? != 0,
            ))
        })
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap()
    }

    /// PoE1 forma ChillieBlock: 4 sockets no mesmo group → 1 group_index na BD;
    /// `build_view::gems` parte em 3 cards com Enlighten em cada.
    #[test]
    fn poe1_linked_gems_split_in_build_view() {
        let data = json!({
            "name": "ChillieBlock",
            "equipment": [{
                "id": "boots1",
                "inventoryId": "Boots",
                "baseType": "Wyrmscale Boots",
                "rarity": "Rare",
                "sockets": [
                    {"group": 0}, {"group": 0}, {"group": 0}, {"group": 0}
                ],
                "socketedItems": [
                    {"id":"e","typeLine":"Enlighten Support","support":true,"socket":0,"frameType":4},
                    {"id":"p","typeLine":"Petrified Blood","support":false,"socket":1,"frameType":4},
                    {"id":"v","typeLine":"Vaal Haste","support":false,"socket":2,"frameType":4},
                    {"id":"h","typeLine":"Herald of Agony","support":false,"socket":3,"frameType":4}
                ]
            }],
            "jewels": [],
            "passives": { "hashes": [] }
        });
        let conn = link_skills_db("poe1", data);
        let rows = skill_rows(&conn, "poe1", "ChillieBlock");
        assert_eq!(rows.len(), 4);
        assert!(rows.iter().all(|r| r.0 == 0), "mesmo group_index na BD");
        let view = crate::build_view::gems(&conn, "poe1", "ChillieBlock").unwrap();
        assert_eq!(view.len(), 3);
        for card in &view {
            let supports: Vec<_> = card.supports().map(|s| s.name.as_str()).collect();
            assert_eq!(supports, ["Enlighten Support"]);
            assert_eq!(card.gems.iter().filter(|g| !g.support).count(), 1);
        }
        let mains: Vec<_> = view.iter().map(|c| c.main().unwrap().name.as_str()).collect();
        assert_eq!(mains, ["Petrified Blood", "Vaal Haste", "Herald of Agony"]);
    }

    /// PoE2 forma Spellslinger: activas aninhadas → grupos próprios; só supports
    /// no grupo do host.
    #[test]
    fn poe2_spellslinger_nested_actives_own_groups() {
        let data = json!({
            "name": "GemBorn",
            "equipment": [],
            "jewels": [],
            "passives": { "hashes": [] },
            "skills": [{
                "id": "ss",
                "typeLine": "Spellslinger",
                "support": false,
                "inventoryId": "skills",
                "sockets": [
                    {"group": 0}, {"group": 1}, {"group": 2}, {"group": 3}
                ],
                "socketedItems": [
                    {"id":"d","typeLine":"Despair","support":false,"socket":0,"gemSockets":["W","W"],"socketedItems":[]},
                    {"id":"r","typeLine":"Ritualistic Curse","support":true,"socket":1},
                    {"id":"e","typeLine":"Efficiency II","support":true,"socket":2},
                    {"id":"f","typeLine":"Flame Wall","support":false,"socket":3,"gemSockets":["W","W"],"socketedItems":[]}
                ]
            }]
        });
        let conn = link_skills_db("poe2", data);
        let rows = skill_rows(&conn, "poe2", "GemBorn");
        // Spellslinger+2 supports | Despair | Flame Wall
        assert_eq!(rows.len(), 5);
        let by_group = |g: i64| -> Vec<&str> {
            rows.iter()
                .filter(|r| r.0 == g)
                .map(|r| r.2.as_str())
                .collect()
        };
        let host_g = rows.iter().find(|r| r.2 == "Spellslinger").unwrap().0;
        assert_eq!(
            by_group(host_g),
            ["Spellslinger", "Ritualistic Curse", "Efficiency II"]
        );
        assert!(rows.iter().any(|r| r.2 == "Despair" && !r.3 && r.0 != host_g));
        assert!(rows.iter().any(|r| r.2 == "Flame Wall" && !r.3 && r.0 != host_g));
        let view = crate::build_view::gems(&conn, "poe2", "GemBorn").unwrap();
        assert_eq!(view.len(), 3);
        let ss = view.iter().find(|c| c.main().unwrap().name == "Spellslinger").unwrap();
        let supports: Vec<_> = ss.supports().map(|s| s.name.as_str()).collect();
        assert_eq!(supports, ["Ritualistic Curse", "Efficiency II"]);
        assert!(!ss.gems.iter().any(|g| g.name == "Despair" || g.name == "Flame Wall"));
        assert!(view.iter().any(|c| c.main().unwrap().name == "Despair"));
        assert!(view.iter().any(|c| c.main().unwrap().name == "Flame Wall"));
    }
}
