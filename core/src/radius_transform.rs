//! Mods de raio «Transformed…» / condicionais das jewels (PoB `jewelOtherFuncs`
//! / `jewelSelfFuncs` em `ModParser.lua`), aplicados automaticamente.
//!
//! Corre como pós-passo de [`crate::timeless::compute`]: parte das stats já
//! convertidas pelo Timeless (se houver) ou das originais, transforma-as e
//! escreve o resultado em `TimelessResult.overrides` — por isso o tooltip da
//! árvore, o delta/node power (`merged_overrides_for_character`) e o link da
//! Calculator (`character_link::link_character`) vêem todos o mesmo.
//! Precedência final mantém-se: GGG `skill_overrides` > manual > (Timeless +
//! raio) > original.
//!
//! Suportado:
//! - `X from Passives in Radius is Transformed to Y` (Fluid Motion, Inertia,
//!   Brute Force Solution, Careful Planning, Efficient Training, Fertile Mind).
//! - `Increases and Reductions to A in Radius are Transformed to apply to B
//!   [at N% of their value]` (Cold Steel, Fireborn, Energised Armour, Healthy
//!   Mind, Energy From Within, …; «other Damage Types» incluído).
//! - `Melee and Melee Weapon Type modifiers in Radius are Transformed to Bow
//!   Modifiers` (Lioneye's Fall — reescrita de texto aproximada).
//! - `[Small|Notable] Passive Skills in Radius are Transformed to instead
//!   grant: X` / `… grant nothing`.
//! - Unnatural Instinct: `Allocated Small Passive Skills in Radius grant
//!   nothing` + `Grants all bonuses of Unallocated Small Passive Skills in
//!   Radius` (linhas extra p/ a Calculator).
//! - `Passives granting A [or B] in Radius also grant X` (só X fixo).
//! - `X per N Attr on Allocated|Unallocated Passives in Radius` (Tempered /
//!   Transcendent Flesh/Mind/Spirit, …) → linha extra p/ a Calculator.

use crate::account::character_link::{clean, numbers};
use crate::timeless::{NodeOverride, TimelessResult};
use regex::Regex;
use rusqlite::Connection;
use serde::Serialize;
use serde_json::Value as JsonValue;
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

// ---------------------------------------------------------------- tipos

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum NodeFilter {
    Any,
    Small,
    Notable,
}

