// Configuração da personagem (2026-10-23) — a tab Configuration do PoB.
//
// As opções vêm do Admin (`config_options`, ConfigOptions.lua corrido no
// próprio PoB): rótulo, tipo, lista, defaults, condições de visibilidade e os
// mods que cada `apply()` gera (`$slot` = valor posto). Aqui:
//   - valores efetivos (ConfigTab.lua): o que o utilizador pôs, senão o
//     default (`defaultState` / `list[defaultIndex]`); os números sem valor
//     usam o placeholder (`defaultPlaceholderState`, ou o que o tipo de boss
//     pôs pro nível do inimigo — `placeholdersByLevel`);
//   - `apply` (`BuildModList`): mods pro ModDb do jogador e do inimigo;
//   - visibilidade (`Calcs.lua` "conditionsUsed"... + ConfigTab `shownFuncs`):
//     uma opção aparece se todas as condições `if*` batem (cada lista = "alguma").
use super::mods::ModDb;
use super::QueryRowCached;
use serde::Serialize;
use serde_json::{json, Value as JsonValue};
use std::collections::{HashMap, HashSet};

pub struct Options {
    pub list: Vec<JsonValue>,
    // Vars da secção "Quest Rewards" (cabeçalho `{section}` seguido das
    // opções, até à secção seguinte).
    pub quest_vars: HashSet<String>,
}

// A secção "Quest Rewards" (recompensas de quest da campanha) é aplicada como
// no PoB: os `Stat` são checks default-on (ex. Act 4 Eye of Hinekora Silent
// Hall = 5% increased Maximum Mana), as `Options` são listas default "Nothing"
// e a escolhida vem no var guardado pelo PoB. Uma só fonte: o import da API
// da GGG já traz as recompensas como linhas `quest` da personagem; com elas a
// secção não se aplica (`apply`, `skip_quests`). Builds do PoB (sem linhas
// `quest`) continuam a usar a Configuração.
// Estático por jogo (lista de opções do Admin, ~JSON grande) — era relido e
// re-parsed em cada cálculo (~1,9 s no samply). Cache limpa com o resto.
static OPTIONS_CACHE: std::sync::OnceLock<std::sync::Mutex<HashMap<String, std::sync::Arc<Options>>>> = std::sync::OnceLock::new();

pub fn clear_cache() {
    if let Some(c) = OPTIONS_CACHE.get() {
        c.lock().unwrap().clear();
    }
}

pub fn load(game_db: &rusqlite::Connection, game: &str) -> std::sync::Arc<Options> {
    let cache = OPTIONS_CACHE.get_or_init(|| std::sync::Mutex::new(HashMap::new()));
    if let Some(o) = cache.lock().unwrap().get(game) {
        return o.clone();
    }
    let o = std::sync::Arc::new(load_uncached(game_db, game));
    cache.lock().unwrap().insert(game.to_string(), o.clone());
    o
}

fn load_uncached(game_db: &rusqlite::Connection, game: &str) -> Options {
    let list: Vec<JsonValue> = game_db
        .prepare_cached("SELECT data FROM config_options WHERE game = ?1 ORDER BY idx")
        .and_then(|mut st| {
            st.query_map([game], |r| r.get::<_, String>(0))
                .map(|rows| rows.flatten().filter_map(|s| serde_json::from_str(&s).ok()).collect::<Vec<JsonValue>>())
        })
        .unwrap_or_default();
    let mut quest_vars = HashSet::new();
    let mut section = "";
    for o in &list {
        if let (Some(sec), None) = (o["section"].as_str(), o.get("var")) {
            section = sec;
        } else if let Some(var) = o["var"].as_str().filter(|_| section == "Quest Rewards") {
            quest_vars.insert(var.to_string());
        }
    }
    Options { list, quest_vars }
}

