//! Editor de itens do ecrã Items.
//!
//! Lê um item da personagem (rascunho) para um [`ItemDraft`] em memória — mods
//! agrupados por afixo, com o intervalo do tier quando o mod é conhecido na
//! gamedata —, deixa trocar o mod (só entre os mods que a base pode ter),
//! mudar o roll dentro do intervalo, corromper com um implicit de corrupção
//! válido, e grava o resultado como um item NOVO no pool (`save_copy`): o item
//! de origem nunca é alterado. Os sockets de runas (PoE2) mudam no próprio
//! item, como a qualidade.

use std::collections::HashMap;
use std::sync::OnceLock;

use regex::Regex;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::Value as J;

use crate::account::character_link::{clean, numbers, template};

pub const PREFIX: &str = "Prefix";
pub const SUFFIX: &str = "Suffix";
pub const CORRUPTED: &str = "Corrupted";

/// Mods que partilham grupo com os tiers normais mas não saem na base por
/// crafting/drop (essências, uniques, …).
const JUNK_MOD_ID: [&str; 6] = ["Unique", "Jewel", "Graft", "Essence", "Synthesis", "Fractured"];

/// Mesmo regex dos templates (`character_link::number_re`): um intervalo
/// `(a-b)` conta como UM número.
fn number_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\((-?\d+(?:\.\d+)?)-(-?\d+(?:\.\d+)?)\)|\d+(?:\.\d+)?").unwrap())
}

/// Intervalo de cada número da descrição da gamedata ("+(10-19) to …"). Um
/// número fixo dá `(v, v)`.
pub fn description_ranges(desc: &str) -> Vec<(f64, f64)> {
    number_re()
        .captures_iter(desc)
        .filter_map(|c| match (c.get(1), c.get(2)) {
            (Some(a), Some(b)) => {
                let a: f64 = a.as_str().parse().ok()?;
                let b: f64 = b.as_str().parse().ok()?;
                Some((a.min(b), a.max(b)))
            }
            _ => {
                let v: f64 = c.get(0)?.as_str().parse().ok()?;
                Some((v, v))
            }
        })
        .collect()
}

/// Casas decimais usadas nos intervalos da descrição (0 = inteiros).
pub fn description_decimals(desc: &str) -> usize {
    number_re()
        .find_iter(desc)
        .flat_map(|m| m.as_str().split(['(', ')', '-']).map(str::to_string).collect::<Vec<_>>())
        .filter_map(|n| n.split_once('.').map(|(_, d)| d.len()))
        .max()
        .unwrap_or(0)
}