impl NodeFilter {
    fn matches(self, kind: &str) -> bool {
        match self {
            NodeFilter::Any => true,
            // PoE2: nós de atributo não contam como «small» (ver link).
            NodeFilter::Small => kind == "normal",
            NodeFilter::Notable => kind == "notable",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub enum Rule {
    /// `+N to From` → `+N to To` (BASE de atributos).
    Attribute { from: String, to: String },
    /// `N% increased|reduced A` → `N*factor% increased|reduced B`.
    IncTransform { from: Vec<String>, to: String, factor: f64 },
    /// Lioneye's Fall.
    MeleeToBow,
    /// Stats dos nós (do filtro) passam a ser estas (vazio = nada).
    ReplaceWith { filter: NodeFilter, stats: Vec<String> },
    /// Unnatural Instinct (1): small alocado não dá nada.
    AllocatedSmallNothing,
    /// Unnatural Instinct (2): a jewel dá os bónus dos small NÃO alocados.
    UnallocatedSmallGrant,
    /// `Passives granting A or B in Radius also grant X`.
    ConditionalGrant { needles: Vec<String>, grant: String },
    /// `X per N Attr on (Un)Allocated Passives in Radius`.
    PerAttribute { line: String, per: f64, attr: String, allocated: bool },
}

impl Rule {
    /// Etiqueta curta p/ UI / RESULTS.
    pub fn describe(&self) -> String {
        match self {
            Rule::Attribute { from, to } => format!("{from} → {to}"),
            Rule::IncTransform { from, to, factor } => {
                if (*factor - 1.0).abs() < 1e-9 {
                    format!("inc/red {} → {to}", from.join("/"))
                } else {
                    format!("inc/red {} → {to} ×{factor}", from.join("/"))
                }
            }
            Rule::MeleeToBow => "Melee → Bow".into(),
            Rule::ReplaceWith { filter, stats } => {
                format!("{filter:?} → {}", if stats.is_empty() { "nada".into() } else { stats.join(", ") })
            }
            Rule::AllocatedSmallNothing => "allocated smalls give nothing".into(),
            Rule::UnallocatedSmallGrant => "grants the unallocated smalls".into(),
            Rule::ConditionalGrant { needles, grant } => format!("if {} → +{grant}", needles.join("/")),
            Rule::PerAttribute { line, per, attr, allocated } => format!(
                "{line} per {per} {attr} ({})",
                if *allocated { "allocated" } else { "unallocated" }
            ),
        }
    }

    fn node_level(&self) -> bool {
        matches!(self, Rule::ReplaceWith { .. } | Rule::AllocatedSmallNothing)
    }
}

#[derive(Clone, Debug, Default)]
pub struct ParsedRadiusMods {
    pub rules: Vec<Rule>,
    /// Linhas «in Radius» que não sabemos aplicar (nem são tratadas noutro sítio).
    pub unhandled: Vec<String>,
}

/// Info por jewel p/ UI.
#[derive(Clone, Debug, Serialize)]
pub struct RadiusJewelInfo {
    pub socket: i64,
    pub item_name: String,
    pub rules: Vec<String>,
    pub nodes_changed: usize,
    pub unhandled: Vec<String>,
}

/// Linhas extra que a jewel dá à personagem (não pertencem a um nó).
#[derive(Clone, Debug, Serialize)]
pub struct RadiusExtraLines {
    pub item_id: String,
    pub item_name: String,
    pub lines: Vec<String>,
}

// ---------------------------------------------------------------- parse

fn re(cell: &'static OnceLock<Regex>, pat: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pat).unwrap())
}

const ATTRS: [&str; 3] = ["Strength", "Dexterity", "Intelligence"];

fn canon_attr(s: &str) -> Option<String> {
    ATTRS
        .iter()
        .find(|a| a.eq_ignore_ascii_case(s.trim()))
        .map(|a| a.to_string())
}

/// Linhas «in Radius» tratadas noutros sítios (Timeless, leap, also grant,
/// effect, upgrades) — não são «unhandled» aqui.
fn handled_elsewhere(lower: &str) -> bool {
    lower.contains("are conquered")
        || lower.contains("can be allocated")
        || lower.contains("without being connected")
        || lower.contains("upgrades radius")
        || lower.contains("only affects passives in")
        || lower.starts_with("radius:")
        || (lower.contains("passive skills in radius also grant")
            && !lower.starts_with("passives granting"))
        || (lower.contains("increased effect of") && lower.contains("passive skills in radius"))
}

fn title_target(t: &str) -> String {
    t.trim().trim_end_matches('.').to_string()
}

/// Faz parse das linhas de mods duma jewel.
pub fn parse_radius_mods(mods: &[String]) -> ParsedRadiusMods {
    static ATTR: OnceLock<Regex> = OnceLock::new();
    static INC: OnceLock<Regex> = OnceLock::new();
    static REPL: OnceLock<Regex> = OnceLock::new();
    static NOTHING: OnceLock<Regex> = OnceLock::new();
    static COND: OnceLock<Regex> = OnceLock::new();
    static PER: OnceLock<Regex> = OnceLock::new();
    let attr_re = re(
        &ATTR,
        r"(?i)^(Strength|Dexterity|Intelligence) from Passives in Radius is Transformed to (Strength|Dexterity|Intelligence)$",
    );
    let inc_re = re(
        &INC,
        r"(?i)^Increases and Reductions to (.+?) in Radius are Transformed to apply to (.+?)(?: at (\d+(?:\.\d+)?)% of their value)?$",
    );
    let repl_re = re(
        &REPL,
        r"(?i)^(?:(Small|Notable) )?Passive Skills in Radius are Transformed to (?:instead )?grant:? (.+)$",
    );
    let nothing_re = re(&NOTHING, r"(?i)^(?:(Small|Notable) )?Passive Skills in Radius grant nothing$");
    let cond_re = re(&COND, r"(?i)^Passives granting (.+?) in Radius also grant:? (.+)$");
    let per_re = re(
        &PER,
        r"(?i)^(.+?) per (\d+) (Strength|Dexterity|Intelligence) (?:on |from )?(Allocated|Unallocated) Passives in Radius$",
    );

    let mut out = ParsedRadiusMods::default();
    let lines: Vec<String> = mods
        .iter()
        .flat_map(|m| clean(m).lines().map(|l| l.trim().to_string()).collect::<Vec<_>>())
        .filter(|l| !l.is_empty())
        .collect();
    for line in lines {
        let lower = line.to_lowercase();
        if let Some(c) = attr_re.captures(&line) {
            let (Some(from), Some(to)) = (canon_attr(&c[1]), canon_attr(&c[2])) else { continue };
            out.rules.push(Rule::Attribute { from, to });
        } else if let Some(c) = inc_re.captures(&line) {
            let src = c[1].trim();
            let to = title_target(&c[2]);
            let factor = c.get(3).and_then(|m| m.as_str().parse::<f64>().ok()).map(|p| p / 100.0).unwrap_or(1.0);
            let from: Vec<String> = if src.eq_ignore_ascii_case("other Damage Types") {
                ["Physical Damage", "Cold Damage", "Lightning Damage", "Fire Damage", "Chaos Damage"]
                    .iter()
                    .filter(|d| !d.eq_ignore_ascii_case(&to))
                    .map(|d| d.to_string())
                    .collect()
            } else {
                src.split(" and ")
                    .flat_map(|s| s.split(", "))
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect()
            };
            out.rules.push(Rule::IncTransform { from, to, factor });
        } else if lower == "melee and melee weapon type modifiers in radius are transformed to bow modifiers" {
            out.rules.push(Rule::MeleeToBow);
        } else if lower == "allocated small passive skills in radius grant nothing" {
            out.rules.push(Rule::AllocatedSmallNothing);
        } else if lower == "grants all bonuses of unallocated small passive skills in radius" {
            out.rules.push(Rule::UnallocatedSmallGrant);
        } else if let Some(c) = repl_re.captures(&line) {
            let filter = filter_of(c.get(1).map(|m| m.as_str()));
            let rest = c[2].trim();
            let stats = if rest.eq_ignore_ascii_case("nothing") {
                vec![]
            } else {
                // «A and B» só é partido se cada metade parecer uma linha de stat.
                let parts: Vec<String> =
                    rest.split(" and ").map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
                if parts.len() > 1 && parts.iter().all(|s| !numbers(s).is_empty()) {
                    parts
                } else {
                    vec![rest.to_string()]
                }
            };
            out.rules.push(Rule::ReplaceWith { filter, stats });
        } else if let Some(c) = nothing_re.captures(&line) {
            out.rules.push(Rule::ReplaceWith { filter: filter_of(c.get(1).map(|m| m.as_str())), stats: vec![] });
        } else if let Some(c) = cond_re.captures(&line) {
            let grant = c[2].trim().to_string();
            let gl = grant.to_lowercase();
            // «equal chance» / «at N% of its value» dependem do valor do nó.
            if gl.contains("equal") || gl.contains("of its value") || gl.contains("of their value") {
                out.unhandled.push(line.clone());
                continue;
            }
            let needles = c[1].split(" or ").map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
            out.rules.push(Rule::ConditionalGrant { needles, grant });
        } else if let Some(c) = per_re.captures(&line) {
            let Some(attr) = canon_attr(&c[3]) else { continue };
            out.rules.push(Rule::PerAttribute {
                line: c[1].trim().to_string(),
                per: c[2].parse().unwrap_or(1.0),
                attr,
                allocated: c[4].eq_ignore_ascii_case("allocated"),
            });
        } else if lower.contains("in radius") && !handled_elsewhere(&lower) {
            out.unhandled.push(line.clone());
        }
    }
    out
}

fn filter_of(s: Option<&str>) -> NodeFilter {
    match s.map(|s| s.to_ascii_lowercase()) {
        Some(ref s) if s == "small" => NodeFilter::Small,
        Some(ref s) if s == "notable" => NodeFilter::Notable,
        _ => NodeFilter::Any,
    }
}

// ---------------------------------------------------------------- transform

pub(crate) fn fmt_num(v: f64) -> String {
    if (v - v.round()).abs() < 1e-9 {
        format!("{}", v.round() as i64)
    } else {
        let s = format!("{v:.2}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

/// `+N to Strength and Dexterity` → [("Strength", N), ("Dexterity", N)].
fn parse_attr_line(line: &str) -> Option<Vec<(String, f64)>> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let r = re(&RE, r"(?i)^([+-]?\d+(?:\.\d+)?) to (.+)$");
    let c = r.captures(line.trim())?;
    let v: f64 = c[1].parse().ok()?;
    let rest = c[2].trim();
    let names: Vec<String> = if rest.eq_ignore_ascii_case("all Attributes") {
        ATTRS.iter().map(|s| s.to_string()).collect()
    } else {
        let parts: Vec<&str> = rest.split(" and ").collect();
        let mut out = vec![];
        for p in parts {
            out.push(canon_attr(p)?);
        }
        out
    };
    Some(names.into_iter().map(|n| (n, v)).collect())
}

fn attr_line(v: f64, attr: &str) -> String {
    let sign = if v >= 0.0 { "+" } else { "" };
    format!("{sign}{} to {attr}", fmt_num(v))
}

fn transform_attribute_line(line: &str, rules: &[(&str, &str)]) -> Option<Vec<String>> {
    let parts = parse_attr_line(line)?;
    let mut changed = false;
    let mut acc: Vec<(String, f64)> = vec![];
    for (a, v) in parts {
        let to = rules
            .iter()
            .find(|(f, _)| *f == a)
            .map(|(_, t)| t.to_string())
            .unwrap_or_else(|| a.clone());
        if to != a {
            changed = true;
        }
        match acc.iter_mut().find(|(n, _)| *n == to) {
            Some((_, x)) => *x += v,
            None => acc.push((to, v)),
        }
    }
    changed.then(|| acc.into_iter().map(|(a, v)| attr_line(v, &a)).collect())
}

/// Frase que representa o conceito no texto do nó: (exacto?, frase).
fn concept_phrases(c: &str) -> (bool, Vec<&'static str>, String) {
    let l = c.trim().to_ascii_lowercase();
    match l.as_str() {
        "life" | "maximum life" => (true, vec!["maximum life"], "maximum Life".into()),
        "mana" | "maximum mana" => (true, vec!["maximum mana"], "maximum Mana".into()),
        "energy shield" | "maximum energy shield" => {
            (true, vec!["maximum energy shield", "energy shield"], "maximum Energy Shield".into())
        }
        "armour" => (true, vec!["armour"], "Armour".into()),
        "evasion" | "evasion rating" => (true, vec!["evasion rating"], "Evasion Rating".into()),
        _ => (false, vec![], c.trim().to_string()),
    }
}

fn find_word(hay: &str, needle: &str) -> Option<usize> {
    let hl = hay.to_ascii_lowercase();
    let nl = needle.to_ascii_lowercase();
    let mut from = 0;
    while let Some(i) = hl[from..].find(&nl) {
        let s = from + i;
        let e = s + nl.len();
        let ok_l = s == 0 || !hl.as_bytes()[s - 1].is_ascii_alphanumeric();
        let ok_r = e == hl.len() || !hl.as_bytes()[e].is_ascii_alphanumeric();
        if ok_l && ok_r {
            return Some(s);
        }
        from = s + 1;
    }
    None
}

fn transform_inc_line(line: &str, from: &[String], to: &str, factor: f64) -> Option<String> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let r = re(&RE, r"(?i)^(\d+(?:\.\d+)?)% (increased|reduced) (.+)$");
    let c = r.captures(line.trim())?;
    let v: f64 = c[1].parse().ok()?;
    let word = &c[2];
    let rest = c[3].trim();
    let (_, _, target) = concept_phrases(to);
    for src in from {
        let (exact, phrases, _) = concept_phrases(src);
        let new_rest = if exact {
            phrases.iter().any(|p| rest.eq_ignore_ascii_case(p)).then(|| target.clone())
        } else {
            find_word(rest, src).map(|i| format!("{}{}{}", &rest[..i], target, &rest[i + src.len()..]))
        };
        if let Some(nr) = new_rest {
            return Some(format!("{}% {} {}", fmt_num(v * factor), word, nr));
        }
    }
    None
}

fn transform_melee_line(line: &str) -> Option<String> {
    static WITH: OnceLock<Regex> = OnceLock::new();
    static WIELD: OnceLock<Regex> = OnceLock::new();
    static MELEE: OnceLock<Regex> = OnceLock::new();
    let with_re = re(
        &WITH,
        r"(?i)\bwith (?:One Handed |Two Handed )?(?:Melee Weapons|Axes or Swords|Axes|Swords|Maces or Sceptres|Maces|Sceptres|Claws or Daggers|Claws|Daggers|Staves)\b",
    );
    let wield_re = re(
        &WIELD,
        r"(?i)\bwhile wielding (?:a |an )?(?:One Handed |Two Handed )?(?:Melee Weapon|Axe|Sword|Mace|Sceptre|Claw|Dagger|Staff)\b",
    );
    let melee_re = re(&MELEE, r"\bMelee ");
    let mut s = with_re.replace_all(line, "with Bows").into_owned();
    s = wield_re.replace_all(&s, "while wielding a Bow").into_owned();
    if melee_re.is_match(&s) {
        s = melee_re.replace_all(&s, "").into_owned();
        if !s.contains("with Bows") && !s.contains("while wielding a Bow") {
            s.push_str(" with Bows");
        }
    }
    (s != line).then_some(s)
}

/// Aplica as regras «de linha» (por ordem; a 1ª que muda a linha ganha —
/// Cold Steel troca Phys↔Cold sem voltar ao início).
pub fn transform_lines(rules: &[Rule], stats: &[String]) -> Option<Vec<String>> {
    let attr_rules: Vec<(&str, &str)> = rules
        .iter()
        .filter_map(|r| match r {
            Rule::Attribute { from, to } => Some((from.as_str(), to.as_str())),
            _ => None,
        })
        .collect();
    let mut changed = false;
    let mut out = Vec::with_capacity(stats.len());
    for line in stats {
        let mut done = false;
        if !attr_rules.is_empty() {
            if let Some(v) = transform_attribute_line(line, &attr_rules) {
                out.extend(v);
                done = true;
            }
        }
        if !done {
            for r in rules {
                let t = match r {
                    Rule::IncTransform { from, to, factor } => transform_inc_line(line, from, to, *factor),
                    Rule::MeleeToBow => transform_melee_line(line),
                    _ => None,
                };
                if let Some(t) = t {
                    out.push(t);
                    done = true;
                    break;
                }
            }
        }
        if done {
            changed = true;
        } else {
            out.push(line.clone());
        }
    }
    changed.then_some(out)
}

/// Soma de um atributo nas linhas (`+N to Attr`, `… and …`, `all Attributes`).
pub fn attribute_sum(stats: &[String], attr: &str) -> f64 {
    stats
        .iter()
        .filter_map(|l| parse_attr_line(l))
        .flatten()
        .filter(|(a, _)| a == attr)
        .map(|(_, v)| v)
        .sum()
}

/// Escala os números de `line` por `mult` (`-1 Strength` → `-12 to Strength`).
fn scale_line(line: &str, mult: f64) -> String {
    static NUM: OnceLock<Regex> = OnceLock::new();
    static BARE_ATTR: OnceLock<Regex> = OnceLock::new();
    let bare = re(&BARE_ATTR, r"(?i)^([+-]?\d+(?:\.\d+)?) (Strength|Dexterity|Intelligence)$");
    let line = match bare.captures(line.trim()) {
        Some(c) => format!("{} to {}", &c[1], canon_attr(&c[2]).unwrap_or_default()),
        None => line.trim().to_string(),
    };
    let num = re(&NUM, r"\d+(?:\.\d+)?");
    num.replace_all(&line, |c: &regex::Captures| {
        let v: f64 = c[0].parse().unwrap_or(0.0);
        fmt_num(v * mult)
    })
    .into_owned()
}

/// Nó elegível p/ funções de raio (PoB: sem ascendancy / start / socket).
pub fn radius_eligible(kind: &str, asc: bool) -> bool {
    !asc && !matches!(
        kind,
        "class_start" | "ascendancy_start" | "jewel_socket" | "mastery" | "proxy" | "only_image"
    )
}

/// Nó da árvore como as funções de raio o vêem.
#[derive(Clone, Debug)]
pub struct RadiusNode {
    pub id: i64,
    pub x: f64,
    pub y: f64,
    pub kind: String,
    pub asc: bool,
    pub name: String,
    pub stats: Vec<String>,
}

/// Jewel com raio já resolvido.
#[derive(Clone, Debug)]
pub struct RadiusJewel {
    pub item_id: String,
    pub item_name: String,
    pub socket: i64,
    pub radius: f64,
    pub radius_min: f64,
    pub mods: Vec<String>,
}

/// Núcleo puro (testável sem BD): aplica as jewels por ordem do id do socket.
pub fn apply_to(
    jewels: &[RadiusJewel],
    tree: &HashMap<i64, RadiusNode>,
    allocated: &HashSet<i64>,
    result: &mut TimelessResult,
) {
    let mut jewels: Vec<&RadiusJewel> = jewels.iter().collect();
    jewels.sort_by_key(|j| j.socket);
    for j in jewels {
        let parsed = parse_radius_mods(&j.mods);
        if parsed.rules.is_empty() && parsed.unhandled.is_empty() {
            continue;
        }
        let mut info = RadiusJewelInfo {
            socket: j.socket,
            item_name: j.item_name.clone(),
            rules: parsed.rules.iter().map(Rule::describe).collect(),
            nodes_changed: 0,
            unhandled: parsed.unhandled.clone(),
        };
        let Some(sock) = tree.get(&j.socket) else {
            result.radius_jewels.push(info);
            continue;
        };
        let mut in_radius: Vec<i64> = tree
            .values()
            .filter(|n| radius_eligible(&n.kind, n.asc))
            .filter(|n| {
                let d = (n.x - sock.x).hypot(n.y - sock.y);
                d <= j.radius && d > j.radius_min
            })
            .map(|n| n.id)
            .collect();
        in_radius.sort();

        let line_rules: Vec<Rule> = parsed.rules.iter().filter(|r| !r.node_level()).cloned().collect();
        let mut extra: Vec<String> = vec![];
        let mut per_attr_sum: Vec<f64> = vec![0.0; parsed.rules.len()];
        for &nid in &in_radius {
            let Some(node) = tree.get(&nid) else { continue };
            let existing = result.overrides.get(&nid).cloned();
            let base: Vec<String> = existing.as_ref().map(|o| o.stats.clone()).unwrap_or_else(|| node.stats.clone());
            let mut stats = base.clone();
            let mut touched = false;
            let mut emptied = false;
            for r in &parsed.rules {
                match r {
                    Rule::ReplaceWith { filter, stats: s } if filter.matches(&node.kind) && node.kind != "keystone" => {
                        stats = s.clone();
                        touched = true;
                        emptied = s.is_empty();
                    }
                    Rule::AllocatedSmallNothing if node.kind == "normal" => {
                        stats = vec![];
                        touched = true;
                        emptied = true;
                    }
                    _ => {}
                }
            }
            if !emptied {
                if let Some(t) = transform_lines(&line_rules, &stats) {
                    stats = t;
                    touched = true;
                }
                for r in &parsed.rules {
                    if let Rule::ConditionalGrant { needles, grant } = r {
                        let hit = stats.iter().any(|l| needles.iter().any(|nd| find_word(l, nd).is_some()));
                        if hit && !matches!(node.kind.as_str(), "keystone") {
                            stats.push(grant.clone());
                            touched = true;
                        }
                    }
                }
            }
            // Contagens / grants que dependem da alocação (usa stats do nó já
            // transformadas mas ANTES de «grant nothing» p/ Unnatural Instinct).
            let is_alloc = allocated.contains(&nid);
            for (i, r) in parsed.rules.iter().enumerate() {
                match r {
                    Rule::UnallocatedSmallGrant if !is_alloc && node.kind == "normal" => {
                        extra.extend(base.iter().cloned());
                    }
                    Rule::PerAttribute { attr, allocated: want_alloc, .. } if *want_alloc == is_alloc => {
                        let src = if emptied { &base } else { &stats };
                        per_attr_sum[i] += attribute_sum(src, attr);
                    }
                    _ => {}
                }
            }
            if touched && stats != base || (touched && emptied) {
                let o = NodeOverride {
                    name: existing.as_ref().map(|o| o.name.clone()).filter(|n| !n.is_empty()).unwrap_or_else(|| node.name.clone()),
                    stats,
                    added: vec![],
                    replaced: true,
                    icon: existing.as_ref().and_then(|o| o.icon.clone()),
                    kind: existing.as_ref().and_then(|o| o.kind.clone()).or_else(|| Some("radius".into())),
                };
                result.overrides.insert(nid, o);
                result.radius_nodes.insert(nid, j.item_name.clone());
                info.nodes_changed += 1;
            }
        }
        for (i, r) in parsed.rules.iter().enumerate() {
            if let Rule::PerAttribute { line, per, .. } = r {
                let n = (per_attr_sum[i] / per.max(1.0)).floor();
                if n > 0.0 {
                    extra.push(scale_line(line, n));
                }
            }
        }
        if !extra.is_empty() {
            result.radius_extra.push(RadiusExtraLines {
                item_id: j.item_id.clone(),
                item_name: j.item_name.clone(),
                lines: extra,
            });
        }
        result.radius_jewels.push(info);
    }
}

// ---------------------------------------------------------------- BD

fn item_mods(item: &JsonValue) -> Vec<String> {
    ["implicitMods", "explicitMods", "craftedMods", "enchantMods", "fracturedMods", "desecratedMods"]
        .iter()
        .flat_map(|k| item.get(*k).and_then(|v| v.as_array()).cloned().unwrap_or_default())
        .filter_map(|m| m.as_str().map(str::to_string).or_else(|| m.get("description").and_then(|d| d.as_str()).map(str::to_string)))
        .collect()
}

/// Raio da jewel: `jewel_data[x].radius` (GGG) → propriedade «Radius: X».
fn jewel_radius(character: &JsonValue, item: &JsonValue, x: i64, game: &str) -> Option<(f64, f64)> {
    let jd = &character["passives"]["jewel_data"][x.to_string()];
    if let Some(r) = jd["radius"].as_f64() {
        return Some((r, jd["radiusMin"].as_f64().unwrap_or(0.0)));
    }
    let label = item["properties"].as_array().into_iter().flatten().find_map(|p| {
        (p["name"].as_str()? == "Radius").then(|| p["values"][0][0].as_str().map(str::to_string)).flatten()
    })?;
    if game == "poe2" {
        crate::tree_jewels::jewel_radius_by_label(&label).map(|(i, o)| (o, i))
    } else {
        // PoE1 (3.16+): Small 800 / Medium 1200 / Large 1500 / Very Large 1800.
        let r = match label.to_ascii_lowercase().as_str() {
            "small" => 800.0,
            "medium" => 1200.0,
            "large" => 1500.0,
            "very large" => 1800.0,
            _ => return None,
        };
        Some((r, 0.0))
    }
}

/// Pós-passo do `timeless::compute`: lê as jewels da personagem e aplica os
/// mods de raio. Sem jewels com regras → não toca na BD.
pub fn apply(
    conn: &Connection,
    game: &str,
    version: &str,
    character: &JsonValue,
    result: &mut TimelessResult,
) -> Result<(), String> {
    let items: Vec<&JsonValue> = character["jewels"].as_array().into_iter().flatten().collect();
    let candidates: Vec<(&JsonValue, Vec<String>)> = items
        .into_iter()
        .map(|it| (it, item_mods(it)))
        .filter(|(_, mods)| {
            let p = parse_radius_mods(mods);
            !p.rules.is_empty() || !p.unhandled.is_empty()
        })
        .collect();
    if candidates.is_empty() {
        return Ok(());
    }
    let slots: Vec<i64> = crate::tree_jewels::jewel_slots(conn, game, version)?;
    let mut tree: HashMap<i64, RadiusNode> = HashMap::new();
    let mut stmt = conn
        .prepare(
            r#"SELECT n.node_id, n.name, COALESCE(n.node_type, ''), n.ascendancy_name, l.x, l.y,
                      (SELECT json_group_array(text) FROM (SELECT text FROM passive_node_stats WHERE node_ref = n.id ORDER BY line_index))
               FROM passive_nodes n JOIN tree_layout_nodes l ON l.game = n.game AND l.tree_version = n.tree_version AND l.node_id = n.node_id
               WHERE n.game = ?1 AND n.tree_version = ?2"#,
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map((game, version), |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, f64>(4)?,
                r.get::<_, f64>(5)?,
                r.get::<_, String>(6)?,
            ))
        })
        .map_err(|e| e.to_string())?;
    for row in rows {
        let (id, name, kind, asc, x, y, stats) = row.map_err(|e| e.to_string())?;
        let stats: Vec<String> = serde_json::from_str(&stats).unwrap_or_default();
        tree.insert(id, RadiusNode { id, x, y, kind, asc: asc.is_some(), name, stats });
    }
    let allocated: HashSet<i64> = ["hashes", "hashes_ex"]
        .iter()
        .flat_map(|k| character["passives"][*k].as_array().cloned().unwrap_or_default())
        .filter_map(|v| v.as_i64())
        .collect();
    let mut jewels = vec![];
    for (it, mods) in candidates {
        let Some(x) = it["x"].as_i64() else { continue };
        let Some(&socket) = slots.get(x as usize) else { continue };
        let name = it["name"].as_str().filter(|s| !s.is_empty()).or(it["typeLine"].as_str()).unwrap_or("Jewel");
        let Some((radius, radius_min)) = jewel_radius(character, it, x, game) else {
            result.radius_jewels.push(RadiusJewelInfo {
                socket,
                item_name: name.to_string(),
                rules: vec![],
                nodes_changed: 0,
                unhandled: vec!["unknown radius (no jewel_data / Radius)".into()],
            });
            continue;
        };
        jewels.push(RadiusJewel {
            item_id: it["id"].as_str().unwrap_or_default().to_string(),
            item_name: name.to_string(),
            socket,
            radius,
            radius_min,
            mods,
        });
    }
    apply_to(&jewels, &tree, &allocated, result);
    Ok(())
}

// ---------------------------------------------------------------- testes

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn parses_attribute_transform() {
        let p = parse_radius_mods(&s(&["Strength from Passives in Radius is Transformed to Dexterity"]));
        assert_eq!(p.rules, vec![Rule::Attribute { from: "Strength".into(), to: "Dexterity".into() }]);
        assert!(p.unhandled.is_empty());
    }

    #[test]
    fn attribute_transform_lines() {
        let rules = parse_radius_mods(&s(&["Strength from Passives in Radius is Transformed to Dexterity"])).rules;
        let out = transform_lines(&rules, &s(&["+10 to Strength", "5% increased Damage"])).unwrap();
        assert_eq!(out, s(&["+10 to Dexterity", "5% increased Damage"]));
        let out = transform_lines(&rules, &s(&["+10 to Strength and Dexterity"])).unwrap();
        assert_eq!(out, s(&["+20 to Dexterity"]));
        let out = transform_lines(&rules, &s(&["+5 to all Attributes"])).unwrap();
        assert_eq!(out, s(&["+10 to Dexterity", "+5 to Intelligence"]));
        assert!(transform_lines(&rules, &s(&["+10 to Intelligence"])).is_none());
        // % increased Strength não é BASE → não muda.
        assert!(transform_lines(&rules, &s(&["4% increased Strength"])).is_none());
    }

    #[test]
    fn cold_steel_swaps_without_looping() {
        let rules = parse_radius_mods(&s(&[
            "Increases and Reductions to Physical Damage in Radius are Transformed to apply to Cold Damage",
            "Increases and Reductions to Cold Damage in Radius are Transformed to apply to Physical Damage",
        ]))
        .rules;
        let out = transform_lines(
            &rules,
            &s(&["12% increased Physical Damage with Axes", "10% increased Cold Damage", "8% increased Damage"]),
        )
        .unwrap();
        assert_eq!(
            out,
            s(&["12% increased Cold Damage with Axes", "10% increased Physical Damage", "8% increased Damage"])
        );
    }

    #[test]
    fn fireborn_other_damage_types() {
        let p = parse_radius_mods(&s(&[
            "Increases and Reductions to other Damage Types in Radius are Transformed to apply to Fire Damage",
        ]));
        match &p.rules[0] {
            Rule::IncTransform { from, to, .. } => {
                assert_eq!(to, "Fire Damage");
                assert!(from.contains(&"Chaos Damage".to_string()));
                assert!(!from.contains(&"Fire Damage".to_string()));
            }
            r => panic!("{r:?}"),
        }
        let out = transform_lines(&p.rules, &s(&["16% increased Lightning Damage", "16% increased Fire Damage"])).unwrap();
        assert_eq!(out, s(&["16% increased Fire Damage", "16% increased Fire Damage"]));
    }

    #[test]
    fn scaled_transforms_with_exact_concepts() {
        let rules = parse_radius_mods(&s(&[
            "Increases and Reductions to Life in Radius are Transformed to apply to Mana at 200% of their value",
        ]))
        .rules;
        assert_eq!(
            transform_lines(&rules, &s(&["8% increased maximum Life"])).unwrap(),
            s(&["16% increased maximum Mana"])
        );
        // Regeneração de vida NÃO é «Life» INC (PoB: só o mod Life).
        assert!(transform_lines(&rules, &s(&["10% increased Life Regeneration rate"])).is_none());
        let rules = parse_radius_mods(&s(&[
            "Increases and Reductions to Energy Shield in Radius are Transformed to apply to Armour at 200% of their value",
        ]))
        .rules;
        assert_eq!(
            transform_lines(&rules, &s(&["6% increased maximum Energy Shield"])).unwrap(),
            s(&["12% increased Armour"])
        );
    }

    #[test]
    fn lioneyes_fall_melee_to_bow() {
        let rules = parse_radius_mods(&s(&["Melee and Melee Weapon Type modifiers in Radius are Transformed to Bow Modifiers"])).rules;
        assert_eq!(rules, vec![Rule::MeleeToBow]);
        let out = transform_lines(
            &rules,
            &s(&["8% increased Physical Damage with Axes", "10% increased Melee Damage", "+1 to Maximum Life"]),
        )
        .unwrap();
        assert_eq!(out[0], "8% increased Physical Damage with Bows");
        assert_eq!(out[1], "10% increased Damage with Bows");
        assert_eq!(out[2], "+1 to Maximum Life");
    }

    #[test]
    fn replace_and_nothing_and_markup() {
        let p = parse_radius_mods(&s(&[
            "[Notable|Notable] Passive Skills in Radius are Transformed to instead grant: 10% increased Mana Cost of Skills and 20% increased Spell Damage",
        ]));
        assert_eq!(
            p.rules,
            vec![Rule::ReplaceWith {
                filter: NodeFilter::Notable,
                stats: s(&["10% increased Mana Cost of Skills", "20% increased Spell Damage"])
            }]
        );
        let p = parse_radius_mods(&s(&["Small Passive Skills in Radius grant nothing"]));
        assert_eq!(p.rules, vec![Rule::ReplaceWith { filter: NodeFilter::Small, stats: vec![] }]);
    }

    #[test]
    fn ignores_lines_handled_elsewhere_and_reports_unknown() {
        let p = parse_radius_mods(&s(&[
            "Passives in radius are Conquered by the Vaal",
            "Passive Skills in Radius of [elemental_equilibrium1177|Elemental Equilibrium] can be Allocated\nwithout being connected to your tree\nPassage",
            "[SmallPassive|Small Passive] Skills in Radius also grant +8 to maximum Mana",
            "15% increased Effect of [SmallPassive|Small Passive] Skills in Radius",
            "Upgrades Radius to Medium",
            "With at least 40 Dexterity in Radius, Barrage fires an additional Projectile",
        ]));
        assert!(p.rules.is_empty());
        assert_eq!(p.unhandled, s(&["With at least 40 Dexterity in Radius, Barrage fires an additional Projectile"]));
    }

    #[test]
    fn conditional_grant_and_per_attribute_parse() {
        let p = parse_radius_mods(&s(&[
            "Passives granting Cold Resistance or all Elemental Resistances in Radius also grant 4% increased Cold Damage",
            "Passives granting Lightning Resistance or all Elemental Resistances in Radius also grant an equal chance to gain a Power Charge on Kill",
            "+3% to Critical Strike Multiplier per 10 Strength on Unallocated Passives in Radius",
            "-1 Strength per 1 Strength on Allocated Passives in Radius",
        ]));
        assert_eq!(p.rules.len(), 3);
        assert_eq!(p.unhandled.len(), 1);
        assert!(matches!(&p.rules[1], Rule::PerAttribute { allocated: false, per, .. } if *per == 10.0));
        assert!(matches!(&p.rules[2], Rule::PerAttribute { allocated: true, .. }));
    }

    fn node(id: i64, x: f64, kind: &str, stats: &[&str]) -> RadiusNode {
        RadiusNode { id, x, y: 0.0, kind: kind.into(), asc: false, name: format!("n{id}"), stats: s(stats) }
    }

    fn tree(nodes: Vec<RadiusNode>) -> HashMap<i64, RadiusNode> {
        nodes.into_iter().map(|n| (n.id, n)).collect()
    }

    fn jewel(mods: &[&str]) -> RadiusJewel {
        RadiusJewel {
            item_id: "J1".into(),
            item_name: "Test Jewel".into(),
            socket: 1,
            radius: 1200.0,
            radius_min: 0.0,
            mods: s(mods),
        }
    }

    #[test]
    fn apply_respects_radius_and_existing_timeless_override() {
        let t = tree(vec![
            node(1, 0.0, "jewel_socket", &[]),
            node(2, 500.0, "normal", &["+10 to Strength"]),
            node(3, 1100.0, "notable", &["+20 to Strength", "4% increased Damage"]),
            node(4, 2000.0, "normal", &["+10 to Strength"]), // fora do raio
            node(5, 600.0, "notable", &["+30 to Strength"]),
        ]);
        let mut r = TimelessResult::default();
        // Nó 5 já convertido por Timeless → o raio parte das stats convertidas.
        r.overrides.insert(
            5,
            NodeOverride {
                name: "Timeless Notable".into(),
                stats: s(&["+40 to Strength"]),
                added: vec![],
                replaced: true,
                icon: Some("legion/x.png".into()),
                kind: Some("notable".into()),
            },
        );
        apply_to(
            &[jewel(&["Strength from Passives in Radius is Transformed to Intelligence"])],
            &t,
            &HashSet::new(),
            &mut r,
        );
        assert_eq!(r.overrides[&2].stats, s(&["+10 to Intelligence"]));
        assert_eq!(r.overrides[&3].stats, s(&["+20 to Intelligence", "4% increased Damage"]));
        assert!(!r.overrides.contains_key(&4));
        let o5 = &r.overrides[&5];
        assert_eq!(o5.stats, s(&["+40 to Intelligence"]));
        assert_eq!(o5.name, "Timeless Notable");
        assert_eq!(o5.icon.as_deref(), Some("legion/x.png"));
        assert_eq!(r.radius_jewels[0].nodes_changed, 3);
        assert_eq!(r.radius_nodes[&2], "Test Jewel");
    }

    #[test]
    fn unnatural_instinct_extra_lines() {
        let t = tree(vec![
            node(1, 0.0, "jewel_socket", &[]),
            node(2, 500.0, "normal", &["+10 to Dexterity"]),
            node(3, 600.0, "normal", &["5% increased Attack Speed"]),
            node(4, 700.0, "notable", &["+30 to Dexterity"]),
        ]);
        let mut r = TimelessResult::default();
        let alloc: HashSet<i64> = [1, 2].into_iter().collect();
        apply_to(
            &[jewel(&[
                "Allocated Small Passive Skills in Radius grant nothing",
                "Grants all bonuses of Unallocated Small Passive Skills in Radius",
            ])],
            &t,
            &alloc,
            &mut r,
        );
        assert!(r.overrides[&2].stats.is_empty());
        assert!(r.overrides[&3].stats.is_empty());
        assert!(!r.overrides.contains_key(&4));
        assert_eq!(r.radius_extra[0].lines, s(&["5% increased Attack Speed"]));
    }

    #[test]
    fn per_attribute_counts_allocated() {
        let t = tree(vec![
            node(1, 0.0, "jewel_socket", &[]),
            node(2, 500.0, "normal", &["+10 to Strength"]),
            node(3, 600.0, "notable", &["+25 to Strength"]),
            node(4, 700.0, "normal", &["+10 to Strength"]),
        ]);
        let mut r = TimelessResult::default();
        let alloc: HashSet<i64> = [1, 2, 3].into_iter().collect();
        apply_to(
            &[jewel(&[
                "-1 Strength per 1 Strength on Allocated Passives in Radius",
                "+3% to Critical Strike Multiplier per 10 Strength on Unallocated Passives in Radius",
            ])],
            &t,
            &alloc,
            &mut r,
        );
        assert_eq!(
            r.radius_extra[0].lines,
            s(&["-35 to Strength", "+3% to Critical Strike Multiplier"])
        );
        assert!(r.overrides.is_empty());
    }

    #[test]
    fn conditional_grant_applies_to_matching_nodes() {
        let t = tree(vec![
            node(1, 0.0, "jewel_socket", &[]),
            node(2, 500.0, "normal", &["+12% to Cold Resistance"]),
            node(3, 600.0, "normal", &["+10 to Strength"]),
        ]);
        let mut r = TimelessResult::default();
        apply_to(
            &[jewel(&["Passives granting Cold Resistance or all Elemental Resistances in Radius also grant 4% increased Cold Damage"])],
            &t,
            &HashSet::new(),
            &mut r,
        );
        assert_eq!(r.overrides[&2].stats, s(&["+12% to Cold Resistance", "4% increased Cold Damage"]));
        assert!(!r.overrides.contains_key(&3));
    }

    /// Integração: ChillieBlock (user DB) com a Impossible Escape trocada por
    /// mods «Transformed…» + Glorious Vanity real → o Timeless continua e o
    /// raio aplica-se por cima.
    #[test]
    #[ignore = "requer user DB (~/.local/share/...) + gamedata.db no disco"]
    fn chillieblock_injected_transform_jewel() {
        let home = std::path::PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
        let user_path = home.join(".local/share/com.exilepanel.app/exilepanel.db");
        let game_path =
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../src-tauri/resources/gamedata.db");
        if !user_path.exists() || !game_path.exists() {
            return;
        }
        let user = Connection::open(&user_path).unwrap();
        let game = Connection::open(&game_path).unwrap();
        let raw: String = user
            .query_row("SELECT data FROM characters WHERE game='poe1' AND name='ChillieBlock'", [], |r| r.get(0))
            .expect("ChillieBlock");
        let mut data: JsonValue = serde_json::from_str(&raw).unwrap();
        let version: String = game
            .query_row(
                "SELECT tree_version FROM passive_tree_versions WHERE game='poe1' AND is_latest=1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        for j in data["jewels"].as_array_mut().unwrap() {
            if j["x"].as_i64() == Some(4) {
                j["name"] = "Injected Transform".into();
                j["explicitMods"] = serde_json::json!([
                    "Dexterity from Passives in Radius is Transformed to Intelligence",
                    "Increases and Reductions to Life in Radius are Transformed to apply to Mana at 200% of their value"
                ]);
            }
        }
        let r = crate::timeless::compute(&game, &crate::timeless::LutCache::default(), "poe1", &version, &data).unwrap();
        assert!(r.overrides.contains_key(&39085), "Glorious Vanity continua a converter o EE");
        assert_eq!(r.radius_jewels.len(), 1);
        let info = &r.radius_jewels[0];
        eprintln!("radius jewel: {info:?}");
        for (nid, j) in &r.radius_nodes {
            eprintln!("  {nid} ({j}): {:?}", r.overrides[nid].stats);
            assert!(!r.overrides[nid].stats.iter().any(|l| l.ends_with("to Dexterity")));
        }
        assert_eq!(info.nodes_changed, r.radius_nodes.len());
        // Nós reais perto do socket 60735 (raio 960).
        assert_eq!(r.overrides[&14292].stats, s(&["+10 to Intelligence"]));
        assert_eq!(r.overrides[&9206].stats, s(&["12% increased maximum Mana"]));
        assert_eq!(r.overrides[&19858].stats, s(&["20% increased maximum Mana", "30% increased Flask Recovery rate"]));
        assert!(!r.radius_nodes.contains_key(&63251)); // 978 > 960
    }

    #[test]
    fn ring_radius_min_excludes_inner() {
        let t = tree(vec![
            node(1, 0.0, "jewel_socket", &[]),
            node(2, 500.0, "normal", &["+10 to Strength"]),
            node(3, 1000.0, "normal", &["+10 to Strength"]),
        ]);
        let mut r = TimelessResult::default();
        let mut j = jewel(&["Strength from Passives in Radius is Transformed to Dexterity"]);
        j.radius_min = 800.0;
        apply_to(&[j], &t, &HashSet::new(), &mut r);
        assert!(!r.overrides.contains_key(&2));
        assert!(r.overrides.contains_key(&3));
    }
}