// O que o utilizador pôs (JSON {var: valor}), guardado por personagem.
pub fn load_input(conn: &rusqlite::Connection, game: &str, name: &str) -> HashMap<String, JsonValue> {
    conn.query_row_c(
        "SELECT input FROM character_config WHERE game = ?1 AND character = ?2",
        (game, name),
        |r| r.get::<_, String>(0),
    )
    .ok()
    .and_then(|s| serde_json::from_str(&s).ok())
    .unwrap_or_default()
}

/// Grava uma opção da Configuração da personagem (`character_config.input`,
/// JSON var → valor). `value` None/null remove a opção (volta ao automático /
/// default); `var` vazio limpa tudo. Igual ao comando da app Tauri.
pub fn save_input(
    conn: &rusqlite::Connection,
    game: &str,
    name: &str,
    var: &str,
    value: Option<JsonValue>,
) -> Result<(), String> {
    let mut input: serde_json::Map<String, JsonValue> = conn
        .query_row(
            "SELECT input FROM character_config WHERE game = ?1 AND character = ?2",
            (game, name),
            |r| r.get::<_, String>(0),
        )
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    if var.is_empty() {
        input.clear();
    } else {
        match value {
            Some(v) if !v.is_null() => {
                input.insert(var.to_string(), v);
            }
            _ => {
                input.remove(var);
            }
        }
    }
    conn.execute(
        "INSERT INTO character_config (game, character, input) VALUES (?1, ?2, ?3)
         ON CONFLICT(game, character) DO UPDATE SET input = excluded.input",
        (game, name, JsonValue::Object(input).to_string()),
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

// Valores automáticos (var → valor, motivo): o que a build tem liga a
// opção sozinha (ex. Charged Staff gasta Power Charges → "usePowerCharges").
// O que o utilizador pôs manda sempre.
pub type Auto = HashMap<String, (JsonValue, String)>;

/// Escolhas da personagem que a API da GGG dá (`character_choices`, ligadas no
/// import): bandit e pantheon (PoE1) → valores automáticos da Configuração,
/// como o ImportTab do PoB. O que o utilizador pôs continua a mandar. Só entra
/// um valor que exista na lista da opção (o PoB usa os mesmos nomes; o bandit
/// "Eramir" da API = matou todos = `None`).
pub fn choices_auto(conn: &rusqlite::Connection, game: &str, name: &str, opts: &Options, auto: &mut Auto) {
    let Ok(mut st) = conn.prepare_cached("SELECT kind, value FROM character_choices WHERE game = ?1 AND character = ?2") else {
        return;
    };
    let Ok(rows) = st.query_map((game, name), |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))) else {
        return;
    };
    for (kind, value) in rows.flatten() {
        let (var, value) = match kind.as_str() {
            "bandit_choice" => ("bandit", if value == "Eramir" { "None".to_string() } else { value }),
            "pantheon_major" => ("pantheonMajorGod", value),
            "pantheon_minor" => ("pantheonMinorGod", value),
            _ => continue,
        };
        let known = opts.list.iter().any(|o| {
            o["var"] == var && o["list"].as_array().is_some_and(|l| l.iter().any(|x| x["val"] == value.as_str()))
        });
        if known && !auto.contains_key(var) {
            auto.insert(var.into(), (JsonValue::String(value), "imported from the character (API)".into()));
        }
    }
}

/// Motivo dos valores automáticos das recompensas de quest (UI traduz).
pub const QUEST_AUTO_REASON: &str = "from the character's quest rewards (API) — change it to override";

fn norm_line(s: &str) -> String {
    squash_ws(s).to_lowercase()
}

/// Linhas de stat que um valor de uma opção de quest representa: numa lista,
/// o próprio valor (linhas separadas por `\n`); num check ligado, o tooltip
/// sem a 1.ª linha (o nome da recompensa). Normalizadas (espaços, maiúsculas).
pub fn quest_value_lines(o: &JsonValue, val: &JsonValue) -> Vec<String> {
    let text = match (o["type"].as_str(), val) {
        (Some("list"), JsonValue::String(s)) if s != "None" => s.clone(),
        (Some("check"), v) if truthy(v) => match o["tooltip"].as_str().and_then(|t| t.split_once('\n')) {
            Some((_, rest)) => rest.to_string(),
            None => return vec![],
        },
        _ => return vec![],
    };
    text.lines().map(norm_line).filter(|l| !l.is_empty()).collect()
}