fn fmt_num(v: f64, decimals: usize) -> String {
    if decimals == 0 || (v - v.round()).abs() < 1e-9 {
        format!("{}", v.round() as i64)
    } else {
        let s = format!("{v:.decimals$}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

/// Texto do mod com os valores escolhidos no lugar dos intervalos.
pub fn fill_description(desc: &str, values: &[f64]) -> String {
    let decimals = description_decimals(desc);
    let mut out = String::with_capacity(desc.len());
    let mut last = 0;
    for (i, m) in number_re().find_iter(desc).enumerate() {
        out.push_str(&desc[last..m.start()]);
        if m.as_str().starts_with('(') {
            match values.get(i) {
                Some(v) => out.push_str(&fmt_num(*v, decimals)),
                None => out.push_str(m.as_str()),
            }
        } else {
            out.push_str(m.as_str());
        }
        last = m.end();
    }
    out.push_str(&desc[last..]);
    clean(&out)
}

/// Uma linha de stat dum mod da gamedata.
#[derive(Clone, Debug, PartialEq)]
pub struct ChoiceLine {
    pub description: String,
    pub ranges: Vec<(f64, f64)>,
}

/// Um mod que a base pode ter (um tier).
#[derive(Clone, Debug, PartialEq)]
pub struct ModChoice {
    /// `"{source}/{mod_id}"` — o mesmo formato do `link_ref` do import.
    pub key: String,
    /// `Prefix` / `Suffix` / `Corrupted`.
    pub affix: String,
    /// Nome do afixo ("Prime", "of the Kaleidoscope").
    pub name: Option<String>,
    pub group: Option<String>,
    pub level: i64,
    /// 1 = o melhor tier do grupo.
    pub tier: usize,
    pub lines: Vec<ChoiceLine>,
}

impl ModChoice {
    /// Descrição de todas as linhas, com os intervalos ("+(80-89) to maximum Life").
    pub fn label(&self) -> String {
        self.lines.iter().map(|l| l.description.as_str()).collect::<Vec<_>>().join(" / ")
    }

    /// Valores por omissão de cada linha: o máximo do intervalo.
    fn default_values(&self) -> Vec<Vec<f64>> {
        self.lines.iter().map(|l| l.ranges.iter().map(|r| r.1).collect()).collect()
    }
}

/// Uma linha de mod no editor.
#[derive(Clone, Debug, PartialEq)]
pub struct EditLine {
    pub text: String,
    pub template: String,
    /// Valores com sinal (iguais aos da descrição da gamedata).
    pub values: Vec<f64>,
    /// Intervalo de cada valor (vazio = roll desconhecido, não editável).
    pub ranges: Vec<(f64, f64)>,
    /// Descrição da gamedata com os intervalos (quando o mod é conhecido).
    pub description: Option<String>,
    pub active: bool,
    /// Colunas que se copiam tal e qual quando a linha não muda.
    pub stat_status: Option<String>,
    pub flags: Option<String>,
}

impl EditLine {
    fn from_choice(line: &ChoiceLine, values: Vec<f64>) -> Self {
        let text = fill_description(&line.description, &values);
        EditLine {
            template: template(&text),
            text,
            values,
            ranges: line.ranges.clone(),
            description: Some(line.description.clone()),
            active: true,
            stat_status: None,
            flags: None,
        }
    }

    /// Roll editável (há intervalo conhecido com pelo menos um valor variável).
    pub fn rollable(&self) -> bool {
        self.description.is_some() && self.ranges.iter().any(|(a, b)| b > a)
    }

    /// Passo do roll (1, 0.1, 0.01…) conforme as casas da descrição.
    pub fn step(&self) -> f64 {
        let d = self.description.as_deref().map(description_decimals).unwrap_or(0);
        10f64.powi(-(d as i32))
    }
}

/// Um afixo (uma ou mais linhas do mesmo mod).
#[derive(Clone, Debug, PartialEq)]
pub struct EditAffix {
    /// `kind` das linhas (implicit, explicit, enchant, rune, crafted…).
    pub kind: String,
    /// `Prefix` / `Suffix` / `Corrupted` quando se sabe.
    pub affix: Option<String>,
    /// Mod da gamedata (`Source/mod_id`).
    pub mod_key: Option<String>,
    pub tier: Option<usize>,
    pub link_kind: Option<String>,
    /// `link_ref` original (runa, base, unique…), copiado se o afixo não mudar.
    pub link_ref: Option<String>,
    pub link_detail: Option<String>,
    pub lines: Vec<EditLine>,
    /// Mudou neste editor (grava `link_*` novos).
    pub changed: bool,
}

impl EditAffix {
    /// Pode trocar de mod (explícitos com prefixo/sufixo conhecido ou por adivinhar).
    pub fn changeable(&self) -> bool {
        self.kind == "explicit" || self.affix.as_deref() == Some(CORRUPTED)
    }
}

/// Item em edição.
#[derive(Clone, Debug, PartialEq)]
pub struct ItemDraft {
    pub game: String,
    pub item_id: String,
    pub name: String,
    pub base_type: String,
    pub rarity: String,
    pub corrupted: bool,
    pub affixes: Vec<EditAffix>,
}

impl ItemDraft {
    /// Troca o mod do afixo `idx` (as linhas passam às do mod novo, roll no máximo).
    pub fn set_mod(&mut self, idx: usize, choice: &ModChoice) {
        let Some(a) = self.affixes.get_mut(idx) else {
            return;
        };
        a.lines = choice
            .lines
            .iter()
            .zip(choice.default_values())
            .map(|(l, v)| EditLine::from_choice(l, v))
            .collect();
        a.affix = Some(choice.affix.clone());
        a.mod_key = Some(choice.key.clone());
        a.tier = Some(choice.tier);
        a.link_kind = Some("mod".into());
        a.link_ref = Some(choice.key.clone());
        a.link_detail = Some(link_detail(choice));
        a.changed = true;
    }

    /// Muda um valor do roll, preso ao intervalo do tier. Devolve o valor aplicado.
    pub fn set_value(&mut self, affix: usize, line: usize, slot: usize, v: f64) -> Option<f64> {
        let a = self.affixes.get_mut(affix)?;
        let l = a.lines.get_mut(line)?;
        let (lo, hi) = *l.ranges.get(slot)?;
        let desc = l.description.clone()?;
        let step = l.step();
        let v = ((v.clamp(lo, hi) / step).round() * step).clamp(lo, hi);
        if l.values.len() <= slot {
            l.values.resize(slot + 1, 0.0);
        }
        l.values[slot] = v;
        l.text = fill_description(&desc, &l.values);
        l.template = template(&l.text);
        a.changed = true;
        Some(v)
    }

    /// Corrompe o item e acrescenta (ou troca) o implicit de corrupção.
    pub fn corrupt_with(&mut self, choice: &ModChoice) {
        self.corrupted = true;
        let idx = match self.affixes.iter().position(|a| a.affix.as_deref() == Some(CORRUPTED)) {
            Some(i) => i,
            None => {
                // Implicits primeiro, como no jogo.
                let at = self.affixes.iter().take_while(|a| a.kind == "implicit" || a.kind == "enchant").count();
                self.affixes.insert(
                    at,
                    EditAffix {
                        kind: "implicit".into(),
                        affix: Some(CORRUPTED.into()),
                        mod_key: None,
                        tier: None,
                        link_kind: None,
                        link_ref: None,
                        link_detail: None,
                        lines: vec![],
                        changed: true,
                    },
                );
                at
            }
        };
        self.set_mod(idx, choice);
    }
}

fn link_detail(c: &ModChoice) -> String {
    serde_json::json!({
        "affix": c.name,
        "level": c.level,
        "type": c.affix,
        "line": 1,
    })
    .to_string()
}

/// Tags da base (`base_items.tags`).
pub fn base_tags(game_db: &Connection, game: &str, base: &str) -> Vec<String> {
    game_db
        .query_row(
            "SELECT tags FROM base_items WHERE game = ?1 AND name = ?2",
            params![game, base],
            |r| r.get::<_, Option<String>>(0),
        )
        .optional()
        .ok()
        .flatten()
        .flatten()
        .and_then(|t| serde_json::from_str::<Vec<String>>(&t).ok())
        .unwrap_or_default()
}

/// Peso do mod na base: a tag específica ganha à `default` (a ordem do PoB
/// perdeu-se na tabela — mesma regra da ligação dos mods).
fn weight_for(weights: &[(String, f64)], tags: &[String]) -> f64 {
    let specific = weights
        .iter()
        .filter(|(t, _)| t != "default" && tags.contains(t))
        .map(|(_, w)| *w)
        .fold(None, |a: Option<f64>, w| Some(a.map_or(w, |a| a.max(w))));
    specific
        .or_else(|| weights.iter().find(|(t, _)| t == "default").map(|(_, w)| *w))
        .unwrap_or(0.0)
}

fn sources(game: &str, affix: &str) -> &'static str {
    match (game, affix) {
        ("poe2", CORRUPTED) => "Corruption",
        (_, CORRUPTED) => "Corrupted",
        ("poe2", _) => "Item",
        _ => "Explicit",
    }
}

/// Mods que a base pode ter para o tipo de afixo (`Prefix`/`Suffix`/`Corrupted`),
/// com o tier de cada um no seu grupo. Ordenados por grupo e tier.
pub fn mod_choices(game_db: &Connection, game: &str, base: &str, affix: &str) -> Result<Vec<ModChoice>, String> {
    let tags = base_tags(game_db, game, base);
    let source = sources(game, affix);
    let mut st = game_db
        .prepare_cached(
            "SELECT id, mod_id, mod_type, affix, COALESCE(level, 0), mod_group FROM mods \
             WHERE game = ?1 AND source = ?2",
        )
        .map_err(|e| e.to_string())?;
    type Row = (i64, String, Option<String>, Option<String>, i64, Option<String>);
    let rows: Vec<Row> = st
        .query_map(params![game, source], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?))
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<_, _>>()
        .map_err(|e| e.to_string())?;
    let mut weights: HashMap<i64, Vec<(String, f64)>> = HashMap::new();
    let mut wst = game_db
        .prepare_cached(
            "SELECT w.mod_id, w.base_tag, COALESCE(w.weight, 0) FROM mod_weights w \
             JOIN mods m ON m.id = w.mod_id WHERE m.game = ?1 AND m.source = ?2",
        )
        .map_err(|e| e.to_string())?;
    for row in wst
        .query_map(params![game, source], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, f64>(2)?)))
        .map_err(|e| e.to_string())?
    {
        let (id, tag, w) = row.map_err(|e| e.to_string())?;
        weights.entry(id).or_default().push((tag, w));
    }
    let mut lst = game_db
        .prepare_cached("SELECT description FROM mod_stat_lines WHERE mod_id = ?1 ORDER BY line_index")
        .map_err(|e| e.to_string())?;

    let mut out: Vec<ModChoice> = vec![];
    for (id, mod_id, mod_type, name, level, group) in rows {
        let kind = if affix == CORRUPTED {
            CORRUPTED.to_string()
        } else {
            match mod_type.as_deref() {
                Some(t) if t == affix => t.to_string(),
                _ => continue,
            }
        };
        if affix != CORRUPTED && JUNK_MOD_ID.iter().any(|j| mod_id.contains(j)) {
            continue;
        }
        if weight_for(weights.get(&id).map(Vec::as_slice).unwrap_or(&[]), &tags) <= 0.0 {
            continue;
        }
        let lines: Vec<ChoiceLine> = lst
            .query_map(params![id], |r| r.get::<_, String>(0))
            .map_err(|e| e.to_string())?
            .filter_map(Result::ok)
            .map(|d| ChoiceLine { ranges: description_ranges(&d), description: d })
            .collect();
        if lines.is_empty() {
            continue;
        }
        out.push(ModChoice {
            key: format!("{source}/{mod_id}"),
            affix: kind,
            name,
            group,
            level,
            tier: 0,
            lines,
        });
    }
    // Tier = posição no grupo, do nível mais alto para o mais baixo.
    let mut by_group: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, c) in out.iter().enumerate() {
        let g = c.group.clone().unwrap_or_else(|| c.key.clone());
        by_group.entry(g).or_default().push(i);
    }
    for idxs in by_group.values_mut() {
        idxs.sort_by_key(|&i| std::cmp::Reverse(out[i].level));
        for (t, &i) in idxs.iter().enumerate() {
            out[i].tier = t + 1;
        }
    }
    out.sort_by(|a, b| {
        a.group
            .cmp(&b.group)
            .then(a.tier.cmp(&b.tier))
            .then(a.key.cmp(&b.key))
    });
    Ok(out)
}