/// Recompensas de quest da API (linhas `quest` da personagem) → valores
/// automáticos das opções "Quest Rewards": numa lista, a entrada cujas linhas
/// estão todas nas da API (senão "None", se existir); num check, ligado se as
/// suas linhas estão na API. O que o utilizador pôs continua a mandar.
pub fn quests_auto(opts: &Options, quest_texts: &[String], auto: &mut Auto) {
    if quest_texts.is_empty() {
        return;
    }
    let have: HashSet<String> = quest_texts.iter().map(|t| norm_line(t)).collect();
    let all_in = |lines: &[String]| !lines.is_empty() && lines.iter().all(|l| have.contains(l));
    for o in &opts.list {
        let Some(var) = o["var"].as_str().filter(|v| opts.quest_vars.contains(*v)) else { continue };
        if auto.contains_key(var) {
            continue;
        }
        let v = match o["type"].as_str() {
            Some("list") => {
                let list = o["list"].as_array().cloned().unwrap_or_default();
                match list.iter().find(|x| all_in(&quest_value_lines(o, &x["val"]))) {
                    Some(x) => x["val"].clone(),
                    None if list.iter().any(|x| x["val"] == "None") => JsonValue::String("None".into()),
                    None => continue,
                }
            }
            Some("check") => JsonValue::Bool(all_in(&quest_value_lines(o, &JsonValue::Bool(true)))),
            _ => continue,
        };
        auto.insert(var.into(), (v, QUEST_AUTO_REASON.into()));
    }
}

/// Linhas `quest` da API que as opções de quest postas pelo utilizador
/// substituem (as do valor automático, derivado da personagem): saem do
/// cálculo e entra a escolha da Configuração, sem contar duas vezes.
pub fn quest_overridden_lines(opts: &Options, v: &Values) -> Vec<String> {
    let mut out = vec![];
    for o in &opts.list {
        let Some(var) = o["var"].as_str().filter(|v| opts.quest_vars.contains(*v)) else { continue };
        if !v.user.contains_key(var) {
            continue;
        }
        if let Some((derived, _)) = v.auto.get(var) {
            out.extend(quest_value_lines(o, derived));
        }
    }
    out
}

/// Normalização das linhas de quest (para comparar com `quest_overridden_lines`).
pub fn quest_line_key(text: &str) -> String {
    norm_line(text)
}

pub struct Values {
    pub auto: Auto,
    // Valor efetivo por var (input ou default).
    pub input: HashMap<String, JsonValue>,
    pub placeholder: HashMap<String, JsonValue>,
    // O que o utilizador pôs mesmo (pra UI distinguir de default).
    pub user: HashMap<String, JsonValue>,
    pub enemy_level: f64,
}

fn is_number_kind(k: &str) -> bool {
    matches!(k, "count" | "countAllowZero" | "integer" | "float")
}

fn truthy(v: &JsonValue) -> bool {
    !matches!(v, JsonValue::Null | JsonValue::Bool(false))
}

pub fn values(opts: &Options, user: HashMap<String, JsonValue>, auto: &Auto, char_level: f64, max_enemy_level: f64) -> Values {
    let mut input: HashMap<String, JsonValue> = HashMap::new();
    let mut placeholder: HashMap<String, JsonValue> = HashMap::new();
    for o in &opts.list {
        let Some(var) = o["var"].as_str() else { continue };
        let def = if let Some(i) = o["defaultIndex"].as_u64() {
            o["list"].get(i as usize - 1).map(|x| x["val"].clone())
        } else {
            o.get("defaultState").cloned()
        };
        if let Some(d) = def.filter(|d| !d.is_null()) {
            input.insert(var.into(), d);
        }
        if let Some(p) = o.get("defaultPlaceholderState").filter(|p| !p.is_null()) {
            placeholder.insert(var.into(), p.clone());
        }
    }
    for (k, (v, _)) in auto {
        input.insert(k.clone(), v.clone());
    }
    for (k, v) in &user {
        if v.is_null() {
            input.remove(k);
        } else {
            input.insert(k.clone(), v.clone());
        }
    }
    // Valor de lista que só difere nos espaços (o XML do PoB normaliza os
    // atributos: "…Gained\n\t+1 Charm Slot" chega "…Gained  +1 Charm Slot")
    // → o valor da lista tal como está no Admin.
    for o in &opts.list {
        let (Some(var), Some(list)) = (o["var"].as_str(), o["list"].as_array()) else { continue };
        let Some(JsonValue::String(cur)) = input.get(var) else { continue };
        if list.iter().any(|x| x["val"].as_str() == Some(cur.as_str())) {
            continue;
        }
        let want = squash_ws(cur);
        if let Some(val) = list.iter().find(|x| x["val"].as_str().is_some_and(|s| squash_ws(s) == want)) {
            input.insert(var.into(), val["val"].clone());
        }
    }
    // Nível do inimigo (ConfigTab `UpdateLevel`): o posto, senão o que o tipo
    // de boss fixa (placeholder por nível do Admin), senão o da personagem.
    let user_level = input.get("enemyLevel").and_then(|v| v.as_f64()).filter(|v| *v > 0.);
    let mut fixed_level = None;
    for o in &opts.list {
        let (Some(var), Some(apply)) = (o["var"].as_str(), o.get("apply")) else { continue };
        if o["type"] != "list" {
            continue;
        }
        let Some(rec) = input.get(var).and_then(|v| apply.get(val_key(v))) else { continue };
        if let Some(by) = rec.get("placeholdersByLevel") {
            // O Admin correu o PoB com a personagem em cada nível: se o tipo de
            // boss fixa o nível do inimigo (PoE1 Pinnacle = 84, Uber = 85 em
            // qualquer nível), o placeholder do NOSSO nível é numérico; sem
            // fixar (Boss normal) é "" e fica o da personagem. Antes lia-se o
            // `placeholders` (corrido a 84) e o 84 era tomado por sentinela →
            // Pinnacle caía no nível da personagem (F1: ChillieBlock 79 ≠ 84).
            let key = (char_level as i64).clamp(1, max_enemy_level as i64).to_string();
            let at = by.get(&key).or_else(|| {
                by.as_object().and_then(|m| m.iter().filter_map(|(k, v)| Some((k.parse::<i64>().ok()?, v))).max_by_key(|x| x.0).map(|x| x.1))
            });
            if let Some(l) = at.and_then(|p| p["enemyLevel"].as_f64()) {
                fixed_level = Some(l);
            }
        }
    }
    let enemy_level = user_level.or(fixed_level).unwrap_or(char_level).clamp(1., max_enemy_level);
    let lkey = (enemy_level as i64).to_string();
    for o in &opts.list {
        let (Some(var), Some(apply)) = (o["var"].as_str(), o.get("apply")) else { continue };
        if o["type"] != "list" {
            continue;
        }
        let Some(rec) = input.get(var).and_then(|v| apply.get(val_key(v))) else { continue };
        let pl = rec.get("placeholdersByLevel").and_then(|p| p.get(&lkey)).unwrap_or(&rec["placeholders"]);
        if let Some(m) = pl.as_object() {
            for (k, v) in m {
                // "" = sem placeholder.
                if v.as_str() == Some("") {
                    placeholder.remove(k);
                } else {
                    placeholder.insert(k.clone(), v.clone());
                }
            }
        }
        if let Some(m) = rec.get("selects").and_then(|s| s.as_object()) {
            for (k, v) in m {
                input.insert(k.clone(), v.clone());
            }
        }
    }
    Values { auto: auto.clone(), input, placeholder, user, enemy_level }
}