/// Lê um mod da gamedata pelo `link_ref` do import (`Source/mod_id`).
fn choice_by_key(game_db: &Connection, game: &str, key: &str) -> Option<ModChoice> {
    let (source, mod_id) = key.split_once('/')?;
    let (id, mod_type, name, level, group): (i64, Option<String>, Option<String>, i64, Option<String>) = game_db
        .query_row(
            "SELECT id, mod_type, affix, COALESCE(level, 0), mod_group FROM mods \
             WHERE game = ?1 AND source = ?2 AND mod_id = ?3",
            params![game, source, mod_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .ok()?;
    let mut st = game_db
        .prepare_cached("SELECT description FROM mod_stat_lines WHERE mod_id = ?1 ORDER BY line_index")
        .ok()?;
    let lines: Vec<ChoiceLine> = st
        .query_map(params![id], |r| r.get::<_, String>(0))
        .ok()?
        .filter_map(Result::ok)
        .map(|d| ChoiceLine { ranges: description_ranges(&d), description: d })
        .collect();
    let affix = if source == "Corrupted" || source == "Corruption" {
        CORRUPTED.to_string()
    } else {
        mod_type.unwrap_or_default()
    };
    Some(ModChoice { key: key.to_string(), affix, name, group, level, tier: 0, lines })
}

/// Valores da linha do import (sem sinal) alinhados com o intervalo da
/// gamedata (que pode ser negativo).
fn signed_values(values: &[f64], ranges: &[(f64, f64)]) -> Vec<f64> {
    values
        .iter()
        .enumerate()
        .map(|(i, v)| match ranges.get(i) {
            Some((lo, hi)) if *hi <= 0.0 && *lo < 0.0 => -v.abs(),
            _ => *v,
        })
        .collect()
}

fn in_ranges(values: &[f64], ranges: &[(f64, f64)]) -> bool {
    values.len() == ranges.len()
        && values.iter().zip(ranges).all(|(v, (lo, hi))| *v >= lo - 1e-6 && *v <= hi + 1e-6)
}

/// Linha do import ligada à linha do mod da gamedata com o mesmo template.
fn attach(line: &mut EditLine, choice: &ModChoice) {
    if let Some(cl) = choice.lines.iter().find(|cl| template(&clean(&cl.description)) == line.template) {
        line.values = signed_values(&line.values, &cl.ranges);
        line.ranges = cl.ranges.clone();
        line.description = Some(cl.description.clone());
    }
}

struct RawLine {
    kind: String,
    text: String,
    template: String,
    values: Vec<f64>,
    stat_status: Option<String>,
    flags: Option<String>,
    link_kind: Option<String>,
    link_ref: Option<String>,
    link_detail: Option<String>,
    active: bool,
}

fn read_lines(conn: &Connection, game: &str, ch: &str, item_id: &str) -> Result<Vec<RawLine>, String> {
    let mut st = conn
        .prepare(
            "SELECT kind, text, template, \"values\", stat_status, flags, link_kind, link_ref, link_detail, active \
             FROM character_mod_lines WHERE game = ?1 AND character = ?2 AND owner_type = 'item' AND owner_id = ?3 \
             ORDER BY line_index",
        )
        .map_err(|e| e.to_string())?;
    let rows = st
        .query_map(params![game, ch, item_id], |r| {
            let values: String = r.get(3)?;
            Ok(RawLine {
                kind: r.get(0)?,
                text: r.get(1)?,
                template: r.get(2)?,
                values: serde_json::from_str(&values).unwrap_or_default(),
                stat_status: r.get(4)?,
                flags: r.get(5)?,
                link_kind: r.get(6)?,
                link_ref: r.get(7)?,
                link_detail: r.get(8)?,
                active: r.get::<_, i64>(9)? != 0,
            })
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    Ok(rows)
}

/// Carrega o item para edição. `game_db` dá os intervalos dos tiers; os
/// explícitos sem ligação ao mod tentam-se adivinhar pelos mods válidos da base.
pub fn load_draft(conn: &Connection, game_db: &Connection, game: &str, ch: &str, item_id: &str) -> Result<ItemDraft, String> {
    let (name, base_type, rarity, corrupted): (Option<String>, Option<String>, Option<String>, i64) = conn
        .query_row(
            "SELECT name, base_type, rarity, corrupted FROM character_items WHERE game = ?1 AND character = ?2 AND item_id = ?3",
            params![game, ch, item_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .map_err(|_| format!("item {item_id} not found"))?;
    let base_type = base_type.unwrap_or_default();
    let mut affixes: Vec<EditAffix> = vec![];
    for raw in read_lines(conn, game, ch, item_id)? {
        let line = EditLine {
            text: raw.text,
            template: raw.template,
            values: raw.values,
            ranges: vec![],
            description: None,
            active: raw.active,
            stat_status: raw.stat_status,
            flags: raw.flags,
        };
        // Linhas consecutivas do mesmo mod = um afixo.
        let same = raw.link_kind.as_deref() == Some("mod")
            && affixes.last().is_some_and(|a| {
                a.kind == raw.kind && a.link_kind.as_deref() == Some("mod") && a.link_ref == raw.link_ref
            });
        if same {
            affixes.last_mut().unwrap().lines.push(line);
            continue;
        }
        let is_mod = raw.link_kind.as_deref() == Some("mod");
        affixes.push(EditAffix {
            kind: raw.kind,
            affix: None,
            mod_key: if is_mod { raw.link_ref.clone() } else { None },
            tier: None,
            link_kind: raw.link_kind,
            link_ref: raw.link_ref,
            link_detail: raw.link_detail,
            lines: vec![line],
            changed: false,
        });
    }

    let mut guess: HashMap<&str, Vec<ModChoice>> = HashMap::new();
    for a in affixes.iter_mut() {
        if let Some(choice) = a.mod_key.as_deref().and_then(|k| choice_by_key(game_db, game, k)) {
            a.affix = Some(choice.affix.clone());
            for l in a.lines.iter_mut() {
                attach(l, &choice);
            }
            continue;
        }
        if a.kind != "explicit" || a.link_kind.is_some() || a.lines.len() != 1 {
            continue;
        }
        // Explícito sem ligação: procura o tier cujo template e intervalo batem.
        for affix in [PREFIX, SUFFIX] {
            let list = guess
                .entry(affix)
                .or_insert_with(|| mod_choices(game_db, game, &base_type, affix).unwrap_or_default());
            let line = &a.lines[0];
            let hit = list.iter().find(|c| {
                c.lines.len() == 1
                    && template(&clean(&c.lines[0].description)) == line.template
                    && in_ranges(&signed_values(&line.values, &c.lines[0].ranges), &c.lines[0].ranges)
            });
            if let Some(c) = hit {
                a.affix = Some(c.affix.clone());
                a.mod_key = Some(c.key.clone());
                a.tier = Some(c.tier);
                attach(&mut a.lines[0], c);
                break;
            }
        }
    }
    // Tier dos mods ligados pelo import.
    for affix in [PREFIX, SUFFIX, CORRUPTED] {
        if !affixes.iter().any(|a| a.tier.is_none() && a.affix.as_deref() == Some(affix)) {
            continue;
        }
        let list = guess
            .entry(affix)
            .or_insert_with(|| mod_choices(game_db, game, &base_type, affix).unwrap_or_default());
        for a in affixes.iter_mut().filter(|a| a.tier.is_none() && a.affix.as_deref() == Some(affix)) {
            a.tier = list.iter().find(|c| Some(&c.key) == a.mod_key.as_ref()).map(|c| c.tier);
        }
    }

    Ok(ItemDraft {
        game: game.to_string(),
        item_id: item_id.to_string(),
        name: name.filter(|n| !n.is_empty()).unwrap_or_else(|| base_type.clone()),
        base_type,
        rarity: rarity.unwrap_or_default(),
        corrupted: corrupted != 0,
        affixes,
    })
}

fn now_ms() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

/// Grava o rascunho como um item NOVO no pool da personagem (mesmo slot), com
/// o nome `"{nome}{suffix}"`. O item de origem fica intacto. Devolve o id novo.
pub fn save_copy(conn: &Connection, game: &str, ch: &str, draft: &ItemDraft, suffix: &str) -> Result<String, String> {
    let exists = |id: &str| -> bool {
        conn.query_row(
            "SELECT 1 FROM character_items WHERE game = ?1 AND character = ?2 AND item_id = ?3",
            params![game, ch, id],
            |_| Ok(()),
        )
        .is_ok()
    };
    let mut new_id = format!("edit:{}", now_ms());
    let mut n = 2;
    while exists(&new_id) {
        new_id = format!("edit:{}-{n}", now_ms());
        n += 1;
    }
    let new_name = format!("{}{suffix}", draft.name);

    conn.execute_batch("BEGIN IMMEDIATE").map_err(|e| e.to_string())?;
    let r = (|| -> Result<(), String> {
        // Linha do item: todas as colunas do schema copiadas, menos as que mudam.
        let cols = crate::build_edit::columns(conn, "character_items")?;
        let select = cols
            .iter()
            .map(|c| match c.as_str() {
                "item_id" => "?4".to_string(),
                "container" => "'pool'".to_string(),
                "name" => "?5".to_string(),
                "corrupted" => "?6".to_string(),
                "source" => "'user'".to_string(),
                "parent_item_id" | "socket_index" => "NULL".to_string(),
                other => format!("\"{other}\""),
            })
            .collect::<Vec<_>>()
            .join(", ");
        let col_list = cols.iter().map(|c| format!("\"{c}\"")).collect::<Vec<_>>().join(", ");
        conn.execute(
            &format!(
                "INSERT INTO character_items ({col_list}) SELECT {select} FROM character_items \
                 WHERE game = ?1 AND character = ?2 AND item_id = ?3"
            ),
            params![game, ch, draft.item_id, new_id, new_name, draft.corrupted as i64],
        )
        .map_err(|e| e.to_string())?;
        // JSON cru: nome e corrupted iguais aos da linha.
        let data: String = conn
            .query_row(
                "SELECT data FROM character_items WHERE game = ?1 AND character = ?2 AND item_id = ?3",
                params![game, ch, new_id],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())?;
        if let Ok(J::Object(mut obj)) = serde_json::from_str::<J>(&data) {
            obj.insert("name".into(), J::String(new_name.clone()));
            obj.insert("id".into(), J::String(new_id.clone()));
            if draft.corrupted {
                obj.insert("corrupted".into(), J::Bool(true));
            }
            conn.execute(
                "UPDATE character_items SET data = ?4 WHERE game = ?1 AND character = ?2 AND item_id = ?3",
                params![game, ch, new_id, J::Object(obj).to_string()],
            )
            .map_err(|e| e.to_string())?;
        }
        // Sockets (gems/runas encaixadas) acompanham a cópia.
        let scols = crate::build_edit::columns(conn, "character_socketed")?;
        if !scols.is_empty() {
            let sl = scols.iter().map(|c| format!("\"{c}\"")).collect::<Vec<_>>().join(", ");
            let ss = scols
                .iter()
                .map(|c| if c == "host_item_id" { "?4".to_string() } else { format!("\"{c}\"") })
                .collect::<Vec<_>>()
                .join(", ");
            conn.execute(
                &format!(
                    "INSERT INTO character_socketed ({sl}) SELECT {ss} FROM character_socketed \
                     WHERE game = ?1 AND character = ?2 AND host_item_id = ?3"
                ),
                params![game, ch, draft.item_id, new_id],
            )
            .map_err(|e| e.to_string())?;
        }
        // Linhas de mod do rascunho.
        let mut idx = 0i64;
        for a in &draft.affixes {
            for l in &a.lines {
                let values: Vec<f64> = numbers(&l.text);
                conn.execute(
                    "INSERT INTO character_mod_lines \
                       (game, character, owner_type, owner_id, line_index, kind, text, template, \"values\", stat_status, flags, link_kind, link_ref, link_detail, active) \
                     VALUES (?1, ?2, 'item', ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
                    params![
                        game,
                        ch,
                        new_id,
                        idx,
                        a.kind,
                        l.text,
                        l.template,
                        serde_json::to_string(&values).unwrap_or_else(|_| "[]".into()),
                        l.stat_status,
                        l.flags,
                        a.link_kind,
                        a.link_ref,
                        a.link_detail,
                        l.active as i64,
                    ],
                )
                .map_err(|e| e.to_string())?;
                idx += 1;
            }
        }
        Ok(())
    })();
    match r {
        Ok(()) => {
            conn.execute_batch("COMMIT").map_err(|e| e.to_string())?;
            Ok(new_id)
        }
        Err(e) => {
            let _ = conn.execute_batch("ROLLBACK");
            Err(e)
        }
    }
}

// ── Sockets de runas (PoE2) ────────────────────────────────────────────────

/// Sockets de runa dum item: quantos tem, o máximo da base e o que está em cada.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct SocketState {
    pub max: usize,
    /// Uma entrada por socket (None = vazio).
    pub runes: Vec<Option<String>>,
}

fn item_data(conn: &Connection, game: &str, ch: &str, item_id: &str) -> Result<(J, String), String> {
    let (data, base): (String, Option<String>) = conn
        .query_row(
            "SELECT data, base_type FROM character_items WHERE game = ?1 AND character = ?2 AND item_id = ?3",
            params![game, ch, item_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(|_| format!("item {item_id} not found"))?;
    let v: J = serde_json::from_str(&data).unwrap_or(J::Object(Default::default()));
    Ok((v, base.unwrap_or_default()))
}

fn is_rune_socket(s: &J) -> bool {
    s.get("type").and_then(J::as_str).map_or(true, |t| t != "gem")
}

fn is_rune_item(it: &J, rune_names: &[String]) -> bool {
    it.get("frameType").and_then(J::as_i64) == Some(5)
        || it
            .get("typeLine")
            .and_then(J::as_str)
            .is_some_and(|n| rune_names.iter().any(|r| r == n))
}

/// Runas/soul cores que encaixam na base (ordenadas por nome).
pub fn rune_choices(game_db: &Connection, game: &str, base: &str) -> Vec<String> {
    let slots = crate::gamedata::rune_slots(game_db, game, base);
    let mut out: Vec<String> = vec![];
    let Ok(mut st) = game_db.prepare_cached(
        "SELECT DISTINCT rune_name FROM mod_runes WHERE game = ?1 AND slot = ?2 ORDER BY rune_name",
    ) else {
        return out;
    };
    for slot in slots {
        if let Ok(rows) = st.query_map(params![game, slot], |r| r.get::<_, String>(0)) {
            for n in rows.flatten() {
                if !out.contains(&n) {
                    out.push(n);
                }
            }
        }
    }
    out.sort();
    out
}

/// Máximo de sockets da base (`base_items.socket_limit`).
pub fn socket_limit(game_db: &Connection, game: &str, base: &str) -> usize {
    game_db
        .query_row(
            "SELECT socket_limit FROM base_items WHERE game = ?1 AND name = ?2",
            params![game, base],
            |r| r.get::<_, Option<i64>>(0),
        )
        .ok()
        .flatten()
        .unwrap_or(0)
        .max(0) as usize
}

pub fn socket_state(conn: &Connection, game_db: &Connection, game: &str, ch: &str, item_id: &str) -> Result<SocketState, String> {
    let (data, base) = item_data(conn, game, ch, item_id)?;
    let names = rune_choices(game_db, game, &base);
    let count = data["sockets"].as_array().map_or(0, |a| a.iter().filter(|s| is_rune_socket(s)).count());
    let mut runes = vec![None; count];
    for it in data["socketedItems"].as_array().into_iter().flatten() {
        if !is_rune_item(it, &names) {
            continue;
        }
        let s = it["socket"].as_u64().unwrap_or(0) as usize;
        if s < count {
            runes[s] = it["typeLine"].as_str().map(str::to_string);
        }
    }
    let max = socket_limit(game_db, game, &base).max(count);
    Ok(SocketState { max, runes })
}

/// Reescreve `sockets`/`socketedItems` e as linhas de runa do item.
fn write_sockets(conn: &Connection, game_db: &Connection, game: &str, ch: &str, item_id: &str, state: &SocketState) -> Result<(), String> {
    let (mut data, base) = item_data(conn, game, ch, item_id)?;
    let names = rune_choices(game_db, game, &base);
    let gems: Vec<J> = data["sockets"].as_array().into_iter().flatten().filter(|s| !is_rune_socket(s)).cloned().collect();
    let mut sockets: Vec<J> = (0..state.runes.len()).map(|i| serde_json::json!({"group": i, "type": "rune"})).collect();
    sockets.extend(gems);
    let mut socketed: Vec<J> = data["socketedItems"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|it| !is_rune_item(it, &names))
        .cloned()
        .collect();
    for (i, r) in state.runes.iter().enumerate() {
        if let Some(r) = r {
            socketed.push(serde_json::json!({
                "socket": i, "typeLine": r, "baseType": r, "name": "", "frameType": 5,
            }));
        }
    }
    if let J::Object(obj) = &mut data {
        obj.insert("sockets".into(), J::Array(sockets));
        obj.insert("socketedItems".into(), J::Array(socketed));
    }
    conn.execute(
        "UPDATE character_items SET data = ?4 WHERE game = ?1 AND character = ?2 AND item_id = ?3",
        params![game, ch, item_id, data.to_string()],
    )
    .map_err(|e| e.to_string())?;

    // Linhas de runa: apaga as antigas e escreve uma por linha de cada runa.
    conn.execute(
        "DELETE FROM character_mod_lines WHERE game = ?1 AND character = ?2 AND owner_type = 'item' \
         AND owner_id = ?3 AND kind IN ('rune', 'bonded')",
        params![game, ch, item_id],
    )
    .map_err(|e| e.to_string())?;
    let mut idx: i64 = conn
        .query_row(
            "SELECT COALESCE(MAX(line_index), -1) + 1 FROM character_mod_lines \
             WHERE game = ?1 AND character = ?2 AND owner_type = 'item' AND owner_id = ?3",
            params![game, ch, item_id],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    for r in state.runes.iter().flatten() {
        for (desc, bonded) in crate::gamedata::rune_lines_for(game_db, game, &data, r) {
            let text = clean(&desc);
            conn.execute(
                "INSERT INTO character_mod_lines \
                   (game, character, owner_type, owner_id, line_index, kind, text, template, \"values\", link_kind, link_ref, active) \
                 VALUES (?1, ?2, 'item', ?3, ?4, ?5, ?6, ?7, ?8, 'rune', ?9, 1)",
                params![
                    game,
                    ch,
                    item_id,
                    idx,
                    if bonded { "bonded" } else { "rune" },
                    text,
                    template(&text),
                    serde_json::to_string(&numbers(&text)).unwrap_or_else(|_| "[]".into()),
                    r,
                ],
            )
            .map_err(|e| e.to_string())?;
            idx += 1;
        }
    }
    Ok(())
}

/// Muda o número de sockets de runa (preso a 0..=máximo da base). Os sockets
/// que saem perdem a runa.
pub fn set_socket_count(conn: &Connection, game_db: &Connection, game: &str, ch: &str, item_id: &str, n: usize) -> Result<SocketState, String> {
    let mut st = socket_state(conn, game_db, game, ch, item_id)?;
    let n = n.min(st.max);
    st.runes.resize(n, None);
    write_sockets(conn, game_db, game, ch, item_id, &st)?;
    Ok(st)
}

/// Põe (ou tira, com `None`) uma runa no socket. A runa tem de ser válida p/ a base.
pub fn set_socket_rune(
    conn: &Connection,
    game_db: &Connection,
    game: &str,
    ch: &str,
    item_id: &str,
    socket: usize,
    rune: Option<&str>,
) -> Result<SocketState, String> {
    let mut st = socket_state(conn, game_db, game, ch, item_id)?;
    if socket >= st.runes.len() {
        return Err("socket out of range".into());
    }
    if let Some(r) = rune {
        let (_, base) = item_data(conn, game, ch, item_id)?;
        if !rune_choices(game_db, game, &base).iter().any(|n| n == r) {
            return Err(format!("{r} can't be socketed in {base}"));
        }
    }
    st.runes[socket] = rune.map(str::to_string);
    write_sockets(conn, game_db, game, ch, item_id, &st)?;
    Ok(st)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Gamedata mínima: base, mods com pesos e linhas, runas.
    fn game_db() -> Connection {
        let g = Connection::open_in_memory().unwrap();
        g.execute_batch(
            r#"
            CREATE TABLE base_items (game TEXT, name TEXT, item_type TEXT, tags TEXT, socket_limit INTEGER);
            CREATE TABLE mods (id INTEGER PRIMARY KEY, game TEXT, source TEXT, mod_id TEXT, mod_type TEXT,
                               affix TEXT, level INTEGER, mod_group TEXT);
            CREATE TABLE mod_weights (mod_id INTEGER, base_tag TEXT, weight REAL);
            CREATE TABLE mod_stat_lines (mod_id INTEGER, line_index INTEGER, description TEXT);
            CREATE TABLE mod_runes (id INTEGER PRIMARY KEY, game TEXT, rune_name TEXT, slot TEXT);
            CREATE TABLE mod_rune_stat_lines (rune_id INTEGER, line_index INTEGER, description TEXT, bonded INTEGER);

            INSERT INTO base_items VALUES ('poe2','Plate Helm','Helmet','["helmet","str_armour","default"]',1);
            INSERT INTO base_items VALUES ('poe1','Iron Ring','Ring','["ring","default"]',NULL);

            INSERT INTO mods VALUES (1,'poe2','Item','IncreasedLife8','Prefix','Vigorous',60,'IncreasedLife');
            INSERT INTO mods VALUES (2,'poe2','Item','IncreasedLife7','Prefix','Healthy',46,'IncreasedLife');
            INSERT INTO mods VALUES (3,'poe2','Item','FireResist4','Suffix','of the Furnace',36,'FireResistance');
            INSERT INTO mods VALUES (4,'poe2','Item','AddedColdDamage1','Prefix','Frosted',1,'ColdDamage');
            INSERT INTO mods VALUES (5,'poe2','Item','IncreasedLifeEssence1','Prefix','Essences',60,'IncreasedLife');
            INSERT INTO mods VALUES (6,'poe2','Corruption','CorruptionFireResist1','Corrupted',NULL,1,'FireResistance');
            INSERT INTO mods VALUES (7,'poe2','Corruption','CorruptionAttackSpeed1','Corrupted',NULL,1,'AttackSpeed');

            INSERT INTO mod_weights VALUES (1,'helmet',1000),(1,'default',0);
            INSERT INTO mod_weights VALUES (2,'helmet',1000),(2,'default',0);
            INSERT INTO mod_weights VALUES (3,'default',1000);
            INSERT INTO mod_weights VALUES (4,'weapon',1000),(4,'default',0);
            INSERT INTO mod_weights VALUES (5,'helmet',1000);
            INSERT INTO mod_weights VALUES (6,'helmet',1),(6,'default',0);
            INSERT INTO mod_weights VALUES (7,'gloves',1),(7,'default',0);

            INSERT INTO mod_stat_lines VALUES (1,0,'+(100-119) to maximum Life');
            INSERT INTO mod_stat_lines VALUES (2,0,'+(85-99) to maximum Life');
            INSERT INTO mod_stat_lines VALUES (3,0,'+(26-30)% to Fire Resistance');
            INSERT INTO mod_stat_lines VALUES (4,0,'Adds (1-2) to (3-4) Cold Damage');
            INSERT INTO mod_stat_lines VALUES (5,0,'+(100-120) to maximum Life');
            INSERT INTO mod_stat_lines VALUES (6,0,'+(10-15)% to Fire Resistance');
            INSERT INTO mod_stat_lines VALUES (7,0,'(4-6)% increased Attack Speed');

            INSERT INTO mod_runes VALUES (1,'poe2','Iron Rune','armour');
            INSERT INTO mod_runes VALUES (2,'poe2','Storm Rune','armour');
            INSERT INTO mod_runes VALUES (3,'poe2','Sword Rune','weapon');
            INSERT INTO mod_rune_stat_lines VALUES (1,0,'15% increased Armour, Evasion and Energy Shield',0);
            INSERT INTO mod_rune_stat_lines VALUES (2,0,'+12% to Lightning Resistance',0);
            "#,
        )
        .unwrap();
        g
    }

    /// BD do utilizador em memória com um capacete equipado (nunca a real).
    fn user_db() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        crate::db::migrate(&c).unwrap();
        c.execute(
            "INSERT INTO character_items (game, character, item_id, container, slot, rarity, name, base_type, ilvl, quality, corrupted, data) \
             VALUES ('poe2','Hero','h1','equipment','Helm','rare','Doom Visor','Plate Helm',80,0,0, \
             '{\"name\":\"Doom Visor\",\"baseType\":\"Plate Helm\",\"sockets\":[{\"group\":0,\"type\":\"rune\"}],\"socketedItems\":[]}')",
            [],
        )
        .unwrap();
        let lines = [
            (0, "explicit", "+110 to maximum Life", "+# to maximum Life", "[110]", Some("mod"), Some("Item/IncreasedLife8")),
            (1, "explicit", "+28% to Fire Resistance", "+#% to Fire Resistance", "[28]", None, None),
        ];
        for (i, kind, text, tpl, vals, lk, lr) in lines {
            c.execute(
                "INSERT INTO character_mod_lines (game, character, owner_type, owner_id, line_index, kind, text, template, \"values\", link_kind, link_ref) \
                 VALUES ('poe2','Hero','item','h1',?1,?2,?3,?4,?5,?6,?7)",
                params![i, kind, text, tpl, vals, lk, lr],
            )
            .unwrap();
        }
        c
    }

    #[test]
    fn fill_and_ranges() {
        assert_eq!(description_ranges("+(100-119) to maximum Life"), vec![(100.0, 119.0)]);
        assert_eq!(description_ranges("Adds (1-2) to (3-4) Cold Damage"), vec![(1.0, 2.0), (3.0, 4.0)]);
        assert_eq!(fill_description("Adds (1-2) to (3-4) Cold Damage", &[2.0, 3.0]), "Adds 2 to 3 Cold Damage");
        assert_eq!(fill_description("(0.2-0.4)% of Damage Leeched", &[0.3]), "0.3% of Damage Leeched");
        assert_eq!(description_decimals("(0.2-0.4)% of Damage Leeched"), 1);
    }

    #[test]
    fn choices_respect_base_tags_and_tiers() {
        let g = game_db();
        let pre = mod_choices(&g, "poe2", "Plate Helm", PREFIX).unwrap();
        let keys: Vec<&str> = pre.iter().map(|c| c.key.as_str()).collect();
        // Sem o mod de arma (peso 0 na base) nem o de essência.
        assert_eq!(keys, vec!["Item/IncreasedLife8", "Item/IncreasedLife7"]);
        assert_eq!(pre[0].tier, 1);
        assert_eq!(pre[1].tier, 2);
        let suf = mod_choices(&g, "poe2", "Plate Helm", SUFFIX).unwrap();
        assert_eq!(suf.len(), 1);
    }

    #[test]
    fn load_links_and_guesses_tiers() {
        let (c, g) = (user_db(), game_db());
        let d = load_draft(&c, &g, "poe2", "Hero", "h1").unwrap();
        assert_eq!(d.affixes.len(), 2);
        assert_eq!(d.affixes[0].affix.as_deref(), Some(PREFIX));
        assert_eq!(d.affixes[0].tier, Some(1));
        assert_eq!(d.affixes[0].lines[0].ranges, vec![(100.0, 119.0)]);
        // Sem ligação: adivinhado pelo template + intervalo.
        assert_eq!(d.affixes[1].affix.as_deref(), Some(SUFFIX));
        assert_eq!(d.affixes[1].mod_key.as_deref(), Some("Item/FireResist4"));
    }

    #[test]
    fn roll_is_clamped_to_tier() {
        let (c, g) = (user_db(), game_db());
        let mut d = load_draft(&c, &g, "poe2", "Hero", "h1").unwrap();
        assert_eq!(d.set_value(0, 0, 0, 500.0), Some(119.0));
        assert_eq!(d.affixes[0].lines[0].text, "+119 to maximum Life");
        assert_eq!(d.set_value(0, 0, 0, 3.0), Some(100.0));
        let t2 = mod_choices(&g, "poe2", "Plate Helm", PREFIX).unwrap()[1].clone();
        d.set_mod(0, &t2);
        assert_eq!(d.affixes[0].lines[0].text, "+99 to maximum Life");
        assert_eq!(d.affixes[0].tier, Some(2));
    }

    #[test]
    fn corrupt_adds_valid_implicit() {
        let (c, g) = (user_db(), game_db());
        let mut d = load_draft(&c, &g, "poe2", "Hero", "h1").unwrap();
        let cor = mod_choices(&g, "poe2", "Plate Helm", CORRUPTED).unwrap();
        // Só o de resistência (o de attack speed é de luvas).
        assert_eq!(cor.len(), 1);
        assert_eq!(cor[0].key, "Corruption/CorruptionFireResist1");
        d.corrupt_with(&cor[0]);
        d.corrupt_with(&cor[0]); // trocar não duplica
        assert!(d.corrupted);
        let imp: Vec<&EditAffix> = d.affixes.iter().filter(|a| a.affix.as_deref() == Some(CORRUPTED)).collect();
        assert_eq!(imp.len(), 1);
        assert_eq!(imp[0].kind, "implicit");
        assert_eq!(imp[0].lines[0].text, "+15% to Fire Resistance");
        assert_eq!(d.affixes[0].affix.as_deref(), Some(CORRUPTED));
    }

    #[test]
    fn save_copy_leaves_equipped_item_untouched() {
        let (c, g) = (user_db(), game_db());
        let mut d = load_draft(&c, &g, "poe2", "Hero", "h1").unwrap();
        d.set_value(0, 0, 0, 119.0);
        let cor = mod_choices(&g, "poe2", "Plate Helm", CORRUPTED).unwrap();
        d.corrupt_with(&cor[0]);
        let id = save_copy(&c, "poe2", "Hero", &d, " (copy)").unwrap();
        assert_ne!(id, "h1");

        // Original: igual, equipado, não corrompido.
        let (cont, name, cor0): (String, String, i64) = c
            .query_row("SELECT container, name, corrupted FROM character_items WHERE item_id='h1'", [], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
            .unwrap();
        assert_eq!((cont.as_str(), name.as_str(), cor0), ("equipment", "Doom Visor", 0));
        let orig: String = c
            .query_row("SELECT text FROM character_mod_lines WHERE owner_id='h1' AND line_index=0", [], |r| r.get(0))
            .unwrap();
        assert_eq!(orig, "+110 to maximum Life");

        // Cópia: no pool, mesmo slot, «(copy)», corrompida, com os mods novos.
        let (cont, slot, name, cor1, data): (String, String, String, i64, String) = c
            .query_row(
                "SELECT container, slot, name, corrupted, data FROM character_items WHERE item_id=?1",
                params![id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .unwrap();
        assert_eq!((cont.as_str(), slot.as_str(), name.as_str(), cor1), ("pool", "Helm", "Doom Visor (copy)", 1));
        assert!(data.contains("Doom Visor (copy)"));
        let texts: Vec<(String, String)> = c
            .prepare("SELECT kind, text FROM character_mod_lines WHERE owner_id=?1 ORDER BY line_index")
            .unwrap()
            .query_map(params![id], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert_eq!(
            texts,
            vec![
                ("implicit".into(), "+15% to Fire Resistance".into()),
                ("explicit".into(), "+119 to maximum Life".into()),
                ("explicit".into(), "+28% to Fire Resistance".into()),
            ]
        );
        let vals: String = c
            .query_row("SELECT \"values\" FROM character_mod_lines WHERE owner_id=?1 AND line_index=1", params![id], |r| r.get(0))
            .unwrap();
        assert_eq!(vals, "[119.0]");
    }

    #[test]
    fn sockets_limited_to_base_max() {
        let (c, g) = (user_db(), game_db());
        let st = socket_state(&c, &g, "poe2", "Hero", "h1").unwrap();
        assert_eq!(st, SocketState { max: 1, runes: vec![None] });
        // Pedir 3 sockets numa base de 1 → fica 1.
        let st = set_socket_count(&c, &g, "poe2", "Hero", "h1", 3).unwrap();
        assert_eq!(st.runes.len(), 1);
        // Runa de arma não entra num capacete.
        assert!(set_socket_rune(&c, &g, "poe2", "Hero", "h1", 0, Some("Sword Rune")).is_err());
        let st = set_socket_rune(&c, &g, "poe2", "Hero", "h1", 0, Some("Storm Rune")).unwrap();
        assert_eq!(st.runes, vec![Some("Storm Rune".into())]);
        let rune_text: String = c
            .query_row(
                "SELECT text FROM character_mod_lines WHERE owner_id='h1' AND kind='rune'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(rune_text, "+12% to Lightning Resistance");
        assert_eq!(socket_state(&c, &g, "poe2", "Hero", "h1").unwrap().runes, vec![Some("Storm Rune".into())]);
        // Tirar o socket tira a runa e as linhas dela.
        set_socket_count(&c, &g, "poe2", "Hero", "h1", 0).unwrap();
        let n: i64 = c
            .query_row("SELECT COUNT(*) FROM character_mod_lines WHERE owner_id='h1' AND kind='rune'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 0);
    }
}