fn squash_ws(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

// As chaves de `apply` das listas são o valor em texto.
fn val_key(v: &JsonValue) -> String {
    match v {
        JsonValue::String(s) => s.clone(),
        other => other.to_string(),
    }
}

// Valor de número a aplicar (ConfigTab: input, senão placeholder; `count` a 0
// não aplica).
fn number(o: &JsonValue, v: &Values) -> Option<f64> {
    let var = o["var"].as_str()?;
    let kind = o["type"].as_str()?;
    let pick = |m: &HashMap<String, JsonValue>| {
        m.get(var).and_then(|x| x.as_f64().or_else(|| x.as_str()?.trim().parse().ok()))
    };
    let n = pick(&v.input).or_else(|| pick(&v.placeholder))?;
    (n != 0. || kind != "count").then_some(n)
}

pub struct Applied {
    pub notes: Vec<String>,
}

// `BuildModList`: os mods das opções ligadas pro jogador (`db`) e o inimigo.
// `skip_quests`: a personagem já tem as recompensas de quest (linhas `quest`
// da API) → a secção "Quest Rewards" não conta outra vez.
pub fn apply(opts: &Options, v: &Values, db: &mut ModDb, skip_quests: bool) -> Applied {
    let mut notes = vec![];
    for o in &opts.list {
        let (Some(var), Some(kind), Some(apply)) = (o["var"].as_str(), o["type"].as_str(), o.get("apply")) else {
            continue;
        };
        // Com linhas `quest` da API, só conta a opção que o utilizador pôs
        // (override; as linhas da API que ela substitui saem do cálculo).
        if skip_quests && opts.quest_vars.contains(var) && !v.user.contains_key(var) {
            continue;
        }
        let label = o["label"].as_str().unwrap_or(var).trim_end_matches(':').trim_end_matches('?');
        let source = format!("Config: {label}");
        let (rec, slot): (&JsonValue, Option<f64>) = match kind {
            "check" => {
                if !v.input.get(var).is_some_and(truthy) {
                    continue;
                }
                (apply, None)
            }
            "list" => {
                let Some(r) = v.input.get(var).and_then(|x| apply.get(val_key(x))) else { continue };
                (r, None)
            }
            k if is_number_kind(k) => {
                let Some(n) = number(o, v) else { continue };
                if o.get("dynamic").is_some() {
                    if !v.user.contains_key(var) {
                        continue;
                    }
                    notes.push(format!("Configuration \"{label}\" not applied yet (special calculation)."));
                    continue;
                }
                (apply, Some(n))
            }
            _ => continue,
        };
        let values = slot.map(|n| vec![n]).unwrap_or_default();
        let mut skipped = vec![];
        for (key, enemy) in [("mods", false), ("enemy", true)] {
            for m in rec[key].as_array().into_iter().flatten() {
                add(db, m, &values, &source, enemy, &mut skipped);
            }
        }
        if v.user.contains_key(var) {
            notes.extend(skipped.into_iter().map(|n| format!("Configuration \"{label}\": mod {n} not supported yet.")));
        }
    }
    Applied { notes }
}

fn add(db: &mut ModDb, m: &JsonValue, values: &[f64], source: &str, enemy: bool, notes: &mut Vec<String>) {
    let (Some(name), Some(kind)) = (m["name"].as_str(), m["type"].as_str()) else { return };
    let tags = super::mods::resolve_tags(&m["tags"], values, None, 0).unwrap_or_default();
    let value = match &m["value"] {
        JsonValue::Bool(b) => {
            if !b {
                return;
            }
            1.
        }
        other => match super::eval(other, values) {
            Some(x) => x,
            // LIST (SkillData, MinionModifier...) ainda não.
            None => {
                notes.push(format!("{name} ({kind})"));
                return;
            }
        },
    };
    let flags = m["flags"].as_i64().unwrap_or(0);
    let kw = m["keywordFlags"].as_i64().unwrap_or(0);
    let target = if enemy {
        match db.enemy.as_deref_mut() {
            Some(e) => e,
            None => return,
        }
    } else {
        db
    };
    if m.get("replace").is_some() {
        target.retain_mods(|x| !(x.name == name && x.kind == kind && x.source == source));
    }
    target.add_tagged(name, kind, value, source, flags, kw, 0, tags);
}

// O que o build usa (Calcs.lua "conditionsUsed"...), pra visibilidade.
#[derive(Default)]
pub struct Used {
    pub conditions: HashSet<String>,
    pub enemy_conditions: HashSet<String>,
    pub multipliers: HashSet<String>,
    pub enemy_multipliers: HashSet<String>,
    pub per_stats: HashSet<String>,
    pub enemy_per_stats: HashSet<String>,
    pub tag_types: HashSet<String>,
    pub mods: HashSet<String>,
    pub skills: HashSet<String>,
    pub skill_types: HashSet<String>,
    // Flags das skills (baseFlags) + mods FLAG das skills (`ifFlag`).
    pub flags: HashSet<String>,
    pub skill_data: HashSet<String>,
    // Condições negadas ("while not at maximum Rage") → fonte do 1º mod.
    pub neg_conditions: HashMap<String, String>,
}

fn vars(t: &JsonValue, one: &str, list: &str) -> Vec<String> {
    match t.get(list).and_then(|l| l.as_array()) {
        Some(a) => a.iter().filter_map(|v| v.as_str().map(String::from)).collect(),
        None => t[one].as_str().map(|s| vec![s.to_string()]).unwrap_or_default(),
    }
}

impl Used {
    // `addModTags` (jogador) ou o ciclo do enemyDB (`enemy`).
    pub fn scan(&mut self, mods: &[super::mods::Mod], enemy: bool) {
        for m in mods {
            if m.source == "Base" || m.source.starts_with("Config:") {
                continue;
            }
            if !enemy {
                self.mods.insert(m.name.clone());
            }
            if m.name.to_lowercase().contains("ignite") || m.name.to_lowercase().contains("burning") {
                self.enemy_conditions.extend(["Ignited".to_string(), "Burning".to_string()]);
            }
            if m.name.to_lowercase().contains("freeze") || m.name.to_lowercase().contains("frozen") {
                self.enemy_conditions.insert("Frozen".into());
            }
            for t in &m.tags {
                let ty = t["type"].as_str().unwrap_or("");
                if !enemy {
                    self.tag_types.insert(ty.into());
                }
                let actor = t["actor"].as_str();
                match ty {
                    "IgnoreCond" => break,
                    "Condition" => {
                        if !enemy && t["neg"].as_bool() == Some(true) {
                            for v in vars(t, "var", "varList") {
                                self.neg_conditions.entry(v).or_insert_with(|| m.source.clone());
                            }
                        }
                        let out = if enemy { &mut self.enemy_conditions } else { &mut self.conditions };
                        out.extend(vars(t, "var", "varList"));
                    }
                    "ActorCondition" => {
                        if let Some(v) = t["var"].as_str() {
                            let to_enemy = if enemy { !matches!(actor, Some("enemy" | "player")) } else { actor == Some("enemy") };
                            if to_enemy {
                                self.enemy_conditions.insert(v.into());
                            } else {
                                self.conditions.insert(v.into());
                            }
                        }
                    }
                    "Multiplier" | "MultiplierThreshold" => {
                        let vs = vars(t, "var", "varList");
                        match (enemy, actor) {
                            (false, None) | (true, Some("enemy" | "player")) => self.multipliers.extend(vs),
                            (false, Some("enemy")) | (true, None) => self.enemy_multipliers.extend(vs),
                            _ => {}
                        }
                    }
                    "PerStat" | "StatThreshold" if !enemy => {
                        let vs = vars(t, "stat", "statList");
                        match actor {
                            None => self.per_stats.extend(vs),
                            Some("enemy") => self.enemy_per_stats.extend(vs),
                            _ => {}
                        }
                    }
                    _ => {}
                }
            }
        }
    }
}

#[derive(Debug, Serialize)]
pub struct OptionOut {
    pub var: Option<String>,
    pub section: Option<String>,
    #[serde(rename = "type")]
    pub kind: Option<String>,
    pub label: Option<String>,
    pub tooltip: Option<String>,
    pub list: JsonValue,
    // Valor efetivo (input ou default) e o que o utilizador pôs.
    pub value: JsonValue,
    pub user: JsonValue,
    pub placeholder: JsonValue,
    pub shown: bool,
    // Valor automático e porquê (null = nenhum).
    pub auto: JsonValue,
    pub auto_reason: Option<String>,
}

fn any_of(v: &JsonValue, f: impl Fn(&str) -> bool) -> bool {
    match v {
        JsonValue::Array(a) => a.iter().filter_map(|x| x.as_str()).any(f),
        JsonValue::String(s) => f(s),
        _ => true,
    }
}

// ConfigTab `shownFuncs` (minions ainda não, `ifNode` com os nós
// alocados).
fn shown(o: &JsonValue, v: &Values, used: &Used, nodes: &HashSet<i64>) -> bool {
    let Some(vis) = o.get("visible").and_then(|x| x.as_object()) else {
        return true;
    };
    if vis.get("legacy").is_some_and(truthy) {
        return false;
    }
    let var = o["var"].as_str().unwrap_or("");
    let imply = v.input.get(var).is_some_and(truthy)
        && (vis.get("implyCond").and_then(|c| c.as_str()).is_some_and(|c| used.conditions.contains(c))
            || vis.get("implyEnemyCond").and_then(|c| c.as_str()).is_some_and(|c| used.enemy_conditions.contains(c))
            || vis.get("implyCondList").and_then(|c| c.as_array()).is_some_and(|l| {
                l.iter().filter_map(|x| x.as_str()).any(|c| used.conditions.contains(c))
            }));
    for (k, val) in vis {
        let ok = match k.as_str() {
            "ifOption" => any_of(val, |x| v.input.get(x).is_some_and(truthy)),
            "ifCond" => imply || any_of(val, |x| used.conditions.contains(x)),
            "ifEnemyCond" => imply || any_of(val, |x| used.enemy_conditions.contains(x)),
            "ifMult" => any_of(val, |x| used.multipliers.contains(x)),
            "ifEnemyMult" => any_of(val, |x| used.enemy_multipliers.contains(x)),
            "ifStat" => any_of(val, |x| used.per_stats.contains(x) || used.enemy_multipliers.contains(x)),
            "ifEnemyStat" => any_of(val, |x| used.enemy_per_stats.contains(x)),
            "ifTagType" => any_of(val, |x| used.tag_types.contains(x)),
            "ifMod" => imply || any_of(val, |x| used.mods.contains(x)),
            "ifFlag" | "ifPlayerFlag" => any_of(val, |x| used.flags.contains(x)),
            "ifSkill" => any_of(val, |x| used.skills.contains(x)),
            "ifSkillType" => any_of(val, |x| used.skill_types.contains(x)),
            "ifSkillFlag" => any_of(val, |x| used.flags.contains(x)),
            "ifSkillData" => any_of(val, |x| used.skill_data.contains(x)),
            "ifNode" => match val {
                JsonValue::Array(a) => a.iter().filter_map(|x| x.as_i64()).any(|n| nodes.contains(&n)),
                JsonValue::Number(n) => n.as_i64().is_some_and(|n| nodes.contains(&n)),
                _ => true,
            },
            // Minions ainda não são calculados.
            "ifMinionCond" | "ifMinionFlag" | "ifGemFamily" => false,
            _ => true,
        };
        if !ok {
            return false;
        }
    }
    true
}

// Opções que a build liga sozinha (a Configuração do PoB não faz isto; o
// user pediu 2026-10-24): charges quando algum mod/buff conta "per X Charge"
// ou uma skill as gasta; Rage no máximo quando a build ganha Rage.
pub fn detect_auto(
    mods: &[super::mods::Mod],
    skills: &[(String, Vec<String>)],
    used: &Used,
    max_rage: Option<f64>,
    low_life: Option<String>,
) -> Auto {
    let mut out = Auto::new();
    // Low Life pela reserva (CalcDefence: `condList.LowLife`).
    if let Some(why) = low_life {
        out.insert("conditionLowLife".into(), (JsonValue::Bool(true), why));
    }
    for ch in ["Power", "Frenzy", "Endurance"] {
        // O auto liga quando a build GERA o charge — uma skill cria-o
        // (`Generates{ch}Charges`) ou um mod concede-o (`Grants`/`Gain{ch}Charge`) —
        // e NÃO quando só o gasta (ex. invocar totens via `SkillConsumes…`) nem
        // quando só conta "per Charge" (isso usa o charge, não o cria). Pedido do
        // user 2026-10-29: o totem consome Power Charges mas não os tem em cima
        // (o PoB mantém-nos a 0). O próprio PoB não tem auto — é toggle manual.
        let grants = [format!("Grants{ch}Charge"), format!("Gain{ch}Charge")];
        let by_mod = mods
            .iter()
            .find(|m| m.source != "Base" && grants.iter().any(|g| m.name.starts_with(g)));
        let gen = format!("Generates{ch}Charges");
        let by_skill = skills.iter().find(|(_, t)| t.iter().any(|x| *x == gen));
        let reason = match (by_skill, by_mod) {
            (Some((n, _)), _) => format!("{n} gera {ch} Charges"),
            (None, Some(m)) => format!("{} gera {ch} Charges", m.source),
            _ => continue,
        };
        out.insert(format!("use{ch}Charges"), (JsonValue::Bool(true), reason));
    }
    // Rage no máximo; com algo que só conta abaixo do máximo (Rage III:
    // "while not at maximum Rage") fica máximo − 1, pra contar também.
    if let Some(r) = max_rage.filter(|r| *r > 0. && used.flags.contains("Condition:CanGainRage")) {
        let (v, why) = match used.neg_conditions.get("HaveMaximumRage") {
            Some(src) => (r - 1., format!("the build gains Rage — maximum − 1 ({}) so {src} counts (only below maximum)", r - 1.)),
            None => (r, format!("the build gains Rage — at maximum ({r})")),
        };
        out.insert("multiplierRage".into(), (json!(v), why));
    }
    out
}

pub fn view(opts: &Options, v: &Values, used: &Used, nodes: &HashSet<i64>) -> Vec<OptionOut> {
    let mut out = vec![];
    for o in &opts.list {
        let var = o["var"].as_str().map(String::from);
        let get = |m: &HashMap<String, JsonValue>| var.as_deref().and_then(|k| m.get(k)).cloned().unwrap_or(JsonValue::Null);
        out.push(OptionOut {
            shown: var.is_none() || shown(o, v, used, nodes),
            var: var.clone(),
            section: o["section"].as_str().map(String::from),
            kind: o["type"].as_str().map(String::from),
            label: o["label"].as_str().map(String::from),
            tooltip: o["tooltip"].as_str().map(String::from),
            list: o.get("list").cloned().unwrap_or(json!(null)),
            value: get(&v.input),
            user: get(&v.user),
            placeholder: get(&v.placeholder),
            auto: var.as_deref().and_then(|k| v.auto.get(k)).map_or(JsonValue::Null, |a| a.0.clone()),
            auto_reason: var.as_deref().and_then(|k| v.auto.get(k)).map(|a| a.1.clone()),
        });
    }
    out
}
