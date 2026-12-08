// Skills da personagem (2026-10-20): cada gem ativa + as supports do mesmo
// grupo, como o CalcActiveSkill/CalcOffence do PoB, em versão reduzida.
//
// Só lê tabelas: `character_skills` (gems da personagem, do import) e, da
// BD de jogo, `skills` (definição = grantedEffect do PoB: tipos, baseFlags,
// statSets, statMap, constantStats, qualityStats), `skill_stat_map`
// (SkillStatMap.lua global), `gem_level_stats` (stats por nível + a
// `interpolation`), `gem_level_extras` (baseMultiplier, critChance,
// damageEffectiveness, attackSpeedMultiplier, actorLevel...),
// `gem_level_costs` e `gem_levels`.
//
// Stat → mods: `calcs.mergeSkillInstanceMods` / `buildSkillInstanceStats`
// (valor = map.value ou stat × mult / div + base; interpolação 3 =
// efetividade). Os mods da skill e das supports entram no ModDb global só
// enquanto se calcula essa skill (truncate no fim), por isso os contextos de
// cada skill também marcam como "usadas" as linhas da personagem.
//
// Ainda de fora (fica nas notas de cada skill): mods de skill com
// condições/multiplicadores, conversões e "gain as extra", nº de projéteis,
// partes de skill (usa a 1ª), minions, DoT/ailments, hit chance.
use super::mods::{gem_is_type, unsupported_tag, GemInfo, SkillCtx, GLOBAL};
use super::{kf, mf, round1, Cfg, Constants, Contribution, DamageRange, GemProp, ModDb, Stat};
use rusqlite::{Connection, OptionalExtension};
use super::QueryRowCached;
use serde::Serialize;
use serde_json::Value as JsonValue;
use std::collections::{HashMap, HashSet};

// Data/Misc.lua `gameConstants` SkillDamageBaseEffectiveness /
// SkillDamageIncrementalEffectiveness (o incremental só entra na fórmula do
// PoE1), da game DB. Cache por jogo; Err se faltarem.
static SKILL_EFFECTIVENESS: Cache<String, Result<(f64, f64), String>> = std::sync::OnceLock::new();
fn skill_effectiveness(game_db: &Connection, game: &str) -> Result<(f64, f64), String> {
    cached(&SKILL_EFFECTIVENESS, game.to_string(), || {
        let g: JsonValue = game_db
            .query_row_c("SELECT data FROM game_constants WHERE game = ?1 AND name = 'gameConstants'", [game], |r| r.get::<_, String>(0))
            .ok()
            .and_then(|d| serde_json::from_str(&d).ok())
            .unwrap_or(JsonValue::Null);
        let k = |n: &str| g.get(n).and_then(|v| v.as_f64()).ok_or_else(|| format!("The game DB is missing: gameConstants.{n} — in the Admin, import the Gems levels and skills again (or add them as manual edits)."));
        Ok((k("SkillDamageBaseEffectiveness")?, k("SkillDamageIncrementalEffectiveness")?))
    })
}

// Uma mão com arma (ou desarmado) do set ativo, já com as flags de arma.
#[derive(Clone)]
pub struct HandCtx {
    pub hand: u8,
    pub label: String,
    pub kind: Option<String>,
    pub flags: i64,
    pub weapon: JsonValue,
    pub dual_wield: bool,
    // Desarmado com Hollow Palm Technique: conta como Staff.
    pub as_staff: bool,
    // Desarmado com Facebreaker: conta como maça de uma mão; `mace_weapon` =
    // dano das luvas pras skills de maça (UseFacebreakerItemDamage).
    pub as_mace: bool,
    pub mace_weapon: Option<JsonValue>,
    // Escudo do off-hand (sem arma): só o usam skills com baseFlag
    // `shieldAttack` (Raise Shield), como ataque de off-hand (hand 2, dano dos
    // stats "per 5 shield armour/evasion", velocidade do `attackTime` da skill).
    pub shield: bool,
}

#[derive(Debug, Serialize)]
pub struct SupportOut {
    pub name: String,
    // item_id da gem support (= `character_skills.item_id`) — p/ a contribuição
    // (exclui este support no override-diff). None em supports embutidas.
    pub id: Option<String>,
    pub level: i64,
    // Bónus de nível dos items/passivas (já somados ao `level`).
    pub level_bonus: Vec<Contribution>,
    // false = não suporta esta skill (requireSkillTypes / excludeSkillTypes).
    pub applies: bool,
    // Só bate pelos `minionSkillTypes`: suporta o minion, não o jogador
    // (minions ainda não calculados — os mods dela ficam de fora).
    pub minion: bool,
}

// Uma support no grupo: gem a sério ou support embutida noutra gem
// (`granted`, ex. a do Ferocious Roar — só aparece onde se aplica).
struct SupportRow {
    gem: GemRow,
    def: Option<std::sync::Arc<JsonValue>>,
}

#[derive(Debug, Serialize)]
pub struct SkillOut {
    pub group: i64,
    pub name: String,
    pub level: i64,
    pub quality: i64,
    pub source: Option<String>,
    pub kind: String, // attack | spell | other
    pub types: Vec<String>,
    // Caminho da arte da skill (PoB `icon`, ex. "Art/2DArt/SkillIcons/X.dds");
    // o frontend serve-o via poe2db (…/X.webp), com fallback a monograma.
    pub icon: Option<String>,
    // Texto da skill (PoB `description`), pro tooltip de hover tipo PoB.
    pub description: Option<String>,
    // Linhas de stat da gem no nível efetivo (texto azul do tooltip do jogo),
    // pré-formatadas pelo Admin (gem_level_lines) — sem cálculo em runtime.
    pub stat_lines: Vec<String>,
    pub supports: Vec<SupportOut>,
    pub hand: Option<String>,
    pub damage: Vec<DamageRange>,
    pub stats: HashMap<String, Stat>,
    pub notes: Vec<String>,
    // Parte da skill (statSet / skill part), quando tem mais de uma.
    pub part: Option<String>,
    // Gem onde a skill aparece na UI (acordeão): ela própria, a gem meta
    // onde está (Ancestral Cry → Ferocious Roar), a gem que a dá
    // (Walking Calamity → Meteors) ou a skill do grupo, se vem duma support
    // (Entangle → Poison Spores).
    pub parent: String,
    // Ataque sem arma aceite no weapon set ativo: o calc.rs tenta o outro set
    // (SkillsTab `ReconcileSocketGroupWeaponSets`).
    #[serde(skip)]
    pub wrong_set: bool,
    // Calculada com o outro weapon set.
    pub weapon_set: Option<i64>,
    // Gem presa a um weapon set (numa arma, ou skill dada por ela).
    #[serde(skip)]
    pub bound_set: Option<i64>,
}

#[derive(Clone)]
// Support dada por um item ("Socketed Gems are Supported by Level X Y"):
// `item` = só gems metidas nesse item (None = todas).
pub struct ItemSupport {
    pub item: Option<String>,
    pub skill_id: String,
    pub level: i64,
    pub source: String,
}

// Skill dada por um mod de item (ModParser `ExtraSkill`), por agora só as
// curses disparadas: "Curse Enemies with X on Hit" e afins. Entra como uma
// gem própria num grupo à parte (sem supports, `noSupports`), com o slot do
// item como origem — a prioridade da curse (`determineCursePriority`) e o
// limite de curses são os mesmos das gems.
#[derive(Clone)]
pub struct ItemSkill {
    pub item: Option<String>,
    pub slot: Option<String>,
    pub skill_id: String,
    pub level: i64,
    pub source: String,
}

// Explosão de inimigos mortos (ModParser `ExplodeMod`): "Enemies you Kill
// Explode, dealing X% of their Life as Y", "Cursed Enemies ... chance to
// Explode...". Como o PoB (CalcSetup `explodeSources` → skill escondida
// `EnemyExplode`, grupo "On Kill Monster Explosion", parte "This Source
// Only"): uma skill por fonte, dano base = amount% × vida do monstro (tabela
// por nível do inimigo), escalado pelos mods do jogador como qualquer golpe
// de área. A chance (e as condições da linha, ex. inimigo amaldiçoado) vem do
// mod `key` no ModDb; o resultado é o dano médio por kill (× chance).
#[derive(Clone, Debug)]
pub struct Explode {
    pub key: String,
    pub amount: f64,
    pub dtype: String,
    pub source: String,
}

#[derive(Clone)]
struct GemRow {
    group: i64,
    // Slot do item que dá/tem a gem (pra saber o weapon set).
    slot: Option<String>,
    name: String,
    id: Option<String>,
    support: bool,
    level: i64,
    quality: i64,
    source: Option<String>,
    // Item onde a gem está (PoE1: socket; pros mods "Socketed Gems").
    host: Option<String>,
    // A própria gem como item (PoE2: gems dentro duma gem meta têm `host` =
    // a gem meta).
    item: Option<String>,
    // Nível vindo da API (supports do PoE2 não têm).
    raw_level: Option<i64>,
    // Skill/support extra dada por outra gem (`additionalGrantedEffectId`).
    granted: bool,
    // Skill dada por uma support: índice dessa support no grupo.
    from_support: Option<usize>,
    // Bónus de nível/qualidade dos items/passivas (GemProperty).
    level_bonus: Vec<Contribution>,
    quality_bonus: Vec<Contribution>,
    gem: Option<GemInfo>,
    // Skill de explosão (`EnemyExplode`) desta fonte.
    explode: Option<Explode>,
}

// Caches de dados ESTÁTICOS do Admin (gems): eram relidos da BD em cada
// cálculo — `load_level` 8,8 s + `gem_info` 2,5 s no samply de 2026-11-10.
// Limpos por `calc::clear_effects_cache` (Admin mudou / religar).
pub(crate) type Cache<K, V> = std::sync::OnceLock<std::sync::Mutex<HashMap<K, V>>>;
static GEM_INFO: Cache<(String, String), Option<GemInfo>> = std::sync::OnceLock::new();
static GEM_LINES: Cache<(String, String, i64, i64), Vec<String>> = std::sync::OnceLock::new();
static EXTRA_IDS: Cache<(String, String), Option<Vec<String>>> = std::sync::OnceLock::new();
static VAAL_SECOND: Cache<(String, String), Option<String>> = std::sync::OnceLock::new();
static GEM_BY_NAME: Cache<(String, String), Option<String>> = std::sync::OnceLock::new();
static SKILL_DEF: Cache<(String, String), Option<std::sync::Arc<JsonValue>>> = std::sync::OnceLock::new();
static GLOBAL_MAP: Cache<String, std::sync::Arc<HashMap<String, JsonValue>>> = std::sync::OnceLock::new();
static LEVEL_ROWS: Cache<(String, String, i64, i64), std::sync::Arc<LevelRows>> = std::sync::OnceLock::new();

pub(crate) fn clear_static_caches() {
    if let Some(c) = GEM_INFO.get() {
        c.lock().unwrap().clear();
    }
    if let Some(c) = SKILL_EFFECTIVENESS.get() {
        c.lock().unwrap().clear();
    }
    if let Some(c) = GEM_LINES.get() {
        c.lock().unwrap().clear();
    }
    if let Some(c) = LEVEL_ROWS.get() {
        c.lock().unwrap().clear();
    }
    if let Some(c) = EXTRA_IDS.get() {
        c.lock().unwrap().clear();
    }
    if let Some(c) = VAAL_SECOND.get() {
        c.lock().unwrap().clear();
    }
    for c in [&GEM_BY_NAME as &dyn Clearable, &SKILL_DEF, &GLOBAL_MAP, &STORED_LEVELS] {
        c.clear_all();
    }
}

static STORED_LEVELS: Cache<(String, String), std::sync::Arc<Vec<i64>>> = std::sync::OnceLock::new();

/// Níveis que a game DB tem para o efeito (`gem_levels`), por ordem. Gems
/// com valores só para alguns níveis (ex. patch notes com "nível 5 e 20")
/// só têm esses — o app oferece e calcula só com eles.
pub fn stored_levels(game_db: &Connection, game: &str, id: &str) -> std::sync::Arc<Vec<i64>> {
    cached(&STORED_LEVELS, (game.to_string(), id.to_string()), || {
        std::sync::Arc::new(
            game_db
                .prepare_cached("SELECT level FROM gem_levels WHERE game = ?1 AND granted_effect_id = ?2 ORDER BY level")
                .and_then(|mut st| st.query_map((game, id), |r| r.get(0))?.collect())
                .unwrap_or_default(),
        )
    })
}

/// Nível guardado a usar para `requested`: o maior guardado ≤ pedido; abaixo
/// do primeiro, o primeiro. Sem níveis guardados fica o pedido (mín. 1).
pub fn snap_level(levels: &[i64], requested: i64) -> i64 {
    levels
        .iter()
        .rev()
        .find(|l| **l <= requested)
        .or(levels.first())
        .copied()
        .unwrap_or(requested.max(1))
}

/// Nível guardado seguinte (`up`) ou anterior ao atual; nos extremos fica no
/// mesmo. Sem níveis guardados anda de 1 em 1 (mín. 1).
pub fn step_level(levels: &[i64], current: i64, up: bool) -> i64 {
    if levels.is_empty() {
        return if up { current + 1 } else { (current - 1).max(1) };
    }
    let next = if up {
        levels.iter().find(|l| **l > current).copied()
    } else {
        levels.iter().rev().find(|l| **l < current).copied()
    };
    next.unwrap_or_else(|| snap_level(levels, current))
}

pub(crate) trait Clearable {
    fn clear_all(&self);
}
impl<K, V> Clearable for Cache<K, V> {
    fn clear_all(&self) {
        if let Some(c) = self.get() {
            c.lock().unwrap().clear();
        }
    }
}

/// PoE1: `secondaryGrantedEffectId` duma gem Vaal (Vaal Haste → Haste).
fn vaal_second_db(game_db: &Connection, game: &str, id: &str) -> Option<String> {
    game_db
        .query_row_c(
            "SELECT secondary_granted_effect_id FROM gems WHERE game = ?1 AND granted_effect_id = ?2 AND vaal_gem = 1",
            (game, id),
            |r| r.get::<_, Option<String>>(0),
        )
        .ok()
        .flatten()
        .filter(|s| !s.is_empty())
}

/// Data.lua `grantedEffect.hasGlobalEffect`: algum mod da skill (baseMods,
/// qualityMods, levelMods, statMap próprio) com tag GlobalEffect.
fn has_global_effect(v: &JsonValue) -> bool {
    match v {
        JsonValue::Object(o) => o.get("type").and_then(|t| t.as_str()) == Some("GlobalEffect") || o.values().any(has_global_effect),
        JsonValue::Array(a) => a.iter().any(has_global_effect),
        _ => false,
    }
}

fn extra_ids_db(game_db: &Connection, game: &str, id: &str) -> Option<Vec<String>> {
    match game_db
        .query_row_c(
            "SELECT additional_granted_effect_ids FROM gems WHERE game = ?1 AND granted_effect_id = ?2",
            (game, id),
            |r| r.get::<_, Option<String>>(0),
        )
        .optional()
    {
        Ok(v) => Some(v.flatten().and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default()),
        Err(_) => None,
    }
}

pub(crate) fn cached<K: std::hash::Hash + Eq, V: Clone>(cache: &Cache<K, V>, key: K, load: impl FnOnce() -> V) -> V {
    let m = cache.get_or_init(|| std::sync::Mutex::new(HashMap::new()));
    if let Some(v) = m.lock().unwrap().get(&key) {
        return v.clone();
    }
    let v = load();
    m.lock().unwrap().insert(key, v.clone());
    v
}

fn gem_info(game_db: &Connection, game: &str, id: &str) -> Option<GemInfo> {
    cached(&GEM_INFO, (game.to_string(), id.to_string()), || gem_info_db(game_db, game, id))
}

fn gem_info_db(game_db: &Connection, game: &str, id: &str) -> Option<GemInfo> {
    game_db
        .query_row_c(
            "SELECT name, tags, req_str, req_dex, req_int FROM gems WHERE game = ?1 AND (granted_effect_id = ?2 OR secondary_granted_effect_id = ?2) ORDER BY granted_effect_id = ?2 DESC LIMIT 1",
            (game, id),
            |r| {
                let tags: Option<String> = r.get(1)?;
                let reqs = [("reqStr", 2), ("reqDex", 3), ("reqInt", 4)]
                    .into_iter()
                    .map(|(k, i)| Ok((k.to_string(), r.get::<_, Option<f64>>(i)?.unwrap_or(0.))))
                    .collect::<rusqlite::Result<_>>()?;
                Ok(GemInfo {
                    name: r.get::<_, String>(0)?.to_lowercase(),
                    tags: tags
                        .and_then(|t| serde_json::from_str::<Vec<String>>(&t).ok())
                        .unwrap_or_default()
                        .into_iter()
                        .collect(),
                    reqs,
                })
            },
        )
        .optional()
        .ok()
        .flatten()
}

// Linhas de descrição da gem (texto do tooltip do jogo) no nível efetivo —
// pré-formatadas pelo Admin (gem_level_lines). Nível acima do máximo guardado
// usa o maior disponível. Sem cálculo: só lê a BD.
pub(crate) fn gem_lines(game_db: &Connection, game: &str, id: &str, stat_set: i64, level: i64) -> Vec<String> {
    if id.is_empty() {
        return vec![];
    }
    cached(&GEM_LINES, (game.to_string(), id.to_string(), stat_set, level), || gem_lines_db(game_db, game, id, stat_set, level))
}

fn gem_lines_db(game_db: &Connection, game: &str, id: &str, stat_set: i64, level: i64) -> Vec<String> {
    let levels: Vec<i64> = game_db
        .prepare_cached("SELECT level FROM gem_level_lines WHERE game = ?1 AND granted_effect_id = ?2 AND stat_set = ?3 ORDER BY level")
        .and_then(|mut st| st.query_map((game, id, stat_set), |r| r.get(0))?.collect())
        .unwrap_or_default();
    let lv = snap_level(&levels, level);
    game_db
        .query_row_c(
            "SELECT lines FROM gem_level_lines WHERE game = ?1 AND granted_effect_id = ?2 AND stat_set = ?3 AND level = ?4",
            (game, id, stat_set, lv),
            |r| r.get::<_, String>(0),
        )
        .ok()
        .and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
        .unwrap_or_default()
}

// CalcSetup.lua `applyGemMods`: soma ao nível/qualidade da gem os
// GemProperty que batem com ela.
fn apply_gem_props(g: &mut GemRow, info: &GemInfo, props: &[GemProp]) {
    for p in props {
        if p.item.as_ref().is_some_and(|i| g.host.as_ref() != Some(i))
            || !p.keywords.iter().all(|k| gem_is_type(info, k))
            || !p.reqs.iter().all(|(r, v)| info.reqs.get(r).copied().unwrap_or(0.) > *v)
        {
            continue;
        }
        let c = Contribution {
            source: p.source.clone(),
            mod_type: "BASE".into(),
            value: p.value,
        };
        match p.key.as_str() {
            "level" => {
                g.level += p.value as i64;
                g.level_bonus.push(c);
            }
            "quality" => {
                g.quality += p.value as i64;
                g.quality_bonus.push(c);
            }
            _ => {}
        }
    }
    g.level = g.level.max(1);
}

// Tipos de skill: PoB2 = lista de nomes, PoB1 = mapa nome → true.
fn names(v: Option<&JsonValue>) -> Vec<String> {
    match v {
        Some(JsonValue::Array(a)) => a
            .iter()
            .filter_map(|x| x.as_str().map(String::from))
            .collect(),
        Some(JsonValue::Object(o)) => o
            .iter()
            .filter(|(_, v)| v.as_bool() != Some(false))
            .map(|(k, _)| k.clone())
            .collect(),
        _ => vec![],
    }
}

// O statSet principal: PoB2 `statSets[0]`, PoB1 a própria skill.
fn main_set(def: &JsonValue) -> &JsonValue {
    set_at(def, 0)
}

// statSet `i` (0 = principal); PoB1 não tem statSets → a própria skill.
fn set_at(def: &JsonValue, i: usize) -> &JsonValue {
    def.get("statSets")
        .and_then(|s| s.get(i))
        .or_else(|| def.get("statSets").and_then(|s| s.get(0)))
        .unwrap_or(def)
}

// Uma parte calculada à parte, como o seletor "Stat Set" / "Skill Part" do
// PoB: PoB2 = statSets (Entangle: Fissures / Vines), PoB1 = `parts`
// (Hexblast: Target / Explosion).
#[derive(Clone, Default)]
struct Part {
    set: usize,
    part: i64,
    label: Option<String>,
    area: Option<bool>,
}

fn parts_of(def: &JsonValue) -> Vec<Part> {
    if let Some(sets) = def.get("statSets").and_then(|s| s.as_array()).filter(|s| s.len() > 1) {
        return sets
            .iter()
            .enumerate()
            .map(|(i, st)| Part {
                set: i,
                part: 1,
                label: st.get("label").and_then(|l| l.as_str()).map(String::from),
                area: None,
            })
            .collect();
    }
    if let Some(parts) = def.get("parts").and_then(|p| p.as_array()).filter(|p| p.len() > 1) {
        return parts
            .iter()
            .enumerate()
            .map(|(i, p)| Part {
                set: 0,
                part: i as i64 + 1,
                label: p.get("name").and_then(|l| l.as_str()).map(String::from),
                area: p.get("area").and_then(|a| a.as_bool()),
            })
            .collect();
    }
    vec![Part {
        part: 1,
        ..Default::default()
    }]
}

// CalcTools.lua `doesTypeExpressionMatch`: lista em notação pós-fixa
// (["HasUsageCondition", "SupportedByComboMastery", "NOT", "AND"] =
// HasUsageCondition E NÃO SupportedByComboMastery); verdade se algum valor
// que fica na pilha for verdade (lista simples = "algum destes"). Cada tipo
// também bate nos `minion` (tipos das skills do minion), se houver.
fn type_expr_match(check: &[String], types: &HashSet<String>, minion: Option<&HashSet<String>>) -> bool {
    let mut stack: Vec<bool> = vec![];
    for t in check {
        match t.as_str() {
            "OR" | "AND" => {
                let (Some(b), Some(a)) = (stack.pop(), stack.pop()) else {
                    continue;
                };
                stack.push(if t == "OR" { a || b } else { a && b });
            }
            "NOT" => {
                if let Some(a) = stack.last_mut() {
                    *a = !*a;
                }
            }
            _ => stack.push(types.contains(t) || minion.is_some_and(|m| m.contains(t))),
        }
    }
    stack.into_iter().any(|x| x)
}

// `calcLib.canGrantedEffectSupportActiveSkill`: o exclude só vê os tipos da
// skill; o require também os do minion (salvo `ignoreMinionTypes`).
#[derive(Clone, Copy, PartialEq, Debug)]
enum Fit {
    No,
    Player,
    Minion,
}

fn can_support(sd: &JsonValue, types: &HashSet<String>, minion: &HashSet<String>) -> Fit {
    let exc = names(sd.get("excludeSkillTypes"));
    if !exc.is_empty() && type_expr_match(&exc, types, None) {
        return Fit::No;
    }
    let req = names(sd.get("requireSkillTypes"));
    if req.is_empty() || type_expr_match(&req, types, None) {
        return Fit::Player;
    }
    let ignore = sd.get("ignoreMinionTypes").and_then(|v| v.as_bool()) == Some(true);
    if !ignore && !minion.is_empty() && type_expr_match(&req, types, Some(minion)) {
        return Fit::Minion;
    }
    Fit::No
}

// CalcActiveSkill.lua "Process support skills": as supports compatíveis
// acrescentam tipos (`addSkillTypes`) e as rejeitadas voltam a ser testadas
// até não entrar mais nenhuma (Culmination → ComboStacking → Ailith's
// Chimes → GeneratesCharges → Charge Profusion). Devolve os tipos finais e,
// por support, se suporta (o jogador ou só o minion).
fn support_compat(d: &JsonValue, supports: &[SupportRow]) -> (Vec<String>, Vec<Fit>) {
    let mut types: HashSet<String> = names(d.get("skillTypes")).into_iter().collect();
    let minion: HashSet<String> = names(d.get("minionSkillTypes")).into_iter().collect();
    let mut applies = vec![Fit::No; supports.len()];
    if d.get("cannotBeSupported").and_then(|v| v.as_bool()) == Some(true) {
        let mut t: Vec<String> = types.into_iter().collect();
        t.sort();
        return (t, applies);
    }
    loop {
        let mut added = false;
        for (i, s) in supports.iter().enumerate() {
            let Some(sd) = &s.def else {
                continue;
            };
            if applies[i] != Fit::No {
                continue;
            }
            applies[i] = can_support(sd, &types, &minion);
            if applies[i] == Fit::No {
                continue;
            }
            added = true;
            types.extend(names(sd.get("addSkillTypes")));
        }
        if !added {
            break;
        }
    }
    // Pass 2 do PoB: com os tipos finais (um exclude pode ter passado a bater).
    for (i, s) in supports.iter().enumerate() {
        applies[i] = s.def.as_ref().map_or(Fit::No, |sd| can_support(sd, &types, &minion));
    }
    let mut t: Vec<String> = types.into_iter().collect();
    t.sort();
    (t, applies)
}

enum ModValue {
    Num(f64),
    Flag,
    SkillData(String, f64),
}

struct SkillMod {
    name: String,
    kind: String,
    flags: i64,
    keyword_flags: i64,
    value: ModValue,
    tags: Vec<JsonValue>,
}

// Tags dum mod do statMap: lista `tags` ou chaves numéricas ("1", "2"...).
// Tags `SkillPart` dum `skill(...)` (ex. stackMultiplier do Blade Flurry só
// na parte 2): o PoB avalia-as ao montar o skillData.
fn skill_part_ok(tags: &[JsonValue], part: i64) -> bool {
    tags.iter().filter(|t| t["type"] == "SkillPart").all(|t| {
        let parts: Vec<i64> = match t.get("skillPartList").and_then(|l| l.as_array()) {
            Some(a) => a.iter().filter_map(|x| x.as_i64()).collect(),
            None => t["skillPart"].as_i64().into_iter().collect(),
        };
        parts.contains(&part) != (t["neg"].as_bool() == Some(true))
    })
}

fn mod_tags(m: &JsonValue) -> Vec<JsonValue> {
    if let Some(a) = m.get("tags").and_then(|t| t.as_array()) {
        return a.clone();
    }
    let mut keys: Vec<(u32, &JsonValue)> = m
        .as_object()
        .map(|o| o.iter().filter_map(|(k, v)| Some((k.parse().ok()?, v))).collect())
        .unwrap_or_default();
    keys.sort_by_key(|k| k.0);
    keys.into_iter().map(|k| k.1.clone()).collect()
}

// Uma entrada do statMap → mods (CalcActiveSkill.lua `mergeStatSet`).
// Devolve também quantos mods ficaram de fora por terem condições.
fn stat_mods(
    entry: &JsonValue,
    stat_value: f64,
    skill_flags: &mut HashSet<String>,
) -> (Vec<SkillMod>, usize) {
    let mut out = vec![];
    let mut skipped = 0;
    let (items, params): (Vec<&JsonValue>, Option<&serde_json::Map<String, JsonValue>>) =
        match entry {
            JsonValue::Array(a) => (a.iter().collect(), None),
            JsonValue::Object(o) => {
                let mut keys: Vec<(u32, &JsonValue)> = o
                    .iter()
                    .filter_map(|(k, v)| Some((k.parse::<u32>().ok()?, v)))
                    .collect();
                keys.sort_by_key(|k| k.0);
                (keys.into_iter().map(|k| k.1).collect(), Some(o))
            }
            _ => (vec![], None),
        };
    if let (Some(flag), true) = (
        params
            .and_then(|p| p.get("skillFlag"))
            .and_then(|f| f.as_str()),
        stat_value != 0.,
    ) {
        skill_flags.insert(flag.to_string());
    }
    let calc = |p: Option<&serde_json::Map<String, JsonValue>>| -> f64 {
        let g = |k: &str| p.and_then(|p| p.get(k)).and_then(|v| v.as_f64());
        g("value").unwrap_or_else(|| {
            stat_value * g("mult").unwrap_or(1.) / g("div").unwrap_or(1.) + g("base").unwrap_or(0.)
        })
    };
    let mut push = |m: &JsonValue, value: f64, out: &mut Vec<SkillMod>| {
        let Some(name) = m.get("name").and_then(|n| n.as_str()) else {
            return;
        };
        let tags = mod_tags(m);
        // Tags que ainda não sabemos avaliar ficam de fora (contadas nas
        // notas). Buffs/auras (GlobalEffect) seguem e `skill` separa-os.
        if unsupported_tag(&tags).is_some() {
            skipped += 1;
            return;
        }
        let kind = m
            .get("type")
            .and_then(|t| t.as_str())
            .unwrap_or("BASE")
            .to_string();
        let value = match (kind.as_str(), m.get("value")) {
            ("FLAG", _) => ModValue::Flag,
            ("LIST", Some(JsonValue::Object(v))) if name == "SkillData" => {
                match v.get("key").and_then(|k| k.as_str()) {
                    Some(k) => ModValue::SkillData(
                        k.to_string(),
                        v.get("value").and_then(|x| x.as_f64()).unwrap_or(value),
                    ),
                    None => return,
                }
            }
            // Já aplicado ao nível da skill (ver `skill`).
            ("LIST", _) if name == "SupportedGemProperty" => return,
            ("LIST", _) | ("OVERRIDE", _) => {
                skipped += 1;
                return;
            }
            _ => ModValue::Num(value),
        };
        out.push(SkillMod {
            name: name.to_string(),
            kind,
            flags: m.get("flags").and_then(|f| f.as_i64()).unwrap_or(0),
            keyword_flags: m.get("keywordFlags").and_then(|f| f.as_i64()).unwrap_or(0),
            value,
            tags,
        });
    };
    let base_value = calc(params);
    for it in items {
        if it.get("name").is_some() {
            push(it, base_value, &mut out);
        } else {
            // Grupo: vários mods com o mesmo valor, parâmetros no grupo.
            let gp = it.as_object();
            let v = calc(gp);
            let members: Vec<&JsonValue> = match it {
                JsonValue::Array(a) => a.iter().collect(),
                JsonValue::Object(o) => o
                    .iter()
                    .filter(|(k, _)| k.parse::<u32>().is_ok())
                    .map(|(_, v)| v)
                    .collect(),
                _ => vec![],
            };
            for m in members {
                push(m, v, &mut out);
            }
        }
    }
    (out, skipped)
}

// Buff duma skill (CalcActiveSkill.lua `buffList`), já escalado pelo efeito
// (CalcPerform.lua "Combine buffs"): entra no ModDb do jogador.
#[derive(Clone, Debug)]
pub struct Buff {
    // Grupo da skill que o deu (pra usar o contexto do weapon set ativo).
    pub group: i64,
    pub kind: String, // Buff | Aura | Guard | Debuff | AuraDebuff | Curse (no inimigo)
    pub name: String,
    // Curses: prioridade (CalcPerform `determineCursePriority`) e Mark.
    pub priority: f64,
    pub mark: bool,
    pub mods: Vec<(String, String, f64, i64, i64, Vec<JsonValue>)>,
}

struct Loaded {
    stats: HashMap<String, f64>,
    // stat_set (0 = levels da skill) → chave → valor.
    extras: HashMap<i64, HashMap<String, f64>>,
    // statSet usado (1 = principal).
    set: i64,
    level_req: f64,
    gem_crit: Option<f64>,
    costs: Vec<(String, f64)>,
}

// Linhas da BD de um nível de gem (estáticas) — o resto do `load_level`
// (qualidade, efetividade) é calculado por cima disto.
struct LevelRows {
    level_req: f64,
    gem_crit: Option<f64>,
    extras: HashMap<i64, HashMap<String, f64>>,
    // (stat_id, valor, interpolação) do statSet pedido.
    stats: Vec<(String, Option<f64>, Option<i64>)>,
    costs: Vec<(String, f64)>,
}

fn level_rows(game_db: &Connection, game: &str, id: &str, level: i64, set_no: i64) -> Result<std::sync::Arc<LevelRows>, String> {
    let key = (game.to_string(), id.to_string(), level, set_no);
    let m = LEVEL_ROWS.get_or_init(|| std::sync::Mutex::new(HashMap::new()));
    if let Some(v) = m.lock().unwrap().get(&key) {
        return Ok(v.clone());
    }
    let v = std::sync::Arc::new(level_rows_db(game_db, game, id, level, set_no)?);
    m.lock().unwrap().insert(key, v.clone());
    Ok(v)
}

fn level_rows_db(game_db: &Connection, game: &str, id: &str, level: i64, set_no: i64) -> Result<LevelRows, String> {
    // Nível guardado mais próximo por baixo (acima do máximo → o maior;
    // abaixo do primeiro guardado → o primeiro).
    let level = snap_level(&stored_levels(game_db, game, id), level.max(1));
    let (level_req, gem_crit): (f64, Option<f64>) = game_db
        .query_row_c("SELECT level_requirement, crit_chance FROM gem_levels WHERE game = ?1 AND granted_effect_id = ?2 AND level = ?3", (game, id, level), |r| {
            Ok((r.get::<_, Option<f64>>(0)?.unwrap_or(1.), r.get(1)?))
        })
        .optional()
        .map_err(|e| e.to_string())?
        .unwrap_or((1., None));
    let mut extras: HashMap<i64, HashMap<String, f64>> = HashMap::new();
    {
        let mut st = game_db
            .prepare_cached("SELECT stat_set, key, value FROM gem_level_extras WHERE game = ?1 AND granted_effect_id = ?2 AND level = ?3")
            .map_err(|_| "ADMIN_OLD".to_string())?;
        let rows = st
            .query_map((game, id, level), |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, Option<f64>>(2)?)))
            .map_err(|e| e.to_string())?;
        for r in rows.flatten() {
            if let Some(v) = r.2 {
                extras.entry(r.0).or_default().insert(r.1, v);
            }
        }
    }
    let stats = {
        let mut st = game_db
            .prepare_cached("SELECT stat_id, value, interpolation FROM gem_level_stats WHERE game = ?1 AND granted_effect_id = ?2 AND level = ?3 AND stat_set = ?4")
            .map_err(|_| "ADMIN_OLD".to_string())?;
        let rows = st
            .query_map((game, id, level, set_no), |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<f64>>(1)?, r.get::<_, Option<i64>>(2)?)))
            .map_err(|e| e.to_string())?;
        rows.flatten().collect()
    };
    let mut costs = vec![];
    {
        let mut st = game_db
            .prepare_cached("SELECT resource, amount FROM gem_level_costs WHERE game = ?1 AND granted_effect_id = ?2 AND level = ?3")
            .map_err(|e| e.to_string())?;
        let rows = st
            .query_map((game, id, level), |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<f64>>(1)?)))
            .map_err(|e| e.to_string())?;
        for (res, amount) in rows.flatten() {
            if let Some(a) = amount.filter(|a| *a > 0.) {
                costs.push((res, a));
            }
        }
    }
    Ok(LevelRows { level_req, gem_crit, extras, stats, costs })
}

// Stats duma gem num nível (CalcTools.lua `buildSkillInstanceStats`).
fn load_level(
    game_db: &Connection,
    game: &str,
    def: &JsonValue,
    id: &str,
    level: i64,
    quality: i64,
    set_idx: usize,
    alt_quality: bool,
) -> Result<Loaded, String> {
    let rows = level_rows(game_db, game, id, level, set_idx as i64 + 1)?;
    let (level_req, gem_crit) = (rows.level_req, rows.gem_crit);
    let extras = rows.extras.clone();
    let set = set_at(def, set_idx);
    let set_no = set_idx as i64 + 1;
    let mut stats: HashMap<String, f64> = HashMap::new();
    // Qualidade.
    // Gemling ("Gem Quality grants Socketed Skills an additional effect",
    // flag GemlingQuality): também os `altQualityStats`.
    let keys: &[&str] = if alt_quality { &["qualityStats", "altQualityStats"] } else { &["qualityStats"] };
    if quality > 0 {
        for q in keys.iter().filter_map(|k| def.get(*k).and_then(|q| q.as_array())) {
            for s in q {
                if let (Some(id), Some(per)) = (
                    s.get(0).and_then(|x| x.as_str()),
                    s.get(1).and_then(|x| x.as_f64()),
                ) {
                    *stats.entry(id.into()).or_default() += (per * quality as f64).trunc();
                }
            }
        }
    }
    // Stats do nível (statSet 1), com a interpolação de efetividade.
    let actor_level = extras
        .get(&set_no)
        .and_then(|e| e.get("actorLevel"))
        .copied()
        .unwrap_or(level_req)
        .max(1.);
    let num = |k: &str| set.get(k).or_else(|| def.get(k)).and_then(|v| v.as_f64());
    let lv = actor_level - 1.;
    let base_eff = num("baseEffectiveness").unwrap_or(1.);
    let inc_eff = num("incrementalEffectiveness").unwrap_or(0.);
    let (base_effectiveness, incremental_effectiveness) = skill_effectiveness(game_db, game)?;
    let effectiveness = if game == "poe1" {
        // PoB1 CalcTools.lua: (base + incremental × nível) × baseEff × (1+incEff)^nível.
        (base_effectiveness + incremental_effectiveness * lv)
            * base_eff
            * (1. + inc_eff).powf(lv)
    } else {
        // PoB2: base × baseEff × (1 + incEff × nível) × (1+dmgIncEff)^nível.
        base_effectiveness
            * base_eff
            * (1. + inc_eff * lv)
            * (1. + num("damageIncrementalEffectiveness").unwrap_or(0.)).powf(lv)
    };
    {
        let mut seen: HashSet<String> = HashSet::new();
        for (stat, v, interp) in rows.stats.iter().cloned() {
            let v = v.unwrap_or(1.);
            let v = if interp == Some(3) {
                (effectiveness * v).round()
            } else {
                v
            };
            seen.insert(stat.clone());
            *stats.entry(stat).or_default() += v;
        }
        // Stats da lista sem valor no nível valem 1 (`statSetLevel[index]
        // or 1` no PoB) — flags como base_deal_no_damage, is_area_damage.
        if let Some(list) = set.get("stats").and_then(|v| v.as_array()) {
            for id in list.iter().filter_map(|v| v.as_str()) {
                if seen.insert(id.to_string()) {
                    *stats.entry(id.into()).or_default() += 1.;
                }
            }
        }
    }
    if let Some(cs) = set.get("constantStats").and_then(|c| c.as_array()) {
        for s in cs {
            if let Some(id) = s.get(0).and_then(|x| x.as_str()) {
                *stats.entry(id.into()).or_default() +=
                    s.get(1).and_then(|x| x.as_f64()).unwrap_or(0.);
            }
        }
    }
    let costs = rows.costs.clone();
    Ok(Loaded {
        stats,
        extras,
        level_req,
        gem_crit,
        costs,
        set: set_no,
    })
}

// Valor dum campo extra do nível: o do statSet ganha ao da skill.
fn extra(l: &Loaded, key: &str) -> Option<f64> {
    l.extras
        .get(&l.set)
        .and_then(|e| e.get(key))
        .or_else(|| l.extras.get(&0).and_then(|e| e.get(key)))
        .copied()
}

pub fn compute(
    conn: &Connection,
    game_db: &Connection,
    game: &str,
    character: &str,
    weapon_set: i64,
    c: &Constants,
    db: &mut ModDb,
    hands: &[HandCtx],
    gem_props: &[GemProp],
    item_supports: &[ItemSupport],
    item_skills: &[ItemSkill],
    explodes: &[Explode],
    // SkillsTab: no cálculo do outro weapon set, os grupos válidos no set
    // ativo (curses, auras...) ficam com os buffs calculados lá.
    fixed: Option<&(Vec<Buff>, HashSet<i64>)>,
    // Contribuição (item 4): ("support", item_id) tira esse support da skill
    // antes do cálculo, p/ o diff. (Items/nós são tratados no ModDb do calc.)
    exclude: &[(String, String)],
) -> (Vec<SkillOut>, Vec<String>, Vec<Buff>) {
    let mut notes = vec![];
    let mut gems: Vec<GemRow> = {
        let Ok(mut st) = conn.prepare_cached(
            "SELECT s.group_index, s.name, s.granted_effect_id, s.support, COALESCE(s.level, 1), COALESCE(s.quality, 0), s.source,
                    COALESCE(i.slot, CASE WHEN s.source IN ('Weapon', 'Offhand', 'Weapon2', 'Offhand2') THEN s.source END),
                    COALESCE(s.host_item_id, s.item_id), s.item_id, s.level
             FROM character_skills s
             LEFT JOIN character_items i ON i.game = s.game AND i.character = s.character AND i.item_id = COALESCE(s.host_item_id, s.item_id)
             WHERE s.game = ?1 AND s.character = ?2 ORDER BY s.group_index, s.position",
        ) else {
            return (vec![], notes, vec![]);
        };
        let rows = st.query_map((game, character), |r| {
            Ok(GemRow {
                group: r.get(0)?,
                name: r.get(1)?,
                id: r.get(2)?,
                support: r.get::<_, i64>(3)? != 0,
                level: r.get(4)?,
                quality: r.get(5)?,
                source: r.get(6)?,
                slot: r.get(7)?,
                host: r.get(8)?,
                item: r.get(9)?,
                raw_level: r.get(10)?,
                granted: false,
                from_support: None,
                level_bonus: vec![],
                quality_bonus: vec![],
                gem: None,
                explode: None,
            })
        });
        // Gems em armas do outro weapon set não contam.
        let other_set = |slot: &Option<String>| {
            slot.as_deref().is_some_and(|s| {
                (s.starts_with("Weapon") || s.starts_with("Offhand"))
                    && s.ends_with('2') != (weapon_set == 2)
            })
        };
        let mut gems: Vec<GemRow> = match rows {
            Ok(r) => r.flatten().filter(|g| !other_set(&g.slot)).collect(),
            Err(_) => vec![],
        };
        // Contribuição: remove o support excluído (por item_id) antes de montar.
        for (t, sid) in exclude {
            if t == "support" {
                gems.retain(|g| !(g.support && g.item.as_deref() == Some(sid.as_str())));
            }
        }
        // CalcSetup "Default Attack" (só PoE2): ataque por omissão das armas
        // do set (Bow Shot, Mace Strike...), num grupo próprio, a não ser que
        // a personagem já tenha essa skill. Nível = o mais alto que o nível
        // da personagem permite (`getGrantedSkillLevel`).
        let hand_kind = |h: u8| {
            hands
                .iter()
                .find(|x| x.hand == h)
                .and_then(|x| x.kind.clone())
                .unwrap_or_else(|| "Unarmed".into())
        };
        let defaults: Vec<(String, String, i64)> = game_db
            .prepare_cached(
                "SELECT g.granted_effect_id, g.name, COALESCE(g.natural_max_level, 20) FROM character_melee_skills m
                 JOIN gems g ON g.game = m.game AND g.game_id = m.game_id
                 WHERE m.game = ?1 AND m.main_type = ?2 AND m.off_type = ?3 AND g.granted_effect_id IS NOT NULL ORDER BY m.position",
            )
            .and_then(|mut st| {
                st.query_map((game, hand_kind(1), hand_kind(2)), |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                    .collect()
            })
            .unwrap_or_default();
        let char_level: i64 = conn
            .query_row_c("SELECT level FROM characters WHERE game = ?1 AND name = ?2", (game, character), |r| r.get(0))
            .unwrap_or(1);
        let mut next_group = gems.iter().map(|g| g.group).max().map_or(0, |g| g + 1);
        for (id, name, max_level) in defaults {
            if gems.iter().any(|g| g.id.as_deref() == Some(id.as_str())) {
                continue;
            }
            let level: i64 = game_db
                .query_row_c(
                    "SELECT COALESCE(
                        (SELECT MAX(level) FROM gem_levels WHERE game = ?1 AND granted_effect_id = ?2 AND level <= ?3 AND COALESCE(level_requirement, 0) <= ?4),
                        (SELECT MIN(level) FROM gem_levels WHERE game = ?1 AND granted_effect_id = ?2), 1)",
                    (game, &id, max_level, char_level),
                    |r| r.get(0),
                )
                .unwrap_or(1);
            gems.push(GemRow {
                group: next_group,
                slot: None,
                name,
                id: Some(id),
                support: false,
                level,
                quality: 0,
                source: Some("Default Attack".into()),
                host: None,
                item: None,
                raw_level: Some(level),
                granted: false,
                from_support: None,
                level_bonus: vec![],
                quality_bonus: vec![],
                gem: None,
                explode: None,
            });
            next_group += 1;
        }
        // Support dum tier que o PoB ainda não tem ("Empowered Sparks II"):
        // usa o tier mais alto que existe abaixo (aproximação, fica nota).
        for g in gems.iter_mut().filter(|g| g.id.is_none() && g.support) {
            let Some((base, tier)) = g.name.rsplit_once(' ') else { continue };
            let lower: &[&str] = match tier {
                "II" => &["I"],
                "III" => &["II", "I"],
                "IV" => &["III", "II", "I"],
                _ => continue,
            };
            for t in lower {
                let nm = format!("{base} {t}");
                // `gems` só tem índice por jogo (scan) — cache.
                let id: Option<String> = cached(&GEM_BY_NAME, (game.to_string(), nm.clone()), || {
                    game_db
                        .query_row_c("SELECT granted_effect_id FROM gems WHERE game = ?1 AND name = ?2 LIMIT 1", (game, &nm), |r| r.get(0))
                        .ok()
                });
                if let Some(id) = id {
                    notes.push(format!("{}: PoB doesn't have this tier yet — using the {base} {t} data.", g.name));
                    g.id = Some(id);
                    break;
                }
            }
        }
        // Só gems a sério (com entrada em `gems`), como o `gemData` do PoB.
        for g in &mut gems {
            if let Some(info) = g.id.as_deref().and_then(|id| gem_info(game_db, game, id)) {
                apply_gem_props(g, &info, gem_props);
                g.gem = Some(info);
            }
            // `calcLib.validateGemLevel`: nível limitado aos níveis que a gem
            // tem (as supports do PoE2 só têm 1 — o "+X to Level" não as
            // muda) e, nas gems com só alguns níveis guardados, ao guardado
            // mais próximo por baixo. Sem efeito = o bónus deixa de se mostrar.
            let snapped = g.id.as_deref().map(|id| snap_level(&stored_levels(game_db, game, id), g.level));
            match snapped {
                Some(lv) if g.level > lv => {
                    let before = g.level - g.level_bonus.iter().map(|c| c.value as i64).sum::<i64>();
                    g.level = lv.max(1);
                    if g.level <= before {
                        g.level_bonus.clear();
                    }
                }
                // Abaixo do primeiro nível guardado: usa-se esse.
                Some(lv) if g.level < lv => g.level = lv,
                _ => {}
            }
        }
        gems
    };
    // Estáticos do Admin (antes relidos + JSON re-parsed em CADA cálculo:
    // `skill_stat_map` ~1000 linhas/100 KB; `skills.data` por skill).
    let global_map: std::sync::Arc<HashMap<String, JsonValue>> = cached(&GLOBAL_MAP, game.to_string(), || {
        std::sync::Arc::new(
            game_db
                .prepare_cached("SELECT stat_id, data FROM skill_stat_map WHERE game = ?1")
                .and_then(|mut st| {
                    let r = st.query_map([game], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
                    Ok(r.flatten().filter_map(|(k, v)| Some((k, serde_json::from_str(&v).ok()?))).collect())
                })
                .unwrap_or_default(),
        )
    });
    let def = |id: &str| -> Option<std::sync::Arc<JsonValue>> {
        cached(&SKILL_DEF, (game.to_string(), id.to_string()), || {
            game_db
                .query_row_c("SELECT data FROM skills WHERE game = ?1 AND granted_effect_id = ?2", (game, id), |r| r.get::<_, String>(0))
                .optional()
                .ok()
                .flatten()
                .and_then(|d| serde_json::from_str(&d).ok())
                .map(std::sync::Arc::new)
        })
    };

    // Curses dadas por mods de item (ver `ItemSkill`): grupo próprio no fim,
    // pra não mexer nos índices dos grupos das gems. Sem supports.
    let mut item_skill_groups: HashSet<i64> = HashSet::new();
    {
        let mut next_group = gems.iter().map(|g| g.group).max().map_or(0, |g| g + 1);
        for is in item_skills {
            let Some(d) = def(&is.skill_id) else {
                notes.push(format!("{}: skill {} not in the game DB.", is.source, is.skill_id));
                continue;
            };
            if !names(d.get("skillTypes")).iter().any(|t| t == "AppliesCurse") {
                continue;
            }
            let name = d.get("name").and_then(|n| n.as_str()).unwrap_or(&is.skill_id).to_string();
            let level = snap_level(&stored_levels(game_db, game, &is.skill_id), is.level.max(1));
            gems.push(GemRow {
                group: next_group,
                slot: is.slot.clone(),
                name,
                id: Some(is.skill_id.clone()),
                support: false,
                level,
                quality: 0,
                source: is.slot.clone(),
                host: None,
                item: is.item.clone(),
                raw_level: Some(level),
                granted: true,
                from_support: None,
                level_bonus: vec![],
                quality_bonus: vec![],
                gem: gem_info(game_db, game, &is.skill_id),
                explode: None,
            });
            item_skill_groups.insert(next_group);
            next_group += 1;
        }
        // Explosões: um grupo, uma skill por fonte (sem supports).
        if !explodes.is_empty() && def("EnemyExplode").is_some() {
            for x in explodes {
                gems.push(GemRow {
                    group: next_group,
                    slot: None,
                    name: format!("On Kill Monster Explosion ({})", x.source),
                    id: Some("EnemyExplode".into()),
                    support: false,
                    level: 1,
                    quality: 0,
                    source: Some("Explode".into()),
                    host: None,
                    item: None,
                    raw_level: Some(1),
                    granted: true,
                    from_support: None,
                    level_bonus: vec![],
                    quality_bonus: vec![],
                    gem: None,
                    explode: Some(x.clone()),
                });
            }
            item_skill_groups.insert(next_group);
        }
    }

    let mut out = vec![];
    let mut admin_old = false;
    // A mesma skill aparece às vezes duas vezes (dada pela arma e no slot de
    // skills) — fica a primeira com o mesmo conjunto de supports.
    let mut seen: HashSet<(String, Vec<String>)> = HashSet::new();
    let groups: Vec<i64> = {
        let mut g: Vec<i64> = gems.iter().map(|g| g.group).collect();
        g.dedup();
        g
    };
    // `additionalGrantedEffectId1..N` de cada gem (Data.lua
    // `grantedEffectList`); BD do Admin sem a coluna → nenhum + aviso.
    let mut admin_no_extra = false;
    let gem_effects = crate::build_edit::gem_effects(conn, game, character);
    let mut extra_ids = |id: &str| -> Vec<String> {
        // Estático; `gems` só tem índice por `game` → scan por chamada (~1 s
        // no samply). Cache (None = BD do Admin sem a coluna).
        let got = cached(&EXTRA_IDS, (game.to_string(), id.to_string()), || extra_ids_db(game_db, game, id));
        match got {
            Some(v) => v,
            None => {
                admin_no_extra = true;
                vec![]
            }
        }
    };
    // Dois passes (CalcPerform.lua): o 1º só recolhe os buffs/auras de cada
    // skill, que entram no ModDb do jogador; o 2º calcula as skills com eles.
    let mut buffs: Vec<Buff> = vec![];
    let notes_start = notes.len();
    for pass in 0..2 {
    seen.clear();
    out.clear();
    for &group in &groups {
        let in_group: Vec<&GemRow> = gems.iter().filter(|g| g.group == group).collect();
        // Gem ativa onde outra está metida (gem meta: Ancestral Cry dentro
        // do Ferocious Roar) → é tab dessa.
        let holder = |g: &GemRow| -> Option<String> {
            let host = g.host.as_ref()?;
            in_group
                .iter()
                .find(|o| !o.support && o.item.as_ref() == Some(host) && g.item.as_ref() != Some(host))
                .map(|o| o.name.clone())
        };
        let main_name = in_group
            .iter()
            .find(|g| !g.support && holder(g).is_none())
            .map(|g| g.name.clone());
        // CalcSetup.lua: cada efeito da gem que não é support vira uma skill
        // (com as supports do grupo); efeitos support entram no grupo.
        let mut supports: Vec<SupportRow> = vec![];
        let mut actives: Vec<(GemRow, String)> = vec![];
        for g in &in_group {
            let parent = if g.support {
                main_name.clone().unwrap_or_else(|| g.name.clone())
            } else {
                holder(g).unwrap_or_else(|| g.name.clone())
            };
            let own_support = g.support.then_some(supports.len());
            if g.support {
                supports.push(SupportRow {
                    gem: (*g).clone(),
                    def: g.id.as_deref().and_then(def),
                });
            } else {
                // PoE1 gems Vaal: `grantedEffectList` = {efeito da gem, o
                // `secondaryGrantedEffectId`} (Vaal Haste: a Vaal, com souls e
                // sem reserva; Haste: a aura reservada). CalcSetup: cada um é
                // uma skill; os que têm GlobalEffect (buffs/auras) só se
                // `enableGlobal{n}` (default do import: 1 ligado, 2 não).
                let second = match (game, g.id.as_deref()) {
                    ("poe1", Some(id)) => {
                        cached(&VAAL_SECOND, (game.to_string(), id.to_string()), || vaal_second_db(game_db, game, id))
                    }
                    _ => None,
                };
                match (second, g.id.as_deref()) {
                    (Some(sid), Some(id)) => {
                        let on = |n: i64, d: Option<&std::sync::Arc<JsonValue>>| {
                            !d.is_some_and(|d| has_global_effect(d)) || crate::build_edit::gem_effect_on(&gem_effects, id, n)
                        };
                        if on(1, def(id).as_ref()) {
                            actives.push(((*g).clone(), parent.clone()));
                        }
                        if let Some(sd) = def(&sid).filter(|sd| on(2, Some(sd))) {
                            let mut row = (*g).clone();
                            row.name = sd.get("name").and_then(|n| n.as_str()).map(String::from).unwrap_or_else(|| sid.clone());
                            row.id = Some(sid);
                            actives.push((row, parent.clone()));
                        }
                    }
                    _ => actives.push(((*g).clone(), parent.clone())),
                }
            }
            let Some(id) = g.id.as_deref() else {
                continue;
            };
            for eid in extra_ids(id) {
                let Some(ed) = def(&eid) else {
                    continue;
                };
                let is_support = ed.get("support").and_then(|v| v.as_bool()) == Some(true);
                let own_name = ed
                    .get("name")
                    .and_then(|n| n.as_str())
                    .filter(|n| !n.starts_with("Support"))
                    .map(String::from);
                let mut row = (*g).clone();
                row.id = Some(eid.clone());
                row.support = is_support;
                row.granted = true;
                row.name = match (is_support, own_name) {
                    (true, _) | (false, None) => format!("{} (embutida)", g.name),
                    (false, Some(n)) => n,
                };
                row.from_support = own_support;
                // Supports do PoE2 não têm nível; o PoB importa-as com 20
                // (só fica se nenhuma skill do grupo for suportada por ela).
                if g.support && g.raw_level.is_none() {
                    row.level = 20;
                }
                if is_support {
                    supports.push(SupportRow { gem: row, def: Some(ed) });
                } else {
                    actives.push((row, parent.clone()));
                }
            }
        }
        // Supports dadas pelo item onde as gems do grupo estão (ou por todos).
        for is in item_supports.iter().filter(|_| !item_skill_groups.contains(&group)) {
            let in_item = |g: &&&GemRow| is.item.is_none() || g.host.as_ref() == is.item.as_ref();
            let Some(base) = in_group.iter().find(in_item) else { continue };
            if supports.iter().any(|s| s.gem.id.as_deref() == Some(is.skill_id.as_str())) {
                continue;
            }
            let Some(sd) = def(&is.skill_id) else { continue };
            let mut row = (*base).clone();
            row.id = Some(is.skill_id.clone());
            row.name = format!("{} ({})", sd.get("name").and_then(|n| n.as_str()).unwrap_or(&is.skill_id), is.source);
            row.support = true;
            row.granted = true;
            row.level = is.level;
            row.raw_level = Some(is.level);
            row.quality = 0;
            row.level_bonus = vec![];
            row.quality_bonus = vec![];
            row.from_support = None;
            supports.push(SupportRow { gem: row, def: Some(sd) });
        }
        // Skill dada por support herda o nível final da 1ª skill do grupo
        // que essa support suporta (PoB2 PR #2521, CalcActiveSkill.lua).
        let inherited: Vec<Option<(i64, Vec<Contribution>)>> = actives
            .iter()
            .map(|(a, _)| {
                let k = a.from_support?;
                actives.iter().find_map(|(o, _)| {
                    if o.from_support.is_some() {
                        return None;
                    }
                    let od = def(o.id.as_deref()?)?;
                    (support_compat(&od, &supports).1[k] != Fit::No).then(|| (o.level, o.level_bonus.clone()))
                })
            })
            .collect();
        for ((active, _), inh) in actives.iter_mut().zip(inherited) {
            if let Some((level, bonus)) = inh {
                active.level = level;
                active.level_bonus = bonus;
            }
        }
        // Curses do grupo (instâncias de reserva da Blasphemy).
        let curses_in_group = actives
            .iter()
            .filter(|(a, _)| {
                a.id.as_deref()
                    .and_then(&def)
                    .is_some_and(|d| names(d.get("skillTypes")).iter().any(|t| t == "AppliesCurse"))
            })
            .count();
        // Munições da besta do grupo (CalcOffence `calcCrossbowAmmoStats`):
        // a skill "Load X" da mesma gem dá o nº de bolts e o reload.
        let ammos: Vec<(GemRow, std::sync::Arc<JsonValue>)> = actives
            .iter()
            .filter_map(|(a, _)| {
                let d = a.id.as_deref().and_then(&def)?;
                names(d.get("skillTypes")).iter().any(|t| t == "CrossbowAmmoSkill").then(|| (a.clone(), d))
            })
            .collect();
        for (active, parent) in &actives {
            let ammo = ammos.iter().find(|(a, _)| a.item == active.item && a.id != active.id).cloned();
            let Some(id) = active.id.as_deref() else {
                continue;
            };
            let mut sup_ids: Vec<String> =
                supports.iter().filter_map(|s| s.gem.id.clone()).collect();
            sup_ids.sort();
            if !seen.insert((id.to_string(), sup_ids)) {
                continue;
            }
            let Some(d) = def(id) else {
                out.push(SkillOut {
                    group,
                    name: active.name.clone(),
                    level: active.level,
                    quality: active.quality,
                    source: active.source.clone(),
                    kind: "other".into(),
                    types: vec![],
                    icon: None,
                    description: None,
                    stat_lines: vec![],
                    supports: vec![],
                    hand: None,
                    damage: vec![],
                    stats: HashMap::new(),
                    notes: vec![
                        "Skill without a definition in the game DB (Admin → import Levels).".into(),
                    ],
                    part: None,
                    parent: parent.clone(),
                    wrong_set: false,
                    weapon_set: None,
                    bound_set: None,
                });
                continue;
            };
            // Explosão: só "This Source Only" (cada fonte é uma skill).
            let parts: Vec<Part> = if active.explode.is_some() { parts_of(&d).into_iter().take(1).collect() } else { parts_of(&d) };
            for part in parts {
                let start = db.mods.len();
                let nb = buffs.len();
                let r = skill(
                    game,
                    c,
                    db,
                    hands,
                    &global_map,
                    group,
                    active,
                    &d,
                    &supports,
                    game_db,
                    &part,
                    if pass == 0 { Some(&mut buffs) } else { None },
                    curses_in_group,
                    ammo.as_ref(),
                );
                for b in buffs.iter_mut().skip(nb) {
                    b.group = group;
                }
                // Erro a meio: tira os mods que a skill já tinha posto.
                if r.is_err() {
                    db.truncate_mods(start);
                    db.skill = None;
                }
                match r {
                    Ok(mut s) => {
                        s.parent = parent.clone();
                        out.push(s)
                    }
                    Err(e) if e == "ADMIN_OLD" => admin_old = true,
                    Err(e) => notes.push(format!("{}: {e}", active.name)),
                }
            }
        }
    }
    if pass == 0 {
        notes.truncate(notes_start);
        if let Some((fb, keep)) = fixed {
            // Wither vem dos mods do jogador (WitherEffect), não do grupo:
            // fica o deste set.
            let of_group = |b: &Buff| keep.contains(&b.group) && b.name != "Wither";
            buffs.retain(|b| !of_group(b));
            buffs.extend(fb.iter().filter(|b| of_group(b)).cloned());
        }
        apply_buffs(db, &buffs, &mut notes);
        // Buffs de combate (Onslaught, Arcane Surge...) depois dos das
        // skills, como o `doActorMisc` do PoB.
        super::combat_buffs(db, game, c);
        if game == "poe1" {
            non_damaging_ailments(db, c);
        }
    }
    }
    if admin_no_extra {
        notes.push("The game DB doesn't have the extra gem skills (Walking Calamity's Meteors, Poison Spores' Toxic Pustule...) — in the Admin, import the Gems again.".into());
    }
    if admin_old {
        notes.push("The game DB doesn't have the full gem levels yet — in the Admin, import the Levels again (and export the pack).".into());
    }
    (out, notes, buffs)
}

// Junta os buffs com o mesmo nome (`mergeBuff`: por mod igual fica o maior)
// e põe-nos no ModDb do jogador, com as condições AffectedBy*.
fn apply_buffs(db: &mut ModDb, buffs: &[Buff], notes: &mut Vec<String>) {
    // Curses (CalcPerform "Assign curses to slots"): até ao limite, por
    // prioridade, no máximo uma Mark; as outras ficam de fora.
    let limit = if db.flag("CurseLimitIsMaximumPowerCharges", GLOBAL) {
        db.multipliers.get("PowerChargeMax").copied().unwrap_or(0.)
    } else {
        1. + db.sum("BASE", &["EnemyCurseLimit"])
    }
    .max(0.) as usize;
    let mut slots: Vec<&Buff> = vec![];
    let mut mark_slotted = false;
    for c in buffs.iter().filter(|b| b.kind == "Curse") {
        let mut slot = None;
        for i in 0..limit {
            if c.mark && mark_slotted {
                slot = None;
                break;
            }
            match slots.get(i) {
                None => {
                    slot = Some(i);
                    break;
                }
                Some(s) if s.name == c.name => {
                    slot = (s.priority < c.priority).then_some(i);
                    break;
                }
                Some(s) if s.priority < c.priority => slot = Some(i),
                _ => {}
            }
        }
        if let Some(i) = slot {
            if slots.get(i).is_some_and(|s| s.mark) {
                mark_slotted = false;
            }
            if i < slots.len() {
                slots[i] = c;
            } else {
                slots.push(c);
            }
            mark_slotted |= c.mark;
        }
    }
    // `Multiplier:CurseOnEnemy` (CalcPerform): nº de curses realmente no
    // inimigo (até ao limite) — usado por mods "per Curse on target"
    // (ex. gain X% of Damage as Extra Chaos/Physical per Curse).
    db.multipliers.insert("CurseOnEnemy".into(), slots.len() as f64);
    if let Some(e) = db.enemy.as_deref_mut() {
        e.multipliers.insert("CurseOnEnemy".into(), slots.len() as f64);
    }
    if !slots.is_empty() {
        if let Some(e) = db.enemy.as_deref_mut() {
            e.conditions.insert("Cursed".into(), true);
            for c in &slots {
                if c.mark {
                    e.conditions.insert("Marked".into(), true);
                }
                e.conditions.insert(format!("AffectedBy{}", c.name.replace(' ', "")), true);
                for (n, kind, v, flags, kw, tags) in &c.mods {
                    e.add_tagged(n, kind, *v, &format!("Curse: {}", c.name), *flags, *kw, 0, tags.clone());
                }
            }
        }
        let names: Vec<&str> = slots.iter().map(|c| c.name.as_str()).collect();
        notes.push(format!("Curses on the enemy: {}.", names.join(", ")));
    }
    let buffs: Vec<&Buff> = buffs.iter().filter(|b| b.kind != "Curse").collect();
    let mut merged: Vec<&Buff> = vec![];
    let mut mods: Vec<(String, (String, String, f64, i64, i64, Vec<JsonValue>))> = vec![];
    for b in buffs {
        if !merged.iter().any(|m| m.name == b.name) {
            merged.push(b);
        }
        for m in &b.mods {
            match mods.iter_mut().find(|(n, x)| *n == b.name && x.0 == m.0 && x.1 == m.1 && x.3 == m.3 && x.4 == m.4 && x.5 == m.5) {
                Some((_, x)) => {
                    if m.2 > x.2 {
                        x.2 = m.2;
                    }
                }
                None => mods.push((b.name.clone(), m.clone())),
            }
        }
    }
    for b in &merged {
        db.conditions.insert(format!("AffectedBy{}", b.name.replace(' ', "")), true);
        if b.kind == "Aura" {
            db.conditions.insert("AffectedByAura".into(), true);
        }
    }
    for (name, (n, kind, v, flags, kw, tags)) in mods {
        let kind_label = merged.iter().find(|b| b.name == name).map_or("Buff", |b| b.kind.as_str());
        let src = format!("{kind_label}: {name}");
        if kind_label.ends_with("Debuff") {
            if let Some(e) = db.enemy.as_deref_mut() {
                e.conditions.insert(format!("AffectedBy{}", name.replace(' ', "")), true);
                e.add_tagged(&n, &kind, v, &src, flags, kw, 0, tags);
            }
        } else {
            db.add_tagged(&n, &kind, v, &src, flags, kw, 0, tags);
        }
    }
    // Exposure (CalcPerform.lua): a maior {Elemento}Exposure no inimigo, com
    // ExtraExposure e {Elemento}ExposureEffect do jogador → −resistência.
    for el in ["Fire", "Cold", "Lightning"] {
        let extra = db.sum("BASE", &["ExtraExposure", &format!("Extra{el}Exposure")]);
        let eff = db.sum("INC", &[&format!("{el}ExposureEffect")]);
        let min = db.override_c("ExposureMin", GLOBAL);
        let Some(e) = db.enemy.as_deref_mut() else { continue };
        let self_more = e.more_c(&["ExposureEffectOnSelf"], GLOBAL);
        let best = e
            .of("BASE", &[&format!("{el}Exposure")], GLOBAL)
            .map(|(m, v)| (((v + extra) * (1. + eff / 100.) * self_more).floor(), m.source.clone()))
            .fold(None::<(f64, String)>, |a, b| if a.as_ref().is_none_or(|a| b.0 > a.0) { Some(b) } else { a });
        if let Some((mut mag, src)) = best.filter(|b| b.0 > 0.) {
            if let Some(m) = min {
                mag = mag.max(m);
            }
            e.add(&format!("Condition:Has{el}Exposure"), "FLAG", 1., "Exposure");
            e.add("Condition:HasExposure", "FLAG", 1., "Exposure");
            e.add(&format!("{el}Resist"), "BASE", -mag, &format!("{src} (Exposure)"));
            db.conditions.insert("AppliedExposureRecently".into(), true);
        }
    }
    if !merged.is_empty() {
        let names: Vec<&str> = merged.iter().map(|b| b.name.as_str()).collect();
        notes.push(format!("Active buffs (from skills): {}.", names.join(", ")));
    }
}

// CalcPerform.lua "Calculate maximum and apply the strongest non-damaging
// ailments" (PoE1, depois do `doActorMisc`): o efeito de Chill/Shock/Scorch/
// Brittle/Sap no inimigo vem do `{A}Val` do inimigo (Configuração: "Effect of
// Shock") ou dos `{A}Base/Override/Minimum` do jogador (× Enemy{A}Effect do
// jogador × Self{A}Effect do inimigo), limitado ao máximo, e vira mods no
// inimigo (Shock → DamageTaken INC, Chill → ActionSpeed, Scorch →
// ElementalResist, Brittle → SelfCritChance, Sap → Damage MORE). Genérico:
// qualquer fonte que dê estes mods. Data.lua `nonDamagingAilment` (PoE1).
fn non_damaging_ailments(db: &mut ModDb, c: &Constants) {
    use serde_json::json;
    // (ailment, condição, precisão); o máximo é valor de jogo (game DB
    // `{ail}MaxEffect`).
    const AILMENTS: [(&str, &str, i32); 5] = [
        ("Chill", "Chilled", 0),
        ("Shock", "Shocked", 0),
        ("Scorch", "Scorched", 0),
        ("Brittle", "Brittle", 2),
        ("Sap", "Sapped", 0),
    ];
    let calc_mod = |d: &ModDb, n: &str| (1. + d.sum("INC", &[n]) / 100.) * d.more_c(&[n], GLOBAL);
    for (ail, cond, prec) in AILMENTS {
        let data_max = c.k("gameConstants", &format!("{ail}MaxEffect"));
        let (base_n, ov_n, min_n) = (format!("{ail}Base"), format!("{ail}Override"), format!("{ail}Minimum"));
        let val_n = format!("{ail}Val");
        let player_mods: Vec<(String, f64, String)> = db
            .of("BASE", &[&base_n, &ov_n, &min_n], GLOBAL)
            .map(|(m, v)| (m.name.clone(), v, m.source.clone()))
            .collect();
        let enemy_more = |n: &str| db.enemy.as_deref().map_or(0., |e| e.sum("BASE", &[n]));
        let enemy_val = enemy_more(&val_n);
        let Some(e) = db.enemy.as_deref() else { return };
        let blocked = e.flag(&format!("Condition:Already{cond}"), GLOBAL)
            || e.flag(&format!("{ail}Immune"), GLOBAL)
            || e.flag("ElementalAilmentImmune", GLOBAL)
            || e.sum("BASE", &[&format!("Avoid{ail}"), "AvoidAilments", "AvoidElementalAilments"]) >= 100.;
        if !(enemy_val > 0. || player_mods.iter().any(|m| m.1 != 0.)) || blocked {
            continue;
        }
        let enemy_eff = calc_mod(db, &format!("Enemy{ail}Effect"));
        let self_eff = calc_mod(e, &format!("Self{ail}Effect"));
        let (mut ov, mut minimum) = (0f64, 0f64);
        let mut new_player: Vec<(f64, String)> = vec![];
        let mut set_cond = false;
        for (name, v, src) in &player_mods {
            let scales = *name == base_n || *name == min_n;
            let mut effect = *v;
            if scales {
                effect *= enemy_eff;
            }
            effect *= self_eff;
            if *name == ov_n {
                set_cond = true;
            }
            if scales {
                new_player.push((effect, src.clone()));
                if *name == min_n {
                    minimum += effect;
                }
            }
            ov = ov.max(effect).max(minimum);
        }
        let max = db
            .override_c(&format!("{ail}Max"), GLOBAL)
            .unwrap_or_else(|| data_max + db.sum("BASE", &[&format!("{ail}Max")]));
        let p = 10f64.powi(prec);
        let current = (ov.max(enemy_val).min(max) * p).floor() / p;
        let can_stack = |n: &str| db.flag(n, GLOBAL);
        let stacks_max = |n: &str| db.override_c(n, GLOBAL).unwrap_or_else(|| db.sum("BASE", &[n]));
        let cond_tag = json!({"type": "Condition", "var": cond});
        let mut enemy_mods: Vec<(String, &str, f64, &str, Vec<JsonValue>)> = vec![];
        match ail {
            "Chill" => {
                enemy_mods.push(("ActionSpeed".into(), "INC", -current, "Chill", vec![cond_tag.clone()]));
                if db.flag("ChillEffectIncDamageTaken", GLOBAL) {
                    enemy_mods.push(("DamageTaken".into(), "INC", current, "Chill", vec![cond_tag.clone()]));
                } else if db.flag("ChillEffectIncColdDamageTaken", GLOBAL) || db.flag("ChillingAreaIncColdDamageTaken", GLOBAL) {
                    enemy_mods.push(("ColdDamageTaken".into(), "INC", current, "Chill", vec![cond_tag.clone()]));
                }
                if db.flag("ChillEffectLessDamageDealt", GLOBAL) {
                    enemy_mods.push(("Damage".into(), "MORE", -current / 2., "Chill", vec![cond_tag.clone()]));
                }
            }
            "Shock" | "Scorch" => {
                let (n, v) = if ail == "Shock" { ("DamageTaken", current) } else { ("ElementalResist", -current) };
                let kind = if ail == "Shock" { "INC" } else { "BASE" };
                let mut tags = vec![cond_tag.clone()];
                if can_stack(&format!("{ail}CanStack")) {
                    let lim = stacks_max(&format!("{ail}StacksMax"));
                    tags.push(json!({"type": "Multiplier", "var": format!("{ail}Stacks"), "limit": lim}));
                }
                enemy_mods.push((n.into(), kind, v, ail, tags));
            }
            "Brittle" => enemy_mods.push(("SelfCritChance".into(), "BASE", current, "Brittle", vec![cond_tag.clone()])),
            _ => enemy_mods.push(("Damage".into(), "MORE", -current, "Sap", vec![cond_tag.clone()])),
        }
        let stacked_shock = ail == "Shock" && can_stack("ShockCanStack");
        let shock_stacks = stacked_shock.then(|| {
            let lim = stacks_max("ShockStacksMax");
            current * e.sum("BASE", &["Multiplier:ShockStacks"]).min(lim)
        });
        for (effect, src) in new_player {
            db.add(&ov_n, "BASE", effect, &src);
        }
        let Some(e) = db.enemy.as_deref_mut() else { return };
        if set_cond {
            e.add(&format!("Condition:{cond}"), "FLAG", 1., "Override");
        }
        for (n, kind, v, src, tags) in enemy_mods {
            e.add_tagged(&n, kind, v, src, 0, 0, 0, tags);
        }
        e.add_tagged(&format!("Condition:Already{cond}"), "FLAG", 1., "", 0, 0, 0, vec![cond_tag]);
        // "Update chill and shock multipliers" (Multiplier:ChillEffect/ShockEffect).
        if matches!(ail, "Chill" | "Shock") {
            let cur = if ail == "Shock" { shock_stacks.unwrap_or(current) } else { current };
            let mult_n = format!("Multiplier:{ail}Effect");
            let have = e.sum("BASE", &[&mult_n]);
            if have < cur {
                e.add(&mult_n, "BASE", cur - have, "");
            }
        }
    }
}

// PoB1: o convertido herda os mods dos tipos por onde passou.
fn chain(
    t: usize,
    types: &mut Vec<&'static str>,
    base: &[(f64, f64); 5],
    conv: &[[f64; 5]; 5],
    gain: &[[f64; 5]; 5],
    m: &dyn Fn(&[&str]) -> f64,
) -> (f64, f64) {
    types.push(ORDER[t]);
    let (mut amin, mut amax) = (0., 0.);
    for o in 0..t {
        let k = conv[o][t] + gain[o][t];
        if k > 0. {
            let (a, b) = chain(o, types, base, conv, gain, m);
            amin += a * k;
            amax += b * k;
        }
    }
    let r = if base[t].1 == 0. && base[t].0 == 0. {
        (amin, amax)
    } else {
        let x = m(types);
        (base[t].0 * x + amin, base[t].1 * x + amax)
    };
    types.pop();
    r
}

#[allow(clippy::too_many_arguments)]
fn skill(
    game: &str,
    c: &Constants,
    db: &mut ModDb,
    hands: &[HandCtx],
    global_map: &HashMap<String, JsonValue>,
    group: i64,
    active: &GemRow,
    d: &JsonValue,
    supports: &[SupportRow],
    game_db: &Connection,
    part: &Part,
    buffs: Option<&mut Vec<Buff>>,
    curses_in_group: usize,
    ammo: Option<&(GemRow, std::sync::Arc<JsonValue>)>,
) -> Result<SkillOut, String> {
    let id = active.id.as_deref().unwrap_or_default();
    let set = set_at(d, part.set);
    // Tipos da skill já com os `addSkillTypes` das supports compatíveis.
    let (types, applies_list) = support_compat(d, supports);
    let has_type = |t: &str| types.iter().any(|x| x == t);
    let mut base_flags: HashSet<String> = set
        .get("baseFlags")
        .or_else(|| d.get("baseFlags"))
        .and_then(|b| b.as_object())
        .map(|o| {
            o.iter()
                .filter(|(_, v)| v.as_bool() == Some(true))
                .map(|(k, _)| k.clone())
                .collect()
        })
        .unwrap_or_default();
    let mut notes: Vec<String> = vec![];
    let mut skipped = 0usize;
    let mut skill_data: HashMap<String, f64> = HashMap::new();
    let mut flags_set: HashSet<String> = HashSet::new();
    // Mods GlobalEffect: (tipo, nome do buff, effectCond, modCond, stackVar, mod).
    let mut buff_mods: Vec<(String, String, Option<String>, Option<String>, Option<String>, SkillMod)> = vec![];
    let skill_name = d.get("name").and_then(|n| n.as_str()).unwrap_or(&active.name).to_string();
    let start = db.mods.len();
    // Daqui em diante = `skillModList` do PoB (arredondamento dos MORE).
    db.skill_start = start;
    // `baseMods` do statSet (CalcActiveSkill `mergeSkillInstanceMods`:
    // `modList:AddList(set.baseMods)`), ex. showAverage do Stomping Ground.
    for m in set.get("baseMods").and_then(|b| b.as_array()).into_iter().flatten() {
        let Some(name) = m.get("name").and_then(|n| n.as_str()) else { continue };
        let kind = m.get("type").and_then(|t| t.as_str()).unwrap_or("BASE");
        let tags = mod_tags(m);
        let num = |v: &JsonValue| v.as_f64().or_else(|| v.as_bool().map(|b| if b { 1. } else { 0. }));
        match (kind, m.get("value")) {
            ("LIST", Some(v)) if name == "SkillData" => {
                if !skill_part_ok(&tags, part.part) {
                    continue;
                }
                if let (Some(k), Some(x)) = (v.get("key").and_then(|k| k.as_str()), v.get("value").and_then(num)) {
                    skill_data.insert(k.to_string(), x);
                }
            }
            ("LIST", _) | ("OVERRIDE", _) => skipped += 1,
            ("FLAG", _) if tags.is_empty() => {
                flags_set.insert(name.to_string());
            }
            (_, Some(v)) => {
                let Some(x) = num(v) else { continue };
                db.add_tagged(
                    name,
                    kind,
                    x,
                    &format!("Skill: {}", active.name),
                    m.get("flags").and_then(|f| f.as_i64()).unwrap_or(0),
                    m.get("keywordFlags").and_then(|f| f.as_i64()).unwrap_or(0),
                    0,
                    tags,
                );
            }
            _ => {}
        }
    }

    // statMap da skill (do statSet ou da raiz) com fallback pro global.
    // As supports usam o statSet principal delas.
    let active_def = d;
    let lookup = |def: &JsonValue, stat: &str| -> Option<JsonValue> {
        let set = if std::ptr::eq(def, active_def) { set_at(def, part.set) } else { main_set(def) };
        set.get("statMap")
            .and_then(|m| m.get(stat))
            .or_else(|| def.get("statMap").and_then(|m| m.get(stat)))
            .or_else(|| global_map.get(stat))
            .cloned()
    };
    let mut merge = |def: &JsonValue,
                     stats: &HashMap<String, f64>,
                     source: &str,
                     db: &mut ModDb,
                     base_flags: &mut HashSet<String>| {
        for (stat, v) in stats {
            let Some(entry) = lookup(def, stat) else {
                continue;
            };
            let (mods, s) = stat_mods(&entry, *v, base_flags);
            skipped += s;
            for mut m in mods {
                // `checkForScalarMultiplier`: Multiplier com scalar
                // (ConsumedPowerChargeEffect) escala o valor.
                if let Some(sc) = m.tags.iter().find_map(|t| t["scalar"].as_str()) {
                    let k = 1. + db.sum("BASE", &[&format!("Multiplier:{sc}")]) / 100.;
                    if let ModValue::Num(v) = &mut m.value {
                        *v *= k;
                    }
                }
                if let Some(g) = m.tags.iter().find(|t| t["type"] == "GlobalEffect").cloned() {
                    let kind = g["effectType"].as_str().unwrap_or("").to_string();
                    if matches!(kind.as_str(), "Buff" | "Aura" | "Guard" | "Debuff" | "AuraDebuff" | "Curse") && matches!(m.value, ModValue::Num(_) | ModValue::Flag) {
                        let name = g["effectName"].as_str().map(String::from).unwrap_or_else(|| skill_name.clone());
                        let s = |k: &str| g[k].as_str().map(String::from);
                        buff_mods.push((kind, name, s("effectCond"), s("modCond"), s("effectStackVar"), m));
                    } else {
                        // CurseBuff/warcries/links: ainda não.
                        skipped += 1;
                    }
                    continue;
                }
                match m.value {
                    ModValue::Num(v) => db.add_tagged(
                        &m.name,
                        &m.kind,
                        v,
                        source,
                        m.flags,
                        m.keyword_flags,
                        0,
                        m.tags,
                    ),
                    // Flags com condições entram no ModDb (`Flag`), as outras
                    // decidem logo (ex. DealNoFire).
                    ModValue::Flag if !m.tags.is_empty() => {
                        db.add_tagged(&m.name, "FLAG", 1., source, m.flags, m.keyword_flags, 0, m.tags)
                    }
                    ModValue::Flag => {
                        // Também no ModDb (truncado no fim da skill): o que lê
                        // `db.flag` (eff_mult, conversões…) vê as flags da
                        // skill como o skillModList do PoB.
                        db.add_tagged(&m.name, "FLAG", 1., source, m.flags, m.keyword_flags, 0, vec![]);
                        flags_set.insert(m.name);
                    }
                    ModValue::SkillData(_, _) if !skill_part_ok(&m.tags, part.part) => {}
                    ModValue::SkillData(k, v) => {
                        // Tags `Multiplier` no SkillData (ex. "por ponto de
                        // qualidade do escudo"): o valor escala pelo
                        // multiplicador, como o EvalMod do PoB.
                        let mut v = v;
                        for t in m.tags.iter().filter(|t| t["type"] == "Multiplier") {
                            if let Some(var) = t["var"].as_str() {
                                v *= db.multiplier(var, GLOBAL);
                            }
                        }
                        skill_data.insert(k, v);
                    }
                }
            }
        }
    };

    // Nível/qualidade dados pelas supports (`supported_fire_skill_gem_level_+`
    // da Fire Mastery...): CalcActiveSkill `getSourceGemPropertyInfo` — só
    // gems a sério que não sejam supports; GemTag contra as tags da gem de
    // origem (Volcanic Steps herda as do Ancestral Cry). Limitado aos níveis
    // que a skill tem (`validateGemLevel`).
    let mut active = active.clone();
    // `Multiplier:SupportCount` (CalcActiveSkill): 1 por support aplicada
    // que não seja escondida — Uhtred's Augury/Exodus contam com isto.
    let support_count = supports
        .iter()
        .zip(&applies_list)
        .filter(|(s, f)| **f == Fit::Player && s.def.as_ref().is_some_and(|d| d.get("hidden").and_then(|h| h.as_bool()) != Some(true)))
        .count() as f64;
    if let Some(info) = active.gem.clone().filter(|_| active.from_support.is_none()) {
        for (SupportRow { gem: g, def: sd }, &fit) in supports.iter().zip(&applies_list) {
            let Some(sd) = sd.as_ref().filter(|_| fit == Fit::Player) else {
                continue;
            };
            let sid = g.id.as_deref().unwrap_or_default();
            let l = load_level(game_db, game, sd, sid, g.level, g.quality, 0, db.flag("GemlingQuality", GLOBAL))?;
            for (stat, v) in &l.stats {
                let Some(entry) = lookup(sd, stat) else { continue };
                let items: Vec<JsonValue> = match &entry {
                    JsonValue::Array(a) => a.clone(),
                    JsonValue::Object(o) => o.values().cloned().collect(),
                    _ => vec![],
                };
                for m in items.iter().filter(|m| m.get("name").and_then(|n| n.as_str()) == Some("SupportedGemProperty")) {
                    let p = &m["value"];
                    if p["keyword"] != "grants_active_skill" {
                        continue;
                    }
                    let tag_ok = mod_tags(m).iter().all(|t| match t["type"].as_str() {
                        Some("GemTag") => t["gemTag"].as_str().is_some_and(|x| info.tags.contains(&x.to_lowercase())),
                        Some("MultiplierThreshold") if t["var"] == "SupportCount" => {
                            let th = t["threshold"].as_f64().unwrap_or(0.);
                            if t["equals"] == true {
                                support_count == th
                            } else if t["upper"] == true {
                                support_count <= th
                            } else {
                                support_count >= th
                            }
                        }
                        _ => true,
                    });
                    if !tag_ok {
                        continue;
                    }
                    let n = p["value"].as_f64().unwrap_or(*v) as i64;
                    let c = Contribution {
                        source: format!("Support: {}", g.name),
                        mod_type: "BASE".into(),
                        value: n as f64,
                    };
                    match p["key"].as_str() {
                        Some("level") => {
                            active.level += n;
                            active.level_bonus.push(c);
                        }
                        Some("quality") => {
                            active.quality += n;
                            active.quality_bonus.push(c);
                        }
                        _ => {}
                    }
                }
            }
        }
        active.level = snap_level(&stored_levels(game_db, game, id), active.level.max(1));
    }
    let active = &active;
    let main = load_level(game_db, game, d, id, active.level, active.quality, part.set, db.flag("GemlingQuality", GLOBAL))?;
    // Stats da skill sem statMap (nem no PoB): ficam listadas nas notas,
    // pra se ver o que ainda não é calculado (ex. buff do Walking Calamity).
    // Flags (= 1) sem mapa são quase sempre visuais/de trigger — de fora.
    let mut unmapped: Vec<String> = main
        .stats
        .iter()
        .filter(|(k, v)| **v != 1. && lookup(d, k).is_none())
        .map(|(k, v)| format!("{k} = {v}"))
        .collect();
    unmapped.sort();
    if !unmapped.is_empty() {
        notes.push(format!(
            "Skill stats with no effect on the calculation (PoB doesn't map them either): {}",
            unmapped.join(", ")
        ));
    }
    merge(
        d,
        &main.stats,
        &format!("Skill: {}", active.name),
        db,
        &mut base_flags,
    );

    // Supports compatíveis (requireSkillTypes: alguma; excludeSkillTypes:
    // nenhuma — os operadores AND/OR/NOT do PoB1 são ignorados).
    let mut supports_out = vec![];
    let mut cost_mult = 1.;
    // Reserva vinda das supports (CalcActiveSkill: `reservationMultiplier`
    // → ReservationMultiplier MORE, `spiritReservationFlat` → ExtraSpirit).
    let mut res_mult = 1.;
    let mut extra_spirit = 0.;
    let mut support_level_data: Vec<(String, f64)> = Vec::new();
    for (k, (SupportRow { gem: g, def: sd }, &fit)) in supports.iter().zip(&applies_list).enumerate() {
        let Some(sd) = sd else {
            supports_out.push(SupportOut {
                name: g.name.clone(),
                id: g.item.clone(),
                level: g.level,
                level_bonus: g.level_bonus.clone(),
                applies: false,
                minion: false,
            });
            continue;
        };
        // Support embutida noutra gem, ou a que dá esta skill (Fiery Death
        // na tab Fiery Death): só se mostra onde se aplica.
        if (g.granted || active.from_support == Some(k)) && fit == Fit::No {
            continue;
        }
        supports_out.push(SupportOut {
            name: g.name.clone(),
            id: g.item.clone(),
            level: g.level,
            level_bonus: g.level_bonus.clone(),
            applies: fit != Fit::No,
            minion: fit == Fit::Minion,
        });
        if fit != Fit::Player {
            continue;
        }
        let sid = g.id.as_deref().unwrap_or_default();
        let l = load_level(game_db, game, sd, sid, g.level, g.quality, 0, db.flag("GemlingQuality", GLOBAL))?;
        // `SupportManaMultiplier` MORE (os dois PoB): 20 = ×1,2.
        if let Some(m) = extra(&l, "manaMultiplier") {
            cost_mult *= 1. + m / 100.;
        }
        if let Some(m) = extra(&l, "reservationMultiplier") {
            res_mult *= 1. + m / 100.;
        }
        extra_spirit += extra(&l, "spiritReservationFlat").unwrap_or(0.);
        // CalcActiveSkill: os campos do nível de cada efeito (supports
        // incluídas) passam para o skillData — ex. Blasphemy dá
        // manaReservationPercent à curse que suporta (vira aura com reserva).
        for k in ["manaReservationFlat", "manaReservationPercent", "lifeReservationFlat", "lifeReservationPercent", "spiritReservationPercent"] {
            if let Some(v) = extra(&l, k) {
                support_level_data.push((k.to_string(), v));
            }
        }
        merge(
            sd,
            &l.stats,
            &format!("Support: {}", g.name),
            db,
            &mut base_flags,
        );
    }
    skill_data.extend(support_level_data);
    if skipped > 0 {
        notes.push(format!(
            "{skipped} skill/support effect(s) not counted yet (unsupported buffs or conditions)."
        ));
    }
    // Skills com stages (CalcActiveSkill.lua multiStage: Flameblast...): o
    // statMap da skill dá `Multiplier:{Nome}MaxStages` e mods tipo
    // `Damage MORE X × Multiplier:{Nome}Stage`. O PoB, sem config de stages,
    // usa `{Nome}Stage = 1 + {Nome}MinimumStage` (por omissão 1, não o máximo).
    // Definimos esse multiplicador (senão o mod por-stage valia 0).
    {
        let sn: String = skill_name.chars().filter(|c| !c.is_whitespace()).collect();
        let max_stages = db.sum_c("BASE", &[&format!("Multiplier:{sn}MaxStages")], GLOBAL);
        if max_stages > 0. {
            let min_stage = db.sum_c("BASE", &[&format!("Multiplier:{sn}MinimumStage")], GLOBAL);
            let count = (1. + min_stage).min(max_stages);
            db.add(&format!("Multiplier:{sn}Stage"), "BASE", count, "Stages");
            db.add(&format!("Multiplier:{sn}StageAfterFirst"), "BASE", (count - 1.).max(0.), "Stages");
        }
    }
    // statMap pode ligar flags (`skillFlag`, ex. área).
    let attack = base_flags.contains("attack");
    let non_weapon = base_flags.contains("nonWeaponAttack");
    let spell = base_flags.contains("spell");
    let hit = base_flags.contains("hit")
        || has_type("Attack")
        || has_type("Damage")
        || has_type("Projectile");

    // CalcActiveSkill `effectiveRange`: meleeDistance (melee) ou
    // projectileDistance da Configuração (input ou placeholder 15/40).
    let skill_dist = {
        let k = if base_flags.contains("melee") { "meleeDistance" } else { "projectileDistance" };
        c.config_num.get(k).copied().unwrap_or_else(|| c.k("exilepanelConstants", k))
    };
    // ---- Flags da skill (CalcActiveSkill.lua) ----
    let mut flags = 0;
    if hit {
        flags |= mf::HIT;
    }
    // `nonWeaponAttack` (Repulsion Wave): sem arma, dano dos stats da skill,
    // mas conta como ataque pros mods (CalcActiveSkill skillModFlags).
    if attack || non_weapon {
        flags |= mf::ATTACK;
    } else {
        flags |= mf::CAST;
        if spell {
            flags |= mf::SPELL;
        }
    }
    if base_flags.contains("melee") {
        flags |= mf::MELEE;
    } else if base_flags.contains("projectile") {
        flags |= 0x400; // Projectile
    }
    // PoB1 `parts` podem ligar/desligar a área (Hexblast: Target / Explosion).
    match part.area {
        Some(true) => {
            base_flags.insert("area".into());
        }
        Some(false) => {
            base_flags.remove("area");
        }
        None => {}
    }
    if base_flags.contains("area") {
        flags |= 0x200; // Area
    }
    let mut kw = 0;
    if hit {
        kw |= kf::HIT;
    }
    for (t, k) in [
        ("Aura", 0x1),
        ("AppliesCurse", 0x2),
        ("Warcry", 0x4),
        ("Movement", 0x8),
        ("Vaal", 0x200),
        // KeywordFlag Trap/Mine/Totem/Brand (Global.lua), pros "Totem Damage".
        ("Trapped", 0x1000),
        ("RemoteMined", 0x2000),
        ("SummonsTotem", 0x4000),
        // Skill cast por um totem (ex. Grim Pillars sob Spell Totem) também é
        // "Totem" (keyword): apanha "Spells Cast by Totems have X% increased
        // Cast Speed" (Speed INC, Totem) e os nodes/suportes de totem.
        ("UsedByTotem", 0x4000),
        ("Brand", 0x10_0000),
        ("Lightning", kf::LIGHTNING),
        ("Cold", kf::COLD),
        ("Fire", kf::FIRE),
        ("Chaos", kf::CHAOS),
        ("Physical", kf::PHYSICAL),
        ("Attack", kf::ATTACK),
    ] {
        if has_type(t) {
            kw |= k;
        }
    }
    // CalcActiveSkill: KeywordFlag.Spell só pra skills Spell SEM a baseFlag
    // `cast` (ex. explosão do Herald of Ice, "not affected by modifiers to
    // spell damage": os "Adds X to Y Damage to Spells" não lhe chegam).
    if has_type("Spell") && !base_flags.contains("cast") {
        kw |= kf::SPELL;
    }

    // ---- Arma (ataques): a 1ª mão com tipo aceite pela skill ----
    // `shieldAttack` (Raise Shield): ataque de off-hand com o escudo
    // (CalcActiveSkill.lua `weapon2Attack`), não com a arma da mão principal.
    let shield_attack = base_flags.contains("shieldAttack");
    let weapon_types: Vec<String> = names(d.get("weaponTypes"));
    let accepts = |h: &HandCtx| {
        if shield_attack {
            // Só a hand do escudo; precisa de escudo equipado (hand sintética).
            return h.shield;
        }
        if h.shield {
            return false;
        }
        weapon_types.is_empty()
            || h.kind.as_deref().is_some_and(|k| {
                weapon_types
                    .iter()
                    .any(|w| w == k || (k == "Warstaff" && w == "Staff") || k.ends_with(w.as_str()))
            })
            || (h.kind.is_none() && weapon_types.iter().any(|w| w == "None"))
            || (h.as_staff && weapon_types.iter().any(|w| w == "Staff"))
            || (h.as_mace && weapon_types.iter().any(|w| w == "One Hand Mace"))
    };
    let is_mace_skill = weapon_types.iter().any(|w| w == "One Hand Mace");
    let facebreaker: Option<HandCtx> = hands
        .iter()
        .find(|h| attack && accepts(h) && is_mace_skill && h.mace_weapon.is_some())
        .map(|h| HandCtx { weapon: h.mace_weapon.clone().unwrap(), label: "Facebreaker".into(), ..h.clone() });
    let hand = if facebreaker.is_some() {
        facebreaker.as_ref()
    } else if attack {
        hands.iter().find(|h| accepts(h))
    } else {
        None
    };
    // CalcActiveSkill: skill com `weaponTypes` sem arma compatível fica
    // desativada mesmo sem ser ataque (munições "Load X" da besta).
    let wrong_set = (attack && hand.is_none())
        || (!weapon_types.is_empty() && facebreaker.is_none() && !hands.iter().any(|h| accepts(h)));
    if wrong_set {
        notes.push(format!(
            "Needs {} — not in the active weapon set.",
            weapon_types.join(" / ")
        ));
    }
    if let Some(h) = hand {
        flags |= h.flags;
        // CalcActiveSkill.lua: ataque com arco ganha o KeywordFlag Bow
        // ("Damage with Bow Skills" do quiver).
        let bow = c.pob_flags.get("ModFlag:Bow").copied().unwrap_or(0);
        if bow != 0 && h.flags & bow != 0 {
            kw |= c.pob_flags.get("KeywordFlag:Bow").copied().unwrap_or(0);
        }
        // CalcActiveSkill.lua: dano físico do Hollow Palm pelo nível da gem
        // (skills de Staff, ou com UseHollowPalmDamage).
        if h.as_staff
            && !(facebreaker.is_some())
            && (weapon_types.iter().any(|w| w == "Staff") || db.flag("UseHollowPalmDamage", GLOBAL))
        {
            let lvl = (active.level.max(1) as usize).min(c.hollow_palm.len());
            if let Some(&(lo, hi)) = c.hollow_palm.get(lvl.wrapping_sub(1)) {
                db.add_full("PhysicalMin", "BASE", lo, "Hollow Palm Technique", mf::ATTACK, 0, 0);
                db.add_full("PhysicalMax", "BASE", hi, "Hollow Palm Technique", mf::ATTACK, 0, 0);
            }
        }
    }
    let cfg = Cfg {
        flags,
        keyword_flags: kw,
        hand: hand.map_or(0, |h| h.hand),
        skill: true,
        crit: false,
    };
    // Contexto da skill pras tags (SkillName/SkillType/SocketedIn...) e as
    // condições de "main skill" do PoB (CalcPerform.lua).
    {
        let mut conds: HashSet<String> = HashSet::new();
        let mut c = |k: &str| {
            conds.insert(k.to_string());
        };
        if attack {
            c("AttackedRecently");
        } else if spell {
            c("CastSpellRecently");
        }
        if hit {
            c("HitRecently");
            if spell {
                c("HitSpellRecently");
            }
        }
        for (t, k) in [
            ("Movement", "UsedMovementSkillRecently"),
            ("Vaal", "UsedVaalSkillRecently"),
            ("Channel", "Channelling"),
        ] {
            if has_type(t) {
                c(k);
            }
        }
        for (t, form) in [("Bear", "BearForm"), ("Wolf", "WolfForm"), ("Wyvern", "WyvernForm")] {
            // "Shapeshifted to an Animal form Recently" fica pra Configuração
            // (o PoB não a liga sozinho).
            if has_type(t) {
                c("Shapeshifted");
                c(form);
            }
        }
        db.skill = Some(SkillCtx {
            name: active.name.to_lowercase(),
            id: id.to_string(),
            types: types.iter().cloned().collect(),
            base_flags: base_flags.clone(),
            gem: active.gem.clone(),
            host: active.host.clone(),
            conds,
            part: part.part,
            dist: skill_dist,
        });
    }

    // ---- Buffs da skill (CalcPerform.lua "Combine buffs"): condição do
    // buff, efeito (BuffEffect / AuraEffect... da skill) e ScaleAddList.
    let usable = !(attack && hand.is_none()) && (weapon_types.is_empty() || hands.iter().any(|h| accepts(h)));
    if let (Some(out), true) = (buffs, usable) {
        let mut by_name: Vec<Buff> = vec![];
        for (kind, name, cond, mod_cond, stack_var, m) in buff_mods {
            if cond.as_deref().is_some_and(|k| !db.condition(k, cfg)) || mod_cond.as_deref().is_some_and(|k| !db.condition(k, cfg)) {
                continue;
            }
            let names: &[&str] = match kind.as_str() {
                // Curse: + AuraEffect se a skill é aura (Blasphemy); o
                // CurseEffectOnSelf do inimigo soma-se abaixo.
                "Curse" if has_type("Aura") && !has_type("RemoteMined") => &["CurseEffect", "AuraEffect"],
                "Curse" => &["CurseEffect"],
                "Aura" => &["AuraEffect", "BuffEffect", "BuffEffectOnSelf", "AuraEffectOnSelf", "AuraBuffEffect", "SkillAuraEffectOnSelf"],
                "AuraDebuff" => &["AuraEffect", "BuffEffect", "DebuffEffect"],
                "Debuff" => &["DebuffEffect"],
                _ => &["BuffEffect", "BuffEffectOnSelf", "BuffEffectOnPlayer"],
            };
            let own = format!("{}Effect", name.replace(' ', ""));
            let mut inc = db.sum_c("INC", names, cfg);
            if kind == "Buff" {
                inc += db.sum_c("INC", &[&own], cfg);
            }
            let mut enemy_more = 1.;
            if kind == "Curse" {
                if let Some(e) = db.enemy.as_deref() {
                    inc += e.sum("INC", &["CurseEffectOnSelf"]);
                    if !has_type("Mark") {
                        enemy_more = e.more_c(&["CurseEffectOnSelf"], GLOBAL);
                    }
                }
            }
            let more_names: &[&str] = match kind.as_str() {
                "Curse" => &["CurseEffect"],
                "Aura" | "AuraDebuff" | "Debuff" => names,
                _ => &["BuffEffect", "BuffEffectOnSelf"],
            };
            let lmod = |n: &str| (1. + db.sum_c("INC", &[n], cfg) / 100.) * db.more_c(&[n], cfg);
            let mut mag = if kind == "Curse" { enemy_more } else { lmod("Magnitude") };
            if kind == "Debuff" {
                // Magnitude específica do debuff ("OilBarrageMagnitude").
                mag *= lmod(&format!("{}Magnitude", name.replace(' ', "")));
            }
            // Debuffs com stacks (effectStackVar): × nº de stacks.
            let stacks = stack_var.as_deref().map_or(1., |v| db.sum_c("BASE", &[&format!("Multiplier:{v}")], cfg));
            if stacks <= 0. {
                continue;
            }
            let mult = (1. + inc / 100.) * db.more_c(more_names, cfg) * mag * stacks;
            let value = match m.value {
                ModValue::Num(v) if mult != 1. && !m.tags.iter().any(|t| t["unscalable"].as_bool() == Some(true)) => {
                    super::mods::scale_mod_value(&m.name, &m.kind, v, mult)
                }
                ModValue::Num(v) => v,
                _ => 1.,
            };
            let kind_m = if matches!(m.value, ModValue::Flag) { "FLAG".to_string() } else { m.kind.clone() };
            let b = match by_name.iter_mut().find(|b| b.name == name && b.kind == kind) {
                Some(b) => b,
                None => {
                    // CalcPerform `determineCursePriority`: curse + posição da
                    // gem + slot do item / aura.
                    const PRIO: &[(&str, f64)] = &[
                        ("Temporal Chains", 1.), ("Enfeeble", 2.), ("Vulnerability", 3.), ("Elemental Weakness", 4.),
                        ("Flammability", 5.), ("Frostbite", 6.), ("Conductivity", 7.), ("Despair", 8.), ("Punishment", 9.),
                        ("Warlord's Mark", 10.), ("Assassin's Mark", 11.), ("Sniper's Mark", 12.), ("Poacher's Mark", 13.),
                    ];
                    let base = PRIO.iter().find(|p| p.0 == name).map_or(0., |p| p.1);
                    let src = active.source.as_deref().unwrap_or("");
                    let slot_p = match src {
                        "Weapon" => 1000., "Amulet" => 2000., "Helm" => 3000., "Offhand" => 4000., "BodyArmour" => 5000.,
                        "Gloves" => 6000., "Boots" => 7000., "Ring" => 8000., "Ring2" => 9000., "Ring3" => 10000., _ => 0.,
                    };
                    let source_p = if has_type("Aura") { 20000. } else if slot_p > 0. { 11000. } else { 0. };
                    let priority = base + 100. + slot_p + source_p;
                    by_name.push(Buff { group: 0, kind: kind.clone(), name: name.clone(), mods: vec![], priority, mark: has_type("Mark") });
                    by_name.last_mut().unwrap()
                }
            };
            // Mods iguais dentro do mesmo buff somam (BASE/INC).
            match b.mods.iter_mut().find(|x| x.0 == m.name && x.1 == kind_m && x.3 == m.flags && x.4 == m.keyword_flags && x.5 == m.tags) {
                Some(x) if kind_m == "BASE" || kind_m == "INC" => x.2 += value,
                _ => b.mods.push((m.name, kind_m, value, m.flags, m.keyword_flags, m.tags)),
            }
        }
        // CalcPerform: skill que pode aplicar Withered → `WitherEffectStack`
        // (o efeito no inimigo é aplicado em `calc::combat_buffs`).
        if db.flag("Condition:CanWither", cfg) || flags_set.contains("Condition:CanWither") {
            let effect = (5. * (1. + db.sum("INC", &["WitherEffect"]) / 100.)).floor();
            by_name.push(Buff {
                group: 0,
                kind: "Buff".into(),
                name: "Wither".into(),
                priority: 0.,
                mark: false,
                mods: vec![("WitherEffectStack".into(), "MAX".into(), effect, 0, 0, vec![])],
            });
        }
        // Into the Breach (CalcPerform): só as chamas roxas contam — ganho
        // de chaos por chama (BreachFlameChaosGain × RemnantEffect, ×2 com
        // BreachFlameEffectDoubled) × chamas roxas recolhidas (Configuração).
        if skill_name == "Into the Breach" && !db.flag("BreachFlameOnlyRed", GLOBAL) && !db.flag("BreachFlameOnlyBlue", GLOBAL) {
            let base = db.sum_c("BASE", &["BreachFlameChaosGain"], cfg);
            let flames = db.sum("BASE", &["Multiplier:PurpleFlamesCount"]);
            if base > 0. && flames > 0. {
                let remnant = (1. + db.sum_c("INC", &["RemnantEffect"], cfg) / 100.) * db.more_c(&["RemnantEffect"], cfg);
                let doubled = if db.flag("BreachFlameEffectDoubled", GLOBAL) { 2. } else { 1. };
                let per_flame = (base * remnant * doubled).floor();
                by_name.push(Buff {
                    group: 0,
                    kind: "Buff".into(),
                    name: "Into the Breach".into(),
                    priority: 0.,
                    mark: false,
                    mods: vec![("DamageGainAsChaos".into(), "BASE".into(), per_flame * flames, 0, 0, vec![])],
                });
            }
        }
        out.extend(by_name);
    }

    // ---- CalcOffence.lua "Add addition stat bonuses": Transfiguration of
    // Body/Mind/Soul → Damage INC = floor(Sum INC Life/Mana/EnergyShield ×
    // data.misc.Transfiguration) — Body só ataques, Soul só feitiços. Por
    // FLAG (`Flag(nil, …)`), seja qual for a fonte (nó, item, mod). ----
    {
        let k = c.k("misc", "Transfiguration");
        for (flag, pool, src, mflag) in [
            ("TransfigurationOfBody", "Life", "Transfiguration of Body", mf::ATTACK),
            ("TransfigurationOfMind", "Mana", "Transfiguration of Mind", 0),
            ("TransfigurationOfSoul", "EnergyShield", "Transfiguration of Soul", mf::SPELL),
        ] {
            if db.flag(flag, GLOBAL) {
                let v = (db.sum("INC", &[pool]) * k).floor();
                if v != 0. {
                    db.add_full("Damage", "INC", v, src, mflag, 0, 0);
                }
            }
        }
    }

    // ---- CalcOffence.lua `WarcryDamageAppliesToSkill` (stat
    // "modifiers_to_warcry_damage_also_apply_to_this", ex. o Corrupted Cry
    // dos suportes Corrupting Cry): os Damage INC/MORE com o keyword Warcry
    // passam a valer pra esta skill — cópia sem o keyword Warcry. ----
    if db.flag("WarcryDamageAppliesToSkill", GLOBAL) {
        const WARCRY: i64 = 0x4;
        let wcfg = Cfg { keyword_flags: WARCRY, ..GLOBAL };
        let mut copies: Vec<super::mods::Mod> = vec![];
        for kind in ["INC", "MORE"] {
            for (m, _) in db.of(kind, &["Damage"], wcfg) {
                if m.keyword_flags & WARCRY != 0 {
                    let mut c = m.clone();
                    c.keyword_flags &= !WARCRY;
                    c.used = Default::default();
                    copies.push(c);
                }
            }
        }
        db.mods.extend(copies);
    }

    // ---- CalcOffence.lua `ThornsDamageApplyToAttackDamage` (stat
    // "additive_thorns_damage_modifiers_apply_to_attack_damage", ex. Brambles):
    // os Damage INC de Thorns passam a valer pro ataque — cópia com Attack em
    // vez de Thorns. Só os que têm a flag Thorns: o PoB 0.7.7 copia tudo o que
    // o Tabulate({flags = Thorns}) devolve, e isso inclui os INC genéricos sem
    // flag (Jack of all Trades, Brute Strength…), que ficam a contar 2× — o
    // bloco vizinho do SpellDamageAppliesToAttacks já filtra pela flag. ----
    if db.flag("ThornsDamageApplyToAttackDamage", GLOBAL) {
        const THORNS: i64 = 0x20;
        let tcfg = Cfg { flags: THORNS, ..GLOBAL };
        let copies: Vec<super::mods::Mod> = db
            .of("INC", &["Damage"], tcfg)
            .into_iter()
            .filter(|(m, _)| m.flags & THORNS != 0)
            .map(|(m, _)| {
                let mut c = m.clone();
                c.flags = (c.flags & !THORNS) | mf::ATTACK;
                c.used = Default::default();
                c
            })
            .collect();
        db.mods.extend(copies);
    }

    // ---- Cooldown (CalcOffence.lua `calcSkillCooldown`) ----
    let cooldown: Option<(f64, Vec<Contribution>)> = {
        let base = extra(&main, "cooldown").unwrap_or(0.) + db.sum_c("BASE", &["CooldownRecovery"], cfg);
        (base > 0.).then(|| {
            let m = (1. + db.sum_c("INC", &["CooldownRecovery"], cfg) / 100.) * db.more_c(&["CooldownRecovery"], cfg);
            let mut cd = db
                .override_c("CooldownRecovery", cfg)
                .unwrap_or(if m > 0. { base / m } else { f64::INFINITY });
            // Com usos guardados (>1) o jogo não arredonda ao tick.
            let stored = extra(&main, "storedUses").unwrap_or(0.)
                + db.sum_c("BASE", &["AdditionalCooldownUses"], cfg);
            if stored <= 1. {
                cd = (cd * c.tick_rate).ceil() / c.tick_rate;
            }
            let mut bd = vec![Contribution {
                source: format!("Skill: {}", active.name),
                mod_type: "BASE".into(),
                value: base,
            }];
            bd.extend(db.breakdown_c(&["CooldownRecovery"], cfg));
            (cd, bd)
        })
    };

    // Só dano médio (CalcOffence `skillData.showAverage`): vem dos dados da
    // skill; o tipo Triggered/NoAttackOrCastTime NÃO chega — o PoB dá DPS a
    // Gale Force, Meteors... com a velocidade da arma. Desligado pra traps/
    // mines sem cooldown, skills com cooldown usadas à mão (selfCast = não
    // totem/trap/mine/Triggered) e maxHitRatePerEnemy/hitTimeOverride.
    let mut show_average = {
        let trap_mine = has_type("Trapped")
            || has_type("RemoteMined")
            || base_flags.contains("trap")
            || base_flags.contains("mine");
        let self_cast = !trap_mine && !has_type("SummonsTotem") && !has_type("Triggered");
        let has_cd = extra(&main, "cooldown").is_some() || skill_data.contains_key("trapCooldown");
        skill_data.contains_key("showAverage")
            && !(trap_mine && !has_cd)
            && !(self_cast && cooldown.is_some())
            && !skill_data.contains_key("maxHitRatePerEnemy")
            && !skill_data.contains_key("hitTimeOverride")
    };

    // CalcOffence: Momentum sem config → stacks médios
    // min((MomentumStacksMax + MomentumStacksExtra) / 2, MomentumStacksMax).
    {
        let mmax = db.sum_c("BASE", &["MomentumStacksMax"], cfg);
        if mmax > 0. && db.sum_c("BASE", &["Multiplier:MomentumStacks"], cfg) == 0. {
            let extra = db.sum_c("BASE", &["MomentumStacksExtra"], cfg);
            db.add("Multiplier:MomentumStacks", "BASE", ((mmax + extra) / 2.).min(mmax), "Config");
        }
    }
    // ---- Dano ----
    let base_mult = skill_data
        .get("baseMultiplier")
        .copied()
        .or_else(|| extra(&main, "baseMultiplier"))
        .unwrap_or(1.);
    let eff = extra(&main, "damageEffectiveness").unwrap_or(1.);
    let mut stats: HashMap<String, Stat> = HashMap::new();
    let mut damage = vec![];
    for (key, base, bonus) in [
        ("GemLevel", active.level, &active.level_bonus),
        ("GemQuality", active.quality, &active.quality_bonus),
    ] {
        if bonus.is_empty() {
            continue;
        }
        let extra: f64 = bonus.iter().map(|c| c.value).sum();
        let mut bd = vec![Contribution {
            source: "Gem".into(),
            mod_type: "BASE".into(),
            value: base as f64 - extra,
        }];
        bd.extend(bonus.iter().cloned());
        stats.insert(
            key.into(),
            Stat {
                value: base as f64,
                breakdown: bd,
            },
        );
    }
    // CalcOffence `skillData.dpsMultiplier`: projéteis sequenciais
    // (SequentialProjectiles → ProjectileCount) × (1 + INC DPS) × MORE DPS.
    // Entra no TotalDPS, nos stacks dos ailments e no TotalDot (DotCanStack).
    // `stackMultiplier` (skillData): só nos stacks de poison.
    let dps_mult = {
        let fl = |k: &str| db.flag(k, cfg) || flags_set.contains(k);
        let seq = if fl("SequentialProjectiles")
            && !fl("OneShotProj")
            && !fl("NoAdditionalProjectiles")
            && !fl("SingleProjectile")
            && !fl("TriggeredBySnipe")
        {
            1. + db.sum_c("BASE", &["ProjectileCount"], cfg)
        } else {
            1.
        };
        seq * (1. + db.sum_c("INC", &["DPS"], cfg) / 100.) * db.more_c(&["DPS"], cfg)
    };
    let stack_mult = skill_data.get("stackMultiplier").copied().unwrap_or(1.);
    let mut avg_hit = 0.;
    let mut lucky_note = false;
    // Golpe médio (sem crítico) por tipo + contexto, pro DPS efetivo.
    let mut type_avgs: Vec<(&'static str, f64, Cfg)> = vec![];
    // PoE1: base por tipo e tabelas de conversão do golpe (base, conv, gain,
    // mult) — a origem dos ailments refaz o `calcDamage` com a config de DoT.
    let mut ail_tables: Option<([(f64, f64); 5], [[f64; 5]; 5], [[f64; 5]; 5], [f64; 5])> = None;
    // (dano médio efetivo por golpe c/ crítico, golpes/s, só média?, breakdown).
    let mut effective: Option<(f64, f64, bool, Vec<Contribution>)> = None;
    // DPS dos ailments com dano (bleed/poison/ignite), pro DPS combinado.
    let mut ailment_dps = 0.;
    // Dano total de um ailment (DPS × duração) — `{ail}Damage` do PoB.
    let mut ailment_damage = 0.;
    // CalcOffence calcula qualquer skill com golpe: sem flag `attack` o dano
    // vem dos stats da skill (Repulsion Wave, explosão do Herald of Blood).
    if hit && hand.is_some() == attack {
        // ---- Dano base por tipo (CalcOffence.lua "Calculate base hit
        // damage"). PoB2: (arma/skill + added × AddedDamage) × baseMultiplier;
        // PoB1: arma × baseMultiplier + added × damageEffectiveness × AddedDamage.
        let poe1 = game == "poe1";
        // Explosão de cadáver (Detonate Dead): CalcOffence.lua "Handle corpse
        // and enemy explosions". `monsterLife × corpseExplosionLifeMultiplier`
        // (do stat `corpse_explosion_monster_life_permillage_physical` ÷1000)
        // vira dano base físico. monsterLife = monsterLifeTable[enemyLevel]
        // (sem config de Corpse Level nem variety: variety/map = 1).
        if let Some(mult) = skill_data
            .get("corpseExplosionLifeMultiplier")
            .copied()
            .filter(|m| *m != 0.)
        {
            let lvl = (c.enemy_level.max(1.) as usize).min(c.monster_life.len());
            let monster_life = c.monster_life.get(lvl.saturating_sub(1)).copied().unwrap_or(0.);
            let bonus = monster_life * mult;
            if bonus > 0. {
                *skill_data.entry("PhysicalMin".into()).or_insert(0.) += bonus;
                *skill_data.entry("PhysicalMax".into()).or_insert(0.) += bonus;
            }
        }
        // Explosão de inimigos (CalcOffence `monsterExplode` +
        // `hitChanceIsExplodeChance`): {T}EffectiveExplodePercentage ×
        // monsterLife / 100, × a chance (dano médio por kill).
        if let Some(x) = &active.explode {
            let lvl = (c.enemy_level.max(1.) as usize).min(c.monster_life.len());
            let monster_life = c.monster_life.get(lvl.saturating_sub(1)).copied().unwrap_or(0.);
            let chance = db.sum_c("BASE", &[&x.key], cfg).clamp(0., 1.);
            let types: Vec<(&str, f64)> = if x.dtype == "RandomElement" {
                vec![("Fire", x.amount / 3.), ("Cold", x.amount / 3.), ("Lightning", x.amount / 3.)]
            } else {
                ORDER.iter().filter(|t| **t == x.dtype).map(|t| (*t, x.amount)).collect()
            };
            for (t, pct) in types {
                let v = pct * monster_life / 100. * chance;
                skill_data.insert(format!("{t}Min"), v);
                skill_data.insert(format!("{t}Max"), v);
            }
            notes.push(format!(
                "Enemy explosion: {}% of the monster's life ({monster_life}, enemy level {lvl}) as {} × {:.0}% chance — average per kill.",
                x.amount, x.dtype, chance * 100.
            ));
        }
        let mut base: [(f64, f64); 5] = [(0., 0.); 5];
        let mut base_bd: Vec<Vec<Contribution>> = vec![vec![]; 5];
        for (i, t) in ORDER.iter().enumerate() {
            let tcfg = Cfg {
                keyword_flags: kw | type_kf(t),
                ..cfg
            };
            let (smin, smax, src) = match hand {
                Some(h) => {
                    // CalcOffence (passList "Off Hand"): `skillData.setOffHand{T}Min/Max`
                    // (stats `off_hand_local_*_added_{t}_damage` da gem, ex. ataques
                    // com o escudo) substituem o dano desse tipo da off-hand.
                    let set = (h.hand == 2)
                        .then(|| {
                            Some((
                                *skill_data.get(&format!("setOffHand{t}Min"))?,
                                *skill_data.get(&format!("setOffHand{t}Max"))?,
                            ))
                        })
                        .flatten();
                    let r = h.weapon.get(*t);
                    match set {
                        Some((lo, hi)) => (lo, hi, format!("{} (skill)", h.label)),
                        None => (
                            r.and_then(|r| r.get(0)?.as_f64()).unwrap_or(0.),
                            r.and_then(|r| r.get(1)?.as_f64()).unwrap_or(0.),
                            h.label.clone(),
                        ),
                    }
                }
                None => (
                    skill_data.get(&format!("{t}Min")).copied().unwrap_or(0.),
                    skill_data.get(&format!("{t}Max")).copied().unwrap_or(0.),
                    format!("Skill: {}", active.name),
                ),
            };
            let (amin, amax) = (
                db.sum_c("BASE", &[&format!("{t}Min")], tcfg),
                db.sum_c("BASE", &[&format!("{t}Max")], tcfg),
            );
            let added_names = [format!("Added{t}Damage"), "AddedDamage".to_string()];
            let an: Vec<&str> = added_names.iter().map(String::as_str).collect();
            let added_mult = (1. + db.sum_c("INC", &an, tcfg) / 100.) * db.more_c(&an, tcfg);
            // Multiplicador de cada parte, pro breakdown.
            let (src_mult, add_mult) = if poe1 {
                (base_mult, eff * added_mult)
            } else {
                (base_mult, added_mult * base_mult)
            };
            base[i] = (smin * src_mult + amin * add_mult, smax * src_mult + amax * add_mult);
            // Flat adicionado (antes da efetividade), como o "Added Min/Max"
            // da tabela Skill Hit Damage do PoB.
            // Breakdown: cada mod BASE `{t}Min`/`{t}Max` que conta, pela origem
            // (item, gem, árvore, buff…), somado por origem. Sempre, pros cinco
            // tipos (0 e sem origem quando não há flat desse tipo; `+ 0.` tira o
            // −0 da soma vazia).
            {
                let origin = |n: &str| -> Vec<Contribution> {
                    db.breakdown_c(&[n], tcfg).into_iter().filter(|c| c.mod_type == "BASE" && c.value != 0.).collect()
                };
                stats.insert(
                    format!("{t}AddedMin"),
                    Stat { value: round1(amin) + 0., breakdown: origin(&format!("{t}Min")) },
                );
                stats.insert(
                    format!("{t}AddedMax"),
                    Stat { value: round1(amax) + 0., breakdown: origin(&format!("{t}Max")) },
                );
            }
            let bd = &mut base_bd[i];
            if smax > 0. {
                bd.push(Contribution {
                    source: format!("{src} (average)"),
                    mod_type: "BASE".into(),
                    value: (smin + smax) / 2. * src_mult,
                });
            }
            for (m, v) in db
                .mods
                .iter()
                .filter(|m| m.kind == "BASE" && (m.name == format!("{t}Min") || m.name == format!("{t}Max")))
                .filter_map(|m| Some((m, db.value(m, tcfg)?)))
            {
                match bd.iter_mut().find(|c| c.source == m.source && c.mod_type == "BASE") {
                    Some(c) => c.value += v / 2. * add_mult,
                    None => bd.push(Contribution {
                        source: m.source.clone(),
                        mod_type: "BASE".into(),
                        value: v / 2. * add_mult,
                    }),
                }
            }
        }

        // ---- Conversões e "gain as extra" ----
        let sumb = |names: Vec<String>| -> f64 {
            let n: Vec<&str> = names.iter().map(String::as_str).collect();
            db.sum_c("BASE", &n, cfg).max(0.)
        };
        let elemental = |t: &str| matches!(t, "Fire" | "Cold" | "Lightning");
        // conv[de][para] (fração), mult[de] = parte que fica no próprio tipo,
        // gain[de][para] (fração extra).
        let mut conv = [[0f64; 5]; 5];
        let mut mult = [1f64; 5];
        let mut gain = [[0f64; 5]; 5];
        if poe1 {
            // PoB1 `buildConversionTable`: só pra tipos seguintes na ordem;
            // ganhos entram na mesma tabela (sem tirar ao original).
            for f in 0..4 {
                let from = ORDER[f];
                let (mut g, mut s, mut add) = ([0f64; 5], [0f64; 5], [0f64; 5]);
                for o in f + 1..5 {
                    let to = ORDER[o];
                    let mut gn = vec![format!("{from}DamageConvertTo{to}")];
                    let mut an = vec![format!("{from}DamageGainAs{to}")];
                    if elemental(from) {
                        gn.push(format!("ElementalDamageConvertTo{to}"));
                        an.push(format!("ElementalDamageGainAs{to}"));
                    }
                    gn.push(format!("NonChaosDamageConvertTo{to}"));
                    an.push(format!("NonChaosDamageGainAs{to}"));
                    g[o] = sumb(gn);
                    s[o] = sumb(vec![format!("Skill{from}DamageConvertTo{to}")]);
                    add[o] = sumb(an);
                }
                let (gt, st): (f64, f64) = (g.iter().sum(), s.iter().sum());
                if st > 100. {
                    s.iter_mut().for_each(|x| *x *= 100. / st);
                    g = [0.; 5];
                } else if gt + st > 100. {
                    let k = (100. - st) / gt;
                    g.iter_mut().for_each(|x| *x *= k);
                }
                let mut total = 0.;
                for o in f + 1..5 {
                    let c = (g[o] + s[o]).round();
                    conv[f][o] = c / 100.;
                    gain[f][o] = add[o] / 100.;
                    total += c;
                }
                mult[f] = 1. - (total / 100.).min(1.);
            }
        } else {
            // PoB2 `processDamageConversion` (skill = conversões da skill).
            let process = |from: &str, skill: bool| -> ([f64; 5], f64) {
                let mut out = [0f64; 5];
                for (o, to) in ORDER.iter().enumerate() {
                    let names = if skill {
                        vec![format!("SkillDamageConvertTo{to}"), format!("Skill{from}DamageConvertTo{to}")]
                    } else {
                        let mut n = vec![format!("DamageConvertTo{to}"), format!("{from}DamageConvertTo{to}")];
                        if elemental(from) {
                            n.push(format!("ElementalDamageConvertTo{to}"));
                        }
                        if from != "Chaos" {
                            n.push(format!("NonChaosDamageConvertTo{to}"));
                        }
                        n
                    };
                    out[o] = sumb(names);
                }
                let total: f64 = out.iter().sum();
                let k = if total > 100. { 100. / total } else { 1. };
                (out.map(|x| x * k / 100.), total.min(100.))
            };
            for f in 0..5 {
                let (s, st) = process(ORDER[f], true);
                conv[f] = s;
                mult[f] = 1. - (st / 100.).min(1.);
            }
            for f in 0..5 {
                // (tipo, mult novo / base novo, conversões a somar)
                let mut temp: Vec<(usize, f64, [f64; 5])> = vec![];
                if mult[f] > 0. {
                    let (g, gt) = process(ORDER[f], false);
                    if gt > 0. {
                        temp.push((f, mult[f] * (1. - gt / 100.), g.map(|x| x * mult[f])));
                    }
                }
                for t in 0..5 {
                    let amount = conv[f][t];
                    if amount > 0. {
                        let (g, gt) = process(ORDER[t], false);
                        if gt > 0. {
                            temp.push((t, amount * (1. - gt / 100.), g.map(|x| x * amount)));
                        }
                    }
                }
                for (from, v, add) in temp {
                    if from == f {
                        mult[f] = v;
                    } else {
                        conv[f][from] = v;
                    }
                    for t in 0..5 {
                        conv[f][t] += add[t];
                    }
                }
                // O jogo guarda cada destino como percentagem inteira.
                let mut total = 0.;
                for t in 0..5 {
                    let c = (conv[f][t] * 100.).round();
                    conv[f][t] = c / 100.;
                    total += c;
                }
                mult[f] = 1. - (total / 100.).min(1.);
            }
            for (f, from) in ORDER.iter().enumerate() {
                for (t, to) in ORDER.iter().enumerate() {
                    let mut g = vec![
                        format!("DamageAs{to}"),
                        format!("DamageGainAs{to}"),
                        format!("{from}DamageAs{to}"),
                        format!("{from}DamageGainAs{to}"),
                    ];
                    let mut sg = vec![format!("SkillDamageGainAs{to}"), format!("Skill{from}DamageGainAs{to}")];
                    if elemental(from) {
                        g.push(format!("ElementalDamageAs{to}"));
                        g.push(format!("ElementalDamageGainAs{to}"));
                        sg.push(format!("SkillElementalDamageGainAs{to}"));
                    }
                    if *from != "Chaos" {
                        g.push(format!("NonChaosDamageAs{to}"));
                        g.push(format!("NonChaosDamageGainAs{to}"));
                        sg.push(format!("SkillNonChaosDamageGainAs{to}"));
                    }
                    gain[f][t] = (sumb(g) + sumb(sg)) / 100.;
                }
            }
            // "Gain #% of Damage as Extra Damage of a random Element"
            // (CalcOffence.lua physMode): AVERAGE = 1/3 pra cada elemento.
            let random = sumb(vec!["DamageGainAsRandom".into()]) / 100.;
            let phys_random = sumb(vec!["PhysicalDamageGainAsRandom".into()]) / 100.;
            if random > 0. || phys_random > 0. {
                let targets: &[(usize, f64)] = match c.phys_mode.as_str() {
                    "FIRE" => &[(3, 1.)],
                    "COLD" => &[(2, 1.)],
                    "LIGHTNING" => &[(1, 1.)],
                    _ => &[(1, 1. / 3.), (2, 1. / 3.), (3, 1. / 3.)],
                };
                for f in 0..5 {
                    let r = random + if f == 0 { phys_random } else { 0. };
                    for &(t, k) in targets {
                        gain[f][t] += r * k;
                    }
                }
            }
        }

        if poe1 {
            ail_tables = Some((base, conv, gain, mult));
        }
        // ---- Dano por tipo ----
        let modifiers = |types: &[&str], tcfg: Cfg| -> f64 {
            let mut names: Vec<String> = vec!["Damage".into()];
            for t in types {
                names.push(format!("{t}Damage"));
            }
            if types.iter().any(|t| elemental(t)) {
                names.push("ElementalDamage".into());
            }
            let n: Vec<&str> = names.iter().map(String::as_str).collect();
            (1. + db.sum_c("INC", &n, tcfg) / 100.) * db.more_c(&n, tcfg)
        };
        for (i, t) in ORDER.iter().enumerate() {
            let no = flags_set.contains(&format!("DealNo{t}"))
                || db.flag(&format!("DealNo{t}"), cfg)
                || db.flag("DealNoDamage", cfg)
                || (elemental(t) && (flags_set.contains("DealNoElemental") || db.flag("DealNoElemental", cfg)));
            if no {
                continue;
            }
            let tcfg = Cfg {
                keyword_flags: kw | type_kf(t),
                ..cfg
            };
            let mut bd = base_bd[i].clone();
            let (min, max) = if poe1 {
                let m = |types: &[&str]| modifiers(types, tcfg);
                let (a, b) = chain(i, &mut vec![], &base, &conv, &gain, &m);
                (a * mult[i], b * mult[i])
            } else {
                let converted = |t: usize| -> (f64, f64) {
                    (0..5).fold((0., 0.), |acc, o| (acc.0 + base[o].0 * conv[o][t], acc.1 + base[o].1 * conv[o][t]))
                };
                let (cmin, cmax) = converted(i);
                let (mut gmin, mut gmax) = (0., 0.);
                for o in 0..5 {
                    if gain[o][i] > 0. {
                        let (c0, c1) = converted(o);
                        gmin += (base[o].0 * mult[o] + c0) * gain[o][i];
                        gmax += (base[o].1 * mult[o] + c1) * gain[o][i];
                    }
                }
                for (o, other) in ORDER.iter().enumerate() {
                    let c = (base[o].0 + base[o].1) / 2. * conv[o][i];
                    if c > 0. && o != i {
                        bd.push(Contribution {
                            source: format!("Converted from {other} ({}%)", round2(conv[o][i] * 100.)),
                            mod_type: "BASE".into(),
                            value: c,
                        });
                    }
                    if gain[o][i] > 0. {
                        let (c0, c1) = converted(o);
                        bd.push(Contribution {
                            source: format!("Gain from {other} ({}%)", round2(gain[o][i] * 100.)),
                            mod_type: "BASE".into(),
                            value: ((base[o].0 * mult[o] + c0) + (base[o].1 * mult[o] + c1)) / 2. * gain[o][i],
                        });
                    }
                }
                if mult[i] < 1. && base[i].1 > 0. {
                    bd.push(Contribution {
                        source: format!("{}% convertido pra outros tipos", round2((1. - mult[i]) * 100.)),
                        mod_type: "MORE".into(),
                        value: (mult[i] - 1.) * 100.,
                    });
                }
                let x = modifiers(&[t], tcfg);
                (
                    (base[i].0 * mult[i] + cmin + gmin) * x,
                    (base[i].1 * mult[i] + cmax + gmax) * x,
                )
            };
            let more_min = db.more_c(&[&format!("Min{t}Damage")], tcfg);
            let more_max = db.more_c(&[&format!("Max{t}Damage")], tcfg);
            let (min, max) = ((min * more_min).round(), (max * more_max).round());
            if max <= 0. {
                continue;
            }
            // Dano "lucky" (rola duas vezes, fica o maior): média
            // min/3 + 2·max/3, com chance por tipo (CalcOffence.lua).
            let lucky = if db.flag("LuckyHits", tcfg)
                || (elemental(t) && db.flag("ElementalLuckHits", tcfg))
            {
                1.
            } else {
                (db.sum_c("BASE", &[&format!("{t}LuckyHitsChance"), "LuckyHitsChance"], tcfg) / 100.).min(1.)
            };
            let type_avg = (min + max) / 2. * (1. - lucky) + (min / 3. + 2. * max / 3.) * lucky;
            avg_hit += type_avg;
            type_avgs.push((t, type_avg, tcfg));
            if lucky > 0. {
                lucky_note = true;
            }
            if base_mult != 1. {
                bd.push(Contribution {
                    source: format!("Skill damage multiplier ×{}", round2(base_mult)),
                    mod_type: "MORE".into(),
                    value: (base_mult - 1.) * 100.,
                });
            }
            let dmg = format!("{t}Damage");
            let mut names = vec!["Damage", dmg.as_str()];
            if elemental(t) {
                names.push("ElementalDamage");
            }
            bd.extend(db.breakdown_c(&names, tcfg));
            stats.insert(
                (*t).into(),
                Stat {
                    value: (min + max) / 2.,
                    breakdown: bd,
                },
            );
            damage.push(DamageRange {
                damage_type: (*t).into(),
                min,
                max,
            });
        }
        // Mesma ordem que antes na UI (físico, fogo, frio, raio, chaos).
        damage.sort_by_key(|d| UI_ORDER.iter().position(|x| *x == d.damage_type));
    }

    // ---- Crítico ----
    if avg_hit > 0. {
        let base_crit = match hand {
            // Escudo (shieldAttack): o crítico base vem da skill, não da arma.
            Some(h) if h.shield => extra(&main, "critChance").or(main.gem_crit).unwrap_or(0.),
            Some(h) => h
                .weapon
                .get("CritChance")
                .and_then(|v| v.as_f64())
                .unwrap_or(0.),
            None => extra(&main, "critChance").or(main.gem_crit).unwrap_or(0.),
        };
        // CalcOffence soma o `SelfCritChance` BASE/INC do inimigo (ex. Critical
        // Weakness: +0,5% crit base por stack) ao crítico da skill, antes do
        // inc/more. Sem isto, builds que aplicam Critical Weakness ficam muito
        // abaixo do PoB (o crit podia chegar a 100% e não chegava).
        let (enemy_cb, enemy_ci) = db.enemy.as_deref().map_or((0., 0.), |e| {
            (e.sum_c("BASE", &["SelfCritChance"], cfg), e.sum_c("INC", &["SelfCritChance"], cfg))
        });
        let base_cc = db.sum_c("BASE", &["CritChance"], cfg) + base_crit + enemy_cb;
        let inc_cc = db.sum_c("INC", &["CritChance"], cfg) + enemy_ci;
        let crit = (base_cc * (1. + inc_cc / 100.) * db.more_c(&["CritChance"], cfg)).max(0.);
        let mut crit = (crit * 100.).round().min(10000.) / 100.;
        // Chance de crítico "lucky": 1 − (1 − c)².
        if db.flag("CritChanceLucky", cfg) || flags_set.contains("CritChanceLucky") {
            crit = round2((1. - (1. - crit / 100.).powi(2)) * 100.);
        }
        // "Bifurcates Critical Hits" (CalcOffence): rola o crítico duas vezes
        // e, quando os dois saem, o dano crítico conta outra vez — MORE no
        // CritMultiplier = p² / chance efetiva.
        let bifurcate = db.flag("BifurcateCrit", cfg) || flags_set.contains("BifurcateCrit");
        let pre_bifurcate = crit;
        if bifurcate {
            crit = round2((1. - (1. - crit / 100.).powi(2)) * 100.);
        }
        // "Inevitable Critical Hits" (Oracle "Forced Outcome", CalcOffence): todos
        // os golpes contam como crítico (crit = 100%), mas o CritMultiplier leva
        // uma penalidade MORE que modela o roll-down do jogo (100/70/40/10% do
        // bónus consoante em que tentativa sai o crítico).
        let inevitable = (db.flag("InevitableCriticalHits", cfg) || flags_set.contains("InevitableCriticalHits")) && crit > 0.;
        let mut inevitable_less = 0f64;
        if inevitable {
            let p = (crit / 100.).min(1.);
            let np = 1. - p;
            let mut cbm = p + 0.7 * np * p + 0.4 * np * np * p + 0.1 * np * np * np * p;
            if bifurcate && crit > 0. {
                cbm = cbm * 2. * pre_bifurcate / crit;
            }
            inevitable_less = ((1. - cbm) * -100.).round();
            crit = 100.;
        }
        let mut bd = vec![Contribution {
            source: hand.map_or(format!("Skill: {}", active.name), |h| h.label.clone()),
            mod_type: "BASE".into(),
            value: base_crit,
        }];
        bd.extend(db.breakdown_c(&["CritChance"], cfg));
        stats.insert(
            "CritChance".into(),
            Stat {
                value: crit,
                breakdown: bd,
            },
        );
        let (_, _, mut crit_bonus) = db.calc_c(&["CritMultiplier"], &["CritMultiplier"], 0., cfg);
        let mut crit_bd = db.breakdown_c(&["CritMultiplier"], cfg);
        if bifurcate && crit > 0. {
            let extra = ((pre_bifurcate * pre_bifurcate / 100. / crit) * 10000.).floor() / 100.;
            crit_bonus *= 1. + extra / 100.;
            crit_bd.push(Contribution {
                source: "Bifurcated Crit Damage Bonus".into(),
                mod_type: "MORE".into(),
                value: extra,
            });
        }
        if inevitable && inevitable_less != 0. {
            crit_bonus *= 1. + inevitable_less / 100.;
            crit_bd.push(Contribution {
                source: "Forced Outcome (Inevitable Critical Hits)".into(),
                mod_type: "MORE".into(),
                value: inevitable_less,
            });
        }
        stats.insert(
            "CritMultiplier".into(),
            Stat {
                value: crit_bonus.round(),
                breakdown: crit_bd,
            },
        );
        stats.insert(
            "AverageHit".into(),
            Stat {
                value: avg_hit,
                breakdown: vec![],
            },
        );

        // Accuracy da mão (CalcOffence calcula-a antes da velocidade): os
        // PerStat "per # Accuracy Rating" leem esse valor.
        let (_, _, acc_now) = db.calc_c(&["Accuracy"], &["Accuracy"], 0., cfg);
        db.set_stat("Accuracy", acc_now.floor().max(0.));
        // Totems (CalcOffence/CalcPerform): nº de totems = Configuração ou o
        // limite (base + ActiveTotemLimit) — os "per Summoned Totem" leem-no.
        if has_type("SummonsTotem") {
            let limit = (c.k("characterConstants", "base_number_of_totems_allowed")
                + db.sum_c("BASE", &["ActiveTotemLimit", "ActiveBallistaLimit"], cfg))
                * if db.flag("TotemLimitDoubled", cfg) { 2. } else { 1. };
            let n = db.override_c("TotemsSummoned", GLOBAL).unwrap_or(limit);
            db.set_stat("TotemsSummoned", n);
            if let Some(e) = db.enemy.as_deref_mut() {
                e.multipliers.insert("TotemsSummoned".into(), n);
            }
        }

        // ---- Trigger (CalcTriggers.lua) ----
        // Skills accionadas (trigger) NÃO usam a própria cast speed: a taxa vem
        // do mecanismo de trigger. Casos auto-contidos (sem precisar da rate
        // doutra skill): Cast while Channelling (canal → spell) e triggers com
        // cooldown (CWDT→Molten Shell, triggers inatos tipo Shield Shatter).
        // Só poe1 por agora (poe2 trata triggers à parte, não regredir refs).
        let trigger_rate: Option<(f64, String)> = if game == "poe1" {
            (|| -> Option<(f64, String)> {
                // CwC: canal (Cyclone) acciona um spell não-canal a cada
                // `cast_while_channelling_time_ms` (stat da support no canal).
                if has_type("Spell") && !has_type("Channel") {
                    if let Some(cwc) = supports
                        .iter()
                        .find(|s| s.gem.id.as_deref() == Some("SupportCastWhileChannelling"))
                    {
                        let tt = cwc
                            .def
                            .as_deref()
                            .and_then(|def| {
                                load_level(
                                    game_db,
                                    game,
                                    def,
                                    cwc.gem.id.as_deref().unwrap_or_default(),
                                    cwc.gem.level,
                                    cwc.gem.quality,
                                    0,
                                    false,
                                )
                                .ok()
                            })
                            .and_then(|l| l.stats.get("cast_while_channelling_time_ms").copied())
                            .map(|ms| ms / 1000.)
                            .filter(|t| *t > 0.);
                        if let Some(t) = tt {
                            // TriggerRateCap = min(1/triggerTime, 1/cooldown).
                            // O triggerTime NÃO se arredonda ao tick (PoB só
                            // arredonda o cooldown do skill accionado).
                            let mut cap = 1. / t;
                            if let Some((cd, _)) = cooldown.as_ref().filter(|c| c.0 > 0.) {
                                cap = cap.min(1. / cd);
                            }
                            return Some((
                                cap,
                                format!("Cast while Channelling (channel every {:.0} ms)", t * 1000.),
                            ));
                        }
                    }
                }
                // Triggers com cooldown da própria skill (CWDT→Molten Shell,
                // triggers inatos): taxa = 1/cooldown (trigger assumido frequente).
                // `cooldown.0` já vem com cooldown recovery e arredondado ao tick.
                if has_type("Triggered") || has_type("InbuiltTrigger") {
                    if let Some((cd, _)) = cooldown.as_ref().filter(|c| c.0 > 0.) {
                        return Some((1. / cd, "Triggered (cooldown)".to_string()));
                    }
                    // Trigger inato sem cooldown mas com DURAÇÃO (ex. Shield
                    // Shatter "when you Block": não re-dispara enquanto a sua
                    // duração — "unable to block" — está activa) → taxa =
                    // 1/duração. PoB: TriggerRateCap = 1/Duration (4,884 exato).
                    let dur_base = skill_data.get("duration").copied().unwrap_or(0.)
                        + db.sum_c("BASE", &["Duration", "PrimaryDuration"], cfg);
                    if dur_base > 0. {
                        let names = ["Duration", "PrimaryDuration", "DamagingAilmentDuration"];
                        let m = ((1. + db.sum_c("INC", &names, cfg) / 100.) * db.more_c(&names, cfg)).max(0.);
                        let dur = (dur_base * m * c.tick_rate).ceil() / c.tick_rate;
                        if dur > 0. {
                            return Some((1. / dur, format!("Triggered (duration {:.2}s)", dur)));
                        }
                    }
                }
                None
            })()
        } else {
            None
        };
        // Skill accionada tem taxa real (a do trigger) → mostra DPS = dano×taxa
        // (e stacks de ailment com essa taxa), não só o dano médio, como o PoB.
        if trigger_rate.is_some() {
            show_average = false;
        }

        // ---- Velocidade ----
        let speed_more = extra(&main, "attackSpeedMultiplier").map_or(1., |m| 1. + m / 100.);
        let (base_rate, src) = match hand {
            // Escudo (shieldAttack): sem AttackRate de arma — a velocidade base
            // vem do `attackTime` (ms) da skill (CalcOffence.lua baseTime).
            Some(h) if h.shield => {
                let at = extra(&main, "attackTime").filter(|&a| a > 0.);
                match at {
                    Some(ms) => (1000. / ms, h.label.clone()),
                    None => (0., h.label.clone()),
                }
            }
            Some(h) => (
                h.weapon
                    .get("AttackRate")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(0.),
                h.label.clone(),
            ),
            None => {
                let ct = set
                    .get("castTime")
                    .or_else(|| d.get("castTime"))
                    .and_then(|v| v.as_f64())
                    .unwrap_or(1.);
                match (ct > 0., cooldown.as_ref().map(|c| c.0)) {
                    (true, _) => (1. / ct, format!("Cast time {ct}s")),
                    (false, Some(cd)) if cd > 0. => {
                        (1. / cd, format!("Instant, cooldown {cd}s"))
                    }
                    _ => (0., "Instant".to_string()),
                }
            }
        };
        // characterConstants `dual_wield_inherent_attack_speed_+%_final` (PoE1 10;
        // o PoE2 faz a média das armas — 0 na linha manual).
        let dw = if hand.is_some_and(|h| h.dual_wield) {
            1. + c.k("characterConstants", "dual_wield_inherent_attack_speed_+%_final") / 100.
        } else {
            1.
        };
        let mut rate = base_rate
            * (1. + db.sum_c("INC", &["Speed"], cfg) / 100.)
            * db.more_c(&["Speed"], cfg)
            * speed_more
            * dw;
        // Tempo fixo somado ao período (CalcOffence.lua `Speed = 1 / (baseTime
        // / ((1+inc)*more) + TotalAttackTime + TotalCastTime)`): o `inc`/`more`
        // só escala o tempo base; estes somam-se DEPOIS, ao tempo. Ex. Blood
        // Hunt (Dash) `total_attack_time_+_ms = 150` → +0,15s ao período.
        // PoE2 1.0: o Total Attack Time passa a Added Attack Time em todas as
        // skills — soma-se ao tempo BASE do ataque e escala com a attack speed
        // (patch notes 1.0). O TotalCastTime e o PoE1 ficam como estavam.
        let added_attack = game == "poe2"
            && cfg.flags & mf::ATTACK != 0;
        let added_time = if added_attack {
            db.sum_c("BASE", &["TotalAttackTime", "AddedAttackTime"], cfg)
        } else {
            0.
        };
        if added_time > 0. && base_rate > 0. && rate > 0. {
            // rate = base × mult → período = (1/base + added) / mult.
            let mult = rate / base_rate;
            rate = mult / (1. / base_rate + added_time);
        }
        let total_time = if added_attack {
            db.sum_c("BASE", &["TotalCastTime"], cfg)
        } else {
            db.sum_c("BASE", &["TotalAttackTime", "TotalCastTime"], cfg)
        };
        if total_time > 0. && rate > 0. {
            rate = 1. / (1. / rate + total_time);
        }
        // Cooldown (já com cooldown recovery) limita a velocidade, menos com
        // CooldownDoesNotLimitSkillSpeed (canalizadas que só entram em
        // cooldown quando se cancelam: Flame Breath). Sem ser canalizada, no
        // máximo um uso por tick do servidor.
        let cd_free = flags_set.contains("CooldownDoesNotLimitSkillSpeed") || db.flag("CooldownDoesNotLimitSkillSpeed", cfg);
        if let Some((cd, _)) = cooldown.as_ref().filter(|c| c.0 > 0. && !cd_free) {
            rate = rate.min(1. / cd);
        }
        if !has_type("Channel") && c.tick_rate > 0. {
            rate = rate.min(c.tick_rate);
        }
        // Skills accionadas: a taxa de trigger substitui a cast speed própria
        // (PoB `output.Speed = skillData.triggerRate`).
        if let Some((tr, _)) = &trigger_rate {
            rate = *tr;
        }
        // Besta (CalcOffence "Crossbows"): disparar os bolts todos + recarregar.
        let mut reload_bd: Vec<Contribution> = vec![];
        let reload_base = hand.and_then(|h| h.weapon.get("ReloadTime")).and_then(|v| v.as_f64()).filter(|r| *r > 0.);
        if let Some(rt) = reload_base.filter(|_| has_type("CrossbowSkill") && !has_type("Grenade") && !has_type("CrossbowAmmoSkill") && rate > 0.) {
            let ammo_stats = match ammo {
                Some((g, ad)) => load_level(game_db, game, ad, g.id.as_deref().unwrap_or_default(), g.level, g.quality, 0, db.flag("GemlingQuality", GLOBAL))?.stats,
                None => HashMap::new(),
            };
            let a = |k: &str| ammo_stats.get(k).copied().unwrap_or(0.);
            let bolts = (a("base_number_of_crossbow_bolts") + db.sum_c("BASE", &["CrossbowBoltCount"], cfg)).max(1.);
            let reload_mult = (1. + (db.sum_c("INC", &["ReloadSpeed", "Speed"], cfg) + a("reload_speed_+%")) / 100.)
                * db.more_c(&["ReloadSpeed", "Speed"], cfg)
                * (1. + a("active_skill_reload_speed_+%_final") / 100.);
            let reload = rt / reload_mult;
            let no_consume = db.sum_c("BASE", &["ChanceToNotConsumeAmmo"], cfg);
            let instant = db.sum_c("BASE", &["InstantReloadChance"], cfg).min(100.);
            if no_consume < 100. {
                let eff_bolts = bolts / (1. - no_consume / 100.);
                let firing = eff_bolts / rate;
                let eff_reload = reload * (1. - instant / 100.);
                let before = rate;
                rate = eff_bolts / (firing + eff_reload);
                reload_bd.push(Contribution {
                    source: format!("Crossbow: {} bolts, reload {:.2}s (×{:.3})", round2(eff_bolts), eff_reload, rate / before),
                    mod_type: "MORE".into(),
                    value: (rate / before - 1.) * 100.,
                });
                stats.insert("BoltCount".into(), Stat { value: round2(bolts), breakdown: vec![] });
                stats.insert("ReloadTime".into(), Stat { value: round2(eff_reload), breakdown: vec![] });
            }
        }
        let mut bd = match &trigger_rate {
            // Accionada: a taxa vem do trigger; não mostrar inc/more de cast speed.
            Some((tr, ts)) => vec![Contribution {
                source: ts.clone(),
                mod_type: "BASE".into(),
                value: *tr,
            }],
            None => vec![Contribution {
                source: src,
                mod_type: "BASE".into(),
                value: base_rate,
            }],
        };
        if trigger_rate.is_none() {
            bd.extend(reload_bd);
            bd.extend(db.breakdown_c(&["Speed"], cfg));
            if speed_more != 1. {
                bd.push(Contribution {
                    source: "Skill attack speed".into(),
                    mod_type: "MORE".into(),
                    value: (speed_more - 1.) * 100.,
                });
            }
            if added_time > 0. {
                bd.push(Contribution {
                    source: format!("+{:.0} ms added attack time", added_time * 1000.),
                    mod_type: "BASE".into(),
                    value: added_time,
                });
            }
            if total_time > 0. {
                bd.push(Contribution {
                    source: format!("+{:.0} ms to attack/cast time", total_time * 1000.),
                    mod_type: "BASE".into(),
                    value: total_time,
                });
            }
        }
        stats.insert(
            "Speed".into(),
            Stat {
                value: round2(rate),
                breakdown: bd,
            },
        );

        let crit_effect = 1. + crit / 100. * crit_bonus / 100.;
        // Dano duplo/triplo (ScaledDamageEffect): triplo ganha ao duplo.
        let triple = (db.sum_c("BASE", &["TripleDamageChance"], cfg)
            + db.sum_c("BASE", &["TripleDamageChanceOnCrit"], cfg).min(100.) * crit / 100.)
            .min(100.);
        let mut double = (db.sum_c("BASE", &["DoubleDamageChance"], cfg)
            + db.sum_c("BASE", &["DoubleDamageChanceOnCrit"], cfg).min(100.) * crit / 100.)
            .min(100.);
        if triple > 0. {
            double = (double - triple * double / 100.).max(0.);
        }
        let scaled = 1. + double / 100. + 2. * triple / 100.;
        for (k, v) in [("DoubleDamageChance", double), ("TripleDamageChance", triple)] {
            if v > 0. {
                stats.insert(
                    k.into(),
                    Stat {
                        value: round2(v),
                        breakdown: db.breakdown_c(&[k, &format!("{k}OnCrit")], cfg),
                    },
                );
            }
        }
        let extra_bd = |bd: &mut Vec<Contribution>| {
            if scaled != 1. {
                bd.push(Contribution {
                    source: format!("Double damage {}% / triple {}%", round2(double), round2(triple)),
                    mod_type: "MORE".into(),
                    value: (scaled - 1.) * 100.,
                });
            }
            if lucky_note {
                bd.push(Contribution {
                    source: "Lucky damage (already in average damage)".into(),
                    mod_type: "MORE".into(),
                    value: 0.,
                });
            }
        };
        let dps = avg_hit * crit_effect * scaled * rate * dps_mult;
        // DPS efetivo (PoB `mode_effective`): passe crítico e normal, cada
        // tipo com o seu multiplicador contra o inimigo.
        {
            let hf = HitFlags {
                projectile: has_type("Projectile") || base_flags.contains("projectile"),
                attack,
                trap_mine: has_type("Trapped") || has_type("RemoteMined") || base_flags.contains("trap") || base_flags.contains("mine"),
            };
            let cm = 1. + crit_bonus / 100.;
            let pc = crit / 100.;
            let mut eff_avg = 0.;
            let mut bd = vec![];
            for (t, a, tcfg) in &type_avgs {
                let n = a * scaled;
                let (mn, rn) = eff_mult(db, c, t, n, *tcfg, &hf);
                let (mc, _) = eff_mult(db, c, t, n * cm, *tcfg, &hf);
                eff_avg += n * (1. - pc) * mn + n * cm * pc * mc;
                bd.push(Contribution {
                    source: format!("{t}: effective resistance {}% (×{:.3})", round2(rn), mn),
                    mod_type: "MORE".into(),
                    value: (mn - 1.) * 100.,
                });
                // "Effective DPS Mod" por tipo (PoB, tabela Skill Hit Damage).
                stats.insert(
                    format!("{t}EffectiveDPSMod"),
                    Stat { value: (mn * 1000.).round() / 1000., breakdown: vec![] },
                );
            }
            effective = Some((eff_avg, rate, show_average, bd));
        }
        if show_average {
            // Skill com showAverage (ver acima): o PoB mostra só o dano médio
            // e o CombinedDPS parte dele, sem velocidade. Nos totens mantemos a
            // Speed (= cast rate do totem) pra mostrar o dano total × totens.
            if !has_type("UsedByTotem") {
                stats.remove("Speed");
            }
            stats.insert(
                "AverageDamage".into(),
                Stat {
                    value: avg_hit * crit_effect * scaled,
                    breakdown: {
                        let mut bd = vec![
                            Contribution {
                                source: "Average damage per hit".into(),
                                mod_type: "BASE".into(),
                                value: avg_hit,
                            },
                            Contribution {
                                source: format!("Critical ({crit}% × +{}%)", crit_bonus.round()),
                                mod_type: "MORE".into(),
                                value: (crit_effect - 1.) * 100.,
                            },
                        ];
                        extra_bd(&mut bd);
                        bd
                    },
                },
            );
        } else if rate > 0. {
            stats.insert(
                "DPS".into(),
                Stat {
                    value: dps,
                    breakdown: {
                        let mut bd = vec![
                            Contribution {
                                source: "Average damage per hit".into(),
                                mod_type: "BASE".into(),
                                value: avg_hit,
                            },
                            Contribution {
                                source: format!("Critical ({crit}% × +{}%)", crit_bonus.round()),
                                mod_type: "MORE".into(),
                                value: (crit_effect - 1.) * 100.,
                            },
                        ];
                        extra_bd(&mut bd);
                        if (dps_mult - 1.).abs() > 1e-9 {
                            bd.push(Contribution {
                                source: format!("DPS multiplier for this skill ×{}", round2(dps_mult)),
                                mod_type: "MORE".into(),
                                value: (dps_mult - 1.) * 100.,
                            });
                        }
                        bd.push(Contribution {
                            source: format!(
                                "{} per second ×{:.2}",
                                if attack { "Attacks" } else { "Casts" },
                                rate
                            ),
                            mod_type: "MORE".into(),
                            value: (rate - 1.) * 100.,
                        });
                        bd
                    },
                },
            );
        }
        if attack {
            let (_, _, acc) = db.calc_c(&["Accuracy"], &["Accuracy"], 0., cfg);
            stats.insert(
                "Accuracy".into(),
                Stat {
                    value: acc.round(),
                    breakdown: db.breakdown_c(&["Accuracy"], cfg),
                },
            );
            // ---- Chance de acerto (CalcOffence.lua "Calculate hit chance"):
            // inimigo do nível da personagem (máx. MaxEnemyLevel do PoB), a
            // evasion da tabela dos monstros, sem penalidade de distância
            // (a Configuração vai poder mudar isto).
            let an = ["Accuracy", "AccuracyVsEnemy"];
            let mut acc_vs = (db.sum_c("BASE", &an, cfg) * (1. + db.sum_c("INC", &an, cfg) / 100.) * db.more_c(&an, cfg))
                .floor()
                .max(0.);
            // Penalidade de distância (PoE2): "Distance to enemy" da
            // Configuração (Multiplier:enemyDistance, 10 = 1 m).
            if let (Some(&max_pen), false) = (c.misc.get("MaxAccuracyRangePenalty"), db.flag("NoAccuracyDistancePenalty", cfg)) {
                let start = c.k("misc", "AccuracyFalloffStart");
                let end = c.k("misc", "AccuracyFalloffEnd");
                let dist = (db.multiplier("enemyDistance", cfg)).clamp(start, end);
                let m = (1. + db.sum_c("INC", &["AccuracyPenalty"], cfg) / 100.) * db.more_c(&["AccuracyPenalty"], cfg);
                let pen = 1. - (dist - start) / (end - start) * (max_pen * m).floor() / 100.;
                acc_vs = (acc_vs * pen).floor();
            }
            let lvl = c.enemy_level.max(1.) as usize;
            // Evasion do inimigo: a da Configuração (placeholder do tipo de
            // boss), senão a tabela dos monstros.
            let cfg_evasion = db.enemy.as_deref().map_or(0., |e| {
                e.sum_c("BASE", &["Evasion"], GLOBAL) * (1. + e.sum_c("INC", &["Evasion"], GLOBAL) / 100.) * e.more_c(&["Evasion"], GLOBAL)
            });
            let evasion = if cfg_evasion > 0. { Some(cfg_evasion.round()) } else { c.monster_evasion.get(lvl - 1).copied() };
            if let Some(evasion) = evasion {
                let raw = if acc_vs < 0. {
                    5.
                } else if game == "poe1" {
                    acc_vs / (acc_vs + (evasion / 5.).powf(0.9)) * 125.
                } else {
                    acc_vs * 1.25 / (acc_vs + evasion * 0.3) * 100.
                };
                let mut hit = raw.round().clamp(5., 100.);
                hit *= (1. + db.sum_c("INC", &["HitChance"], cfg) / 100.) * db.more_c(&["HitChance"], cfg);
                if db.flag("CannotBeEvaded", cfg) || skill_data.contains_key("cannotBeEvaded") {
                    hit = 100.;
                }
                let hit = hit.min(100.);
                stats.insert(
                    "HitChance".into(),
                    Stat {
                        value: round2(hit),
                        breakdown: vec![
                            Contribution {
                                source: format!("Accuracy against the enemy {acc_vs}"),
                                mod_type: "BASE".into(),
                                value: acc_vs,
                            },
                            Contribution {
                                source: format!("Enemy level {lvl}: evasion {evasion}"),
                                mod_type: "BASE".into(),
                                value: evasion,
                            },
                        ],
                    },
                );
                if let Some(d) = stats.get("DPS").map(|d| d.value) {
                    stats.insert(
                        "DPSWithHit".into(),
                        Stat {
                            value: d * hit / 100.,
                            breakdown: vec![
                                Contribution {
                                    source: "DPS (hit)".into(),
                                    mod_type: "BASE".into(),
                                    value: d,
                                },
                                Contribution {
                                    source: format!("Hit chance {}%", round2(hit)),
                                    mod_type: "MORE".into(),
                                    value: hit - 100.,
                                },
                            ],
                        },
                    );
                }
            }
        }

        // ---- Impale. Mecânica DIFERENTE por jogo:
        // PoE2 (poe2wiki + PoB2 Misc.lua `ImpalePercentage=0.3`, `ImpaleMaximumStacks=60`):
        //   impale guarda 30% do físico pré-mitigação; cada ataque extrai só o
        //   impale MAIS FORTE (1 por hit, não a soma) e junta a Magnitude ao físico
        //   pré-mitigação do hit. Steady-state (hits próprios uniformes): o mais forte
        //   ≈ 0,3×(1+effect)×físico guardado, mitigado como físico. SEM ×stacks.
        //   O PoB2 NÃO calcula isto (código morto, ImpaleChance=0); valida-se em jogo.
        // PoE1 (modelo do PoB1, validado vs Perforate Zerker): guarda 10%, soma de
        //   até 5 stacks por hit, como MORE (ImpaleModifier).
        {
            let impale_base = db.sum_c("BASE", &["ImpaleChance"], cfg);
            let impale_crit = db.sum_c("BASE", &["ImpaleChanceOnCrit"], cfg);
            let phys_a = type_avgs.iter().find(|(t, _, _)| *t == "Physical").map(|(_, a, _)| *a).unwrap_or(0.);
            if impale_base + impale_crit > 0. && phys_a > 0. {
                let cf = crit / 100.;
                let impale_chance = (impale_base / 100.).min(1.) * (1. - cf) + (impale_crit / 100.).min(1.) * cf;
                let phys_stored = phys_a * crit_effect;
                let stored_inc = (db.sum_c("INC", &["ImpaleEffect"], cfg)
                    + db.sum_c("INC", &["ImpaleEffectOnBleed"], cfg) * db.sum_c("BASE", &["BleedChance"], cfg) / 100.) / 100.;
                let stored_more = db.more_c(&["ImpaleEffect"], cfg);
                let hit = stats.get("HitChance").map_or(100., |h| h.value);
                let hf2 = HitFlags {
                    projectile: has_type("Projectile") || base_flags.contains("projectile"),
                    attack,
                    trap_mine: has_type("Trapped") || has_type("RemoteMined") || base_flags.contains("trap") || base_flags.contains("mine"),
                };
                let (impale_mod_disp, impale_dps, bd) = if game == "poe2" {
                    // Magnitude extraída (só o mais forte) somada ao físico, mitigada como físico.
                    let pct = c.k("gameConstants", "ImpalePercentage");
                    let magnitude = pct * (1. + stored_inc) * stored_more * phys_stored;
                    let (mult, _) = eff_mult(db, c, "Physical", magnitude, cfg, &hf2);
                    let per_hit = magnitude * mult * hit / 100. * scaled;
                    let dps = if show_average || rate <= 0. { per_hit } else { per_hit * rate };
                    stats.insert("ImpaleMagnitude".into(), Stat { value: round1(magnitude), breakdown: vec![] });
                    (1. + magnitude * mult / (phys_stored).max(1e-9), dps, vec![
                        Contribution { source: "Impale magnitude (30% of stored physical, mitigated)".into(), mod_type: "BASE".into(), value: magnitude * mult },
                    ])
                } else {
                    // PoE1: soma de stacks (base 5) × stored (10%) como MORE.
                    let max_stacks = (c.k("characterConstants", "impaled_debuff_number_of_reflected_hits") + db.sum_c("BASE", &["ImpaleStacksMax"], cfg))
                        * (1. + db.sum_c("BASE", &["ImpaleAdditionalDurationChance"], cfg) / 100.);
                    let cfg_stacks = db.enemy.as_deref().map_or(0., |e| e.sum_c("BASE", &["Multiplier:ImpaleStacks"], GLOBAL));
                    let stacks = if cfg_stacks > 0. { max_stacks.min(cfg_stacks) } else { max_stacks };
                    let stored_base = c.k("misc", "ImpaleStoredDamageBase");
                    let stored_damage = stored_base * (1. + stored_inc) * stored_more;
                    let hit_damage_mod = stored_damage * stacks;
                    let cap = c.k("misc", "EnemyPhysicalDamageReductionCap");
                    let resist = if db.flag("IgnoreEnemyImpalePhysicalDamageReduction", cfg) {
                        0.
                    } else {
                        let (armour, dr) = db.enemy.as_deref().map_or((0., 0.), |e| {
                            let armour = e.override_c("Armour", GLOBAL).unwrap_or_else(|| {
                                (e.sum_c("BASE", &["Armour"], GLOBAL) * (1. + e.sum_c("INC", &["Armour"], GLOBAL) / 100.) * e.more_c(&["Armour"], GLOBAL)).max(0.)
                            });
                            (armour, e.sum_c("BASE", &["PhysicalDamageReduction"], GLOBAL))
                        });
                        let ratio = c.k("misc", "ArmourRatio");
                        let raw = hit_damage_mod * phys_stored;
                        let armour_red = if armour == 0. && raw == 0. { 0. } else { armour / (armour + raw * ratio) * 100. };
                        (dr + db.sum_c("BASE", &["EnemyImpalePhysicalDamageReduction"], cfg) + armour_red).clamp(0., cap)
                    };
                    let taken = db.enemy.as_deref().map_or(1., |e| {
                        (1. + e.sum_c("INC", &["DamageTaken", "PhysicalDamageTaken", "ReflectedDamageTaken"], GLOBAL) / 100.)
                            * e.more_c(&["DamageTaken", "PhysicalDamageTaken", "ReflectedDamageTaken"], GLOBAL)
                    });
                    let impale_mod = 1. + hit_damage_mod * (1. - resist / 100.) * impale_chance * taken;
                    stats.insert("ImpaleStacks".into(), Stat { value: round1(stacks), breakdown: vec![] });
                    stats.insert("ImpaleStoredDamage".into(), Stat { value: round1(stored_damage * 100.), breakdown: vec![] });
                    let per_hit = phys_stored * (impale_mod - 1.) * hit / 100. * scaled;
                    let dps = if show_average || rate <= 0. { per_hit } else { per_hit * rate };
                    (impale_mod, dps, vec![
                        Contribution { source: "Average stored physical damage (pre-mitigation)".into(), mod_type: "BASE".into(), value: phys_stored },
                        Contribution { source: format!("Impale ×{:.3} ({} stacks, {}% chance)", impale_mod, round1(stacks), round2(impale_chance * 100.)), mod_type: "MORE".into(), value: (impale_mod - 1.) * 100. },
                    ])
                };
                stats.insert("ImpaleChance".into(), Stat { value: round2((impale_base * (1. - cf) + impale_crit * cf).min(100.)), breakdown: vec![] });
                stats.insert("ImpaleModifier".into(), Stat { value: round2(impale_mod_disp), breakdown: vec![] });
                if impale_dps > 0. {
                    stats.insert("ImpaleDPS".into(), Stat { value: impale_dps, breakdown: bd });
                }
            }
        }

        // ---- Ailments com dano (PoE2, CalcOffence.lua "Calculate damaging
        // ailment values"): chance (bleed/poison planas; ignite pela
        // percentagem do threshold do inimigo), stacks médios, rolagem média
        // e magnitude. Sem resistências do inimigo (vêm com a Configuração).
        if game == "poe2" && hit {
            let fl = |k: &str| c.pob_flags.get(k).copied().unwrap_or(0);
            let hit_chance = stats.get("HitChance").map_or(100., |s| s.value);
            let crit_mult = 1. + crit_bonus / 100.;
            let lvl = c.enemy_level.max(1.) as usize;
            let threshold = c.monster_ailment_threshold.get(lvl - 1).copied().unwrap_or(0.);
            let modv = |db: &ModDb, names: &[&str], cf: Cfg| (1. + db.sum_c("INC", names, cf) / 100.) * db.more_c(names, cf);
            let typ = |t: &str| {
                damage
                    .iter()
                    .find(|d| d.damage_type == t)
                    .map_or((0., 0.), |d| (d.min * scaled, d.max * scaled))
            };
            for (ail, dtype, from) in [
                ("Bleed", "Physical", &["Physical"][..]),
                ("Poison", "Chaos", &["Physical", "Chaos"][..]),
                ("Ignite", "Fire", &["Fire"][..]),
            ] {
                if flags_set.contains(&format!("Cannot{ail}")) || db.flag(&format!("Cannot{ail}"), cfg) {
                    continue;
                }
                // Dano de origem (sem crítico / com crítico). CalcOffence
                // `canDoAilment`: tipos por omissão (salvo `{t}Cannot{ail}`)
                // + os com `{t}Can{ail}` (Blackflame Covenant: ChaosCanIgnite).
                // Flags da skill (`flags_set`) contam como as do ModDb, como no
                // skillModList do PoB (Hexblast of Contradiction:
                // all_damage_can_ignite_freeze_shock → *CanIgnite).
                let (mut hmin, mut hmax) = (0., 0.);
                let mut used_types: Vec<&str> = vec![];
                // Origem sem crítico por tipo (linhas "Source X" do PoB).
                let mut src_types: Vec<(&str, f64, f64)> = vec![];
                for t in ORDER {
                    if flags_set.contains(&format!("DealNo{t}")) || db.flag(&format!("DealNo{t}"), cfg) {
                        continue;
                    }
                    let ok = if from.contains(&t) {
                        !(flags_set.contains(&format!("{t}Cannot{ail}")) || db.flag(&format!("{t}Cannot{ail}"), cfg))
                    } else {
                        flags_set.contains(&format!("{t}Can{ail}"))
                            || flags_set.contains(&format!("Can{ail}"))
                            || db.flag(&format!("{t}Can{ail}"), cfg) || db.flag(&format!("Can{ail}"), cfg)
                    };
                    if !ok {
                        continue;
                    }
                    let (a, b) = typ(t);
                    if b > 0. {
                        used_types.push(t);
                    }
                    let m = db.more_c(&[&format!("{t}{ail}Buildup")], cfg);
                    hmin += a * m;
                    hmax += b * m;
                    if b > 0. {
                        src_types.push((t, a * m, b * m));
                    }
                }
                if hmax <= 0. {
                    continue;
                }
                let (cmin, cmax) = (hmin * crit_mult, hmax * crit_mult);
                let (on_hit, on_crit) = if ail == "Ignite" {
                    if threshold <= 0. {
                        (0., 0.)
                    } else {
                        let names = ["EnemyIgniteChance", "AilmentChance"];
                        let base = db.sum_c("BASE", &names, cfg);
                        let m = modv(&*db, &names, cfg);
                        let k = c.k("gameConstants", "IgniteChanceMultiplier");
                        (
                            (((hmin + hmax) / 2. / threshold * k + base) * m).min(100.),
                            (((cmin + cmax) / 2. / threshold * k + base) * m).min(100.),
                        )
                    }
                } else {
                    let n = format!("{ail}Chance");
                    let names = [n.as_str(), "AilmentChance"];
                    let v = db
                        .override_c(&n, cfg)
                        .unwrap_or(db.sum_c("BASE", &names, cfg) * modv(&*db, &names, cfg))
                        .min(100.);
                    (v, v)
                };
                if on_hit + on_crit <= 0. {
                    continue;
                }
                let dot_cfg = Cfg {
                    flags: fl("ModFlag:Dot")
                        | fl("ModFlag:Ailment")
                        | (cfg.flags & fl("ModFlag:WeaponMask"))
                        | if cfg.flags & mf::MELEE != 0 { fl("ModFlag:MeleeHit") } else { 0 },
                    keyword_flags: (cfg.keyword_flags & !kf::HIT)
                        | fl(&format!("KeywordFlag:{ail}"))
                        | fl("KeywordFlag:Ailment")
                        | fl(&format!("KeywordFlag:{dtype}Dot")),
                    crit: true,
                    ..cfg
                };
                let sn = format!("{ail}Stacks");
                let max_stacks = if db.flag(&format!("{ail}CanStack"), cfg) {
                    db.override_c(&sn, cfg)
                        .unwrap_or((1. + db.sum_c("BASE", &[&sn], cfg)) * db.more_c(&[&sn], cfg))
                } else {
                    1.
                };
                let rate_mod = modv(&*db, &[&format!("{ail}Faster")], cfg) / modv(&*db, &[&format!("{ail}Slower")], cfg);
                let type_mod = if matches!(dtype, "Physical" | "Chaos") { dtype } else { "Elemental" };
                // CalcOffence: duração da skill (`{ail}DurationIsSkillDuration`)
                // > OVERRIDE `{ail}DurationBase` (Crimson Assault: bleed 1 s)
                // > constante do jogo.
                let skill_dur = skill_data
                    .contains_key(&format!("{}DurationIsSkillDuration", ail.to_lowercase()))
                    .then(|| skill_data.get("duration").copied())
                    .flatten();
                let dur_base = skill_dur
                    .or_else(|| db.override_c(&format!("{ail}DurationBase"), GLOBAL))
                    .or_else(|| c.opt("misc", &format!("{ail}DurationBase")));
                let Some(dur_base) = dur_base else {
                    c.note_missing(&format!("misc.{ail}DurationBase"));
                    continue;
                };
                let (n1, n3) = (format!("Enemy{ail}Duration"), format!("Enemy{type_mod}AilmentDuration"));
                let mut dur_names: Vec<&str> = vec![&n1, "EnemyAilmentDuration", &n3, "DamagingAilmentDuration"];
                // Duração = a da skill: os mods de "Duration" também contam.
                if skill_dur.is_some() {
                    dur_names.push("Duration");
                }
                let dur = dur_base * modv(&*db, &dur_names, dot_cfg).max(0.) / rate_mod;
                // Quantos ficam ativos ao mesmo tempo, atacando sem parar.
                let chance = on_hit / 100. * (1. - crit / 100.) + on_crit / 100. * crit / 100.;
                let mut stacks = hit_chance / 100. * chance;
                stacks *= match cooldown.as_ref() {
                    Some((cd, _)) if *cd > 0. => dur / cd.max(if rate > 0. { 1. / rate } else { 0. }),
                    _ if rate > 0. && !show_average => dur * rate,
                    _ => 1.,
                };
                let potential = stacks / max_stacks;
                let roll = if potential > 1. {
                    (stacks - (max_stacks - 1.) / 2.) / (stacks + 1.) * 100.
                } else {
                    50.
                };
                let hit_avg = hmin + (hmax - hmin) * roll / 100.;
                let crit_avg = cmin + (cmax - cmin) * roll / 100.;
                // Com mais stacks é mais provável haver um vindo de crítico.
                let acrit = 100. * (1. - (1. - crit / 100.).powf(potential.max(1.)));
                let magnitude = modv(&*db, &["AilmentMagnitude"], dot_cfg);
                let Some(pct) = c.opt("misc", &format!("{ail}PercentBase")) else {
                    c.note_missing(&format!("misc.{ail}PercentBase"));
                    continue;
                };
                let (fh, fc) = (on_hit * (1. - acrit / 100.), on_crit * acrit / 100.);
                let base_val = if fh + fc > 0. {
                    (hit_avg * fh + crit_avg * fc) / (fh + fc)
                } else {
                    0.
                } * pct
                    * magnitude;
                let effect = modv(&*db, &["AilmentEffect"], dot_cfg);
                let active = stacks.min(max_stacks);
                let cap = c.k("misc", "DotDpsCap");
                // Defesa do inimigo (resistência + taken), `{ail}ToChaos`
                // muda o tipo (CalcOffence `effMult`).
                let eff_type = if db.flag(&format!("{ail}ToChaos"), cfg) {
                    "Chaos"
                } else if db.flag(&format!("{ail}ToFire"), cfg) {
                    "Fire"
                } else {
                    dtype
                };
                let (eff, eff_res) = dot_eff_mult(db, c, eff_type);
                let dps = (base_val * effect * rate_mod * active * eff).min(cap);
                if dps <= 0. {
                    continue;
                }
                ailment_dps += dps;
                ailment_damage += dps * dur;
                let mut bd = vec![
                    Contribution {
                        source: format!("Average source damage ({} roll {}%)", used_types.join("+"), round2(roll)),
                        mod_type: "BASE".into(),
                        value: (hit_avg * fh + crit_avg * fc) / (fh + fc),
                    },
                    Contribution {
                        source: format!("{}% per second", round2(pct * 100.)),
                        mod_type: "MORE".into(),
                        value: (pct - 1.) * 100.,
                    },
                ];
                bd.extend(db.breakdown_c(&["AilmentMagnitude", "AilmentEffect", &format!("{ail}Faster")], dot_cfg));
                if eff != 1. {
                    bd.push(Contribution {
                        source: format!("{eff_type}: enemy resistance {}% and damage taken (×{:.3})", round2(eff_res), eff),
                        mod_type: "MORE".into(),
                        value: (eff - 1.) * 100.,
                    });
                }
                if active != 1. {
                    bd.push(Contribution {
                        source: format!("{} active stacks (max. {})", round2(active), round2(max_stacks)),
                        mod_type: "MORE".into(),
                        value: (active - 1.) * 100.,
                    });
                }
                stats.insert(format!("{ail}DPS"), Stat { value: dps, breakdown: bd });
                // As linhas da secção do ailment no PoB2: origem por tipo (sem
                // crítico), origem média, mod efetivo do inimigo, dano de todas
                // as instâncias (`{ail}Damage` = DPS × duração) e stacks ativos.
                // Sem `{ail}DotMulti`: o PoB2 não tem esse conceito aqui.
                for (t, lo, hi) in &src_types {
                    stats.insert(format!("{ail}Source{t}Min"), Stat { value: round1(*lo), breakdown: vec![] });
                    stats.insert(format!("{ail}Source{t}Max"), Stat { value: round1(*hi), breakdown: vec![] });
                }
                let mut src_bd: Vec<Contribution> = src_types
                    .iter()
                    .map(|(t, lo, hi)| Contribution {
                        source: format!("{t}: source {:.0}–{:.0} (non-crit)", lo, hi),
                        mod_type: "BASE".into(),
                        value: (lo + hi) / 2.,
                    })
                    .collect();
                src_bd.push(Contribution {
                    source: format!(
                        "Non-crit {:.1} / crit {:.1}, weights {:.3}/{:.3} (roll {}%)",
                        hit_avg,
                        crit_avg,
                        fh / (fh + fc),
                        fc / (fh + fc),
                        round2(roll)
                    ),
                    mod_type: "BASE".into(),
                    value: (hit_avg * fh + crit_avg * fc) / (fh + fc),
                });
                stats.insert(
                    format!("{ail}SourceDamage"),
                    Stat { value: round1((hit_avg * fh + crit_avg * fc) / (fh + fc)), breakdown: src_bd },
                );
                stats.insert(format!("{ail}EffectiveDPSMod"), Stat { value: (eff * 1000.).round() / 1000., breakdown: vec![] });
                stats.insert(format!("{ail}DamagePerInstance"), Stat { value: round1(dps * dur), breakdown: vec![] });
                stats.insert(
                    format!("{ail}Stacks"),
                    Stat {
                        value: round2(active),
                        breakdown: vec![
                            Contribution { source: format!("Max {ail} stacks"), mod_type: "BASE".into(), value: round2(max_stacks) },
                            Contribution {
                                source: format!("Stack potential {}%", round2(potential * 100.)),
                                mod_type: "BASE".into(),
                                value: round2(potential * 100.),
                            },
                        ],
                    },
                );
                stats.insert(
                    format!("{ail}Chance"),
                    Stat {
                        value: round2(chance * 100.),
                        breakdown: if ail == "Ignite" {
                            vec![Contribution {
                                source: format!("Enemy level {lvl} threshold: {threshold}"),
                                mod_type: "BASE".into(),
                                value: threshold,
                            }]
                        } else {
                            db.breakdown_c(&[&format!("{ail}Chance"), "AilmentChance"], cfg)
                        },
                    },
                );
                stats.insert(
                    format!("{ail}Duration"),
                    Stat {
                        value: round2(dur),
                        breakdown: db.breakdown_c(
                            &[&format!("Enemy{ail}Duration"), "EnemyAilmentDuration", "DamagingAilmentDuration"],
                            dot_cfg,
                        ),
                    },
                );
            }
        }

        // ---- Ailments com dano (PoE1, CalcOffence.lua CalcAilments): o dano de
        // origem é o do golpe mas com o scaling da config de DoT (increased
        // Damage over Time, "more Damage with Ailments" de Deadly/Unbound
        // Ailments) em vez do scaling do golpe; × percentagem base (poison 30%,
        // ignite 90%, bleed 70%) × DotMultiplier × efeito × stacks × defesa do
        // inimigo. Chance plana por `{ail}Chance` (ao contrário do poe2).
        if game == "poe1" && hit {
            let flp = |k: &str| c.pob_flags.get(k).copied().unwrap_or(0);
            let hc = stats.get("HitChance").map_or(100., |s| s.value);
            // PoE1 "crit confirmation roll" (CalcOffence): crítico × chance de
            // acerto quando < 100% — é esse o peso crítico dos ailments.
            let cc = (crit / 100. * if hc < 100. { hc / 100. } else { 1. }).clamp(0., 1.);
            let modv = |db: &ModDb, names: &[&str], cf: Cfg| (1. + db.sum_c("INC", names, cf) / 100.) * db.more_c(names, cf);
            for (ail, dtype, from) in [
                ("Bleed", "Physical", &["Physical"][..]),
                ("Poison", "Chaos", &["Physical", "Chaos"][..]),
                ("Ignite", "Fire", &["Fire"][..]),
            ] {
                if flags_set.contains(&format!("Cannot{ail}")) || db.flag(&format!("Cannot{ail}"), cfg) {
                    continue;
                }
                // Só ataques podem causar bleed.
                if ail == "Bleed" && cfg.flags & mf::ATTACK == 0 {
                    continue;
                }
                // Chance (CalcOffence): ignite é ailment elemental → mod
                // `EnemyIgniteChance` e os CRÍTICOS causam sempre (chance 100 no
                // crit). Poison/bleed: `{ail}Chance`, crit = hit.
                let (mut on_hit, mut on_crit) = if ail == "Ignite" {
                    let base = db.sum_c("BASE", &["EnemyIgniteChance"], cfg).clamp(0., 100.);
                    let crit = if db.flag("CritsDontAlwaysIgnite", cfg) { base } else { 100. };
                    (base, crit)
                } else {
                    let v = db
                        .override_c(&format!("{ail}Chance"), cfg)
                        .unwrap_or_else(|| db.sum_c("BASE", &[&format!("{ail}Chance")], cfg))
                        .clamp(0., 100.);
                    (v, v)
                };
                // CalcOffence `ChaosPoisonChance` ("Your Chaos Damage has X%
                // chance to Poison"): com golpe de chaos, soma-se à chance
                // (máx. 100) e a origem não-chaos escala por chance ÷ chance
                // com chaos (`nonChaosMult`) — só o chaos usa a chance extra.
                let mut non_chaos_mult = 1.;
                if ail == "Poison" {
                    let chaos_hit = type_avgs.iter().any(|(t, a, _)| *t == "Chaos" && *a > 0.);
                    let chaos_can = !(flags_set.contains("ChaosCannotPoison") || db.flag("ChaosCannotPoison", cfg));
                    let cp = if chaos_hit && chaos_can {
                        db.sum_c("BASE", &["ChaosPoisonChance"], cfg).clamp(0., 100.)
                    } else {
                        0.
                    };
                    if cp > 0. {
                        let (h2, c2) = ((on_hit + cp).min(100.), (on_crit + cp).min(100.));
                        let w = |h: f64, c: f64| h * (1. - cc) + c * cc;
                        non_chaos_mult = if w(h2, c2) > 0. { w(on_hit, on_crit) / w(h2, c2) } else { 1. };
                        (on_hit, on_crit) = (h2, c2);
                    }
                }
                if on_hit + on_crit <= 0. {
                    continue;
                }
                let dot_cfg = Cfg {
                    flags: flp("ModFlag:Dot")
                        | flp("ModFlag:Ailment")
                        | (cfg.flags & flp("ModFlag:WeaponMask"))
                        | if cfg.flags & mf::MELEE != 0 { flp("ModFlag:MeleeHit") } else { 0 },
                    keyword_flags: (cfg.keyword_flags & !kf::HIT)
                        | flp(&format!("KeywordFlag:{ail}"))
                        | flp("KeywordFlag:Ailment")
                        | flp(&format!("KeywordFlag:{dtype}Dot")),
                    crit: true,
                    ..cfg
                };
                let rate_mod = modv(&*db, &[&format!("{ail}Faster")], dot_cfg)
                    / modv(&*db, &[&format!("{ail}Slower")], dot_cfg).max(1e-9);
                // Duração.
                let skill_dur = skill_data
                    .contains_key(&format!("{}DurationIsSkillDuration", ail.to_lowercase()))
                    .then(|| skill_data.get("duration").copied())
                    .flatten();
                let dur_base = skill_dur
                    .or_else(|| db.override_c(&format!("{ail}DurationBase"), GLOBAL))
                    .or_else(|| c.opt("misc", &format!("{ail}DurationBase")));
                let Some(dur_base) = dur_base else {
                    c.note_missing(&format!("misc.{ail}DurationBase"));
                    continue;
                };
                let n1 = format!("Enemy{ail}Duration");
                let mut dur_names: Vec<&str> =
                    vec![&n1, "EnemyAilmentDuration", "DamagingAilmentDuration"];
                if skill_dur.is_some() {
                    dur_names.push("Duration");
                }
                let dur = dur_base * modv(&*db, &dur_names, dot_cfg).max(0.) / rate_mod;
                // CalcOffence (poison): stacks < poisons por golpe (os poisons
                // não se sobrepõem) e sem "# of Poison on enemy" na Configuração
                // → `Condition:NonPoisonedOnly` (ex. "Poisons you inflict on
                // non-Poisoned Enemies deal X% increased Damage"). Antes da
                // origem, como o PoB. Sem velocidade: hit chance × chance ×
                // poisons por golpe (sem duração), como o PoB. Skills
                // showAverage: o EP não tem a velocidade (o PoB usa a HitSpeed)
                // → assume stacks = poisons por golpe (a condição não liga).
                // Poisons por golpe ("inflict x additional poisons"):
                // 1 + min(AdditionalPoisonChance/100, 1) + AdditionalPoisonStacks,
                // ou 1 com CannotMultiplePoison. `PoisonStackLimit` (MIN):
                // limite em múltiplos dos poisons por golpe.
                let mut poison_stacks: Option<(f64, f64, Option<f64>)> = None;
                if ail == "Poison" {
                    let additional = if db.flag("CannotMultiplePoison", cfg) {
                        1.
                    } else {
                        1. + (db.sum_c("BASE", &["AdditionalPoisonChance"], cfg) / 100.).min(1.)
                            + db.sum_c("BASE", &["AdditionalPoisonStacks"], cfg)
                    };
                    let ch = (on_hit * (1. - cc) + on_crit * cc) / 100.;
                    let per_sec = if rate > 0. && !show_average {
                        match cooldown.as_ref() {
                            Some((cd, _)) if *cd > 0. => 1. / cd,
                            _ => rate,
                        }
                    } else {
                        0.
                    };
                    let mut stacks = if per_sec > 0. {
                        hc / 100. * ch * additional * dps_mult * stack_mult * dur * per_sec
                    } else if show_average {
                        additional
                    } else {
                        hc / 100. * ch * additional * dps_mult * stack_mult
                    };
                    let limit = db.of("MIN", &["PoisonStackLimit"], cfg).map(|(_, v)| v).reduce(f64::min);
                    if let Some(l) = limit.filter(|l| *l > 0. && stacks > *l) {
                        let max = (l / additional).ceil() * additional;
                        stacks = stacks.min(max);
                    }
                    let on_enemy = c.config_num.get("multiplierPoisonOnEnemy").copied().unwrap_or(0.);
                    if stacks < additional && on_enemy == 0. {
                        db.add("Condition:NonPoisonedOnly", "FLAG", 1., "Calculation");
                    }
                    if db.flag("Condition:NonPoisonedOnly", cfg) {
                        stacks = stacks.min(additional);
                    }
                    poison_stacks = Some((stacks, additional, limit));
                }
                // Dano de origem: por tipo que alimenta o ailment, troca o
                // scaling do golpe (tcfg) pelo de DoT (dot_cfg); mantém base e
                // conversão (já no type_avg do golpe).
                let mut source = 0.;
                let mut used: Vec<&str> = vec![];
                // Origem por tipo (p/ o roll do ignite: min/max do golpe do tipo)
                // + detalhe p/ o breakdown: (tipo, origem, base sem mods de
                // golpe, INC e MORE da config de DoT).
                let mut parts: Vec<(&str, f64)> = vec![];
                let mut part_info: Vec<(&str, f64, f64, f64)> = vec![];
                for (t, type_avg, tcfg) in &type_avgs {
                    let can = if from.contains(t) {
                        !(flags_set.contains(&format!("{t}Cannot{ail}")) || db.flag(&format!("{t}Cannot{ail}"), cfg))
                    } else {
                        flags_set.contains(&format!("{t}Can{ail}"))
                            || flags_set.contains(&format!("Can{ail}"))
                            || db.flag(&format!("{t}Can{ail}"), cfg) || db.flag(&format!("Can{ail}"), cfg)
                    };
                    if !can || *type_avg <= 0. {
                        continue;
                    }
                    let mut names: Vec<String> = vec!["Damage".into(), format!("{t}Damage")];
                    if matches!(*t, "Fire" | "Cold" | "Lightning") {
                        names.push("ElementalDamage".into());
                    }
                    let n: Vec<&str> = names.iter().map(String::as_str).collect();
                    // CalcOffence `calcAilmentSourceDamage(…, typeFlags)`: a
                    // origem leva também os mods do tipo do ailment
                    // (`damageStatsForTypes[tipo | dtype]`) — poison de físico
                    // soma ChaosDamage, ignite de raio/frio/físico soma
                    // FireDamage (+ ElementalDamage). O golpe fica com `n`.
                    let mut dot_names = names.clone();
                    let dmg_dtype = format!("{dtype}Damage");
                    if !dot_names.contains(&dmg_dtype) {
                        dot_names.push(dmg_dtype);
                    }
                    if matches!(dtype, "Fire" | "Cold" | "Lightning") && !dot_names.iter().any(|x| x == "ElementalDamage") {
                        dot_names.push("ElementalDamage".into());
                    }
                    let dn: Vec<&str> = dot_names.iter().map(String::as_str).collect();
                    let dcfg = Cfg {
                        keyword_flags: dot_cfg.keyword_flags | type_kf(t),
                        ..dot_cfg
                    };
                    // PoE1: `calcAilmentSourceDamage` = `calcDamage(dotCfg, tipo,
                    // typeFlags = dtype)` × parte não convertida — a mesma cadeia
                    // de conversão/ganho do golpe (`chain`), com os mods da
                    // config de DoT dos tipos por onde passou + o do ailment.
                    if let Some((bt, cv, gn, ml)) = ail_tables.as_ref() {
                        let i = ORDER.iter().position(|x| x == t).unwrap_or(0);
                        let names_of = |types: &[&str]| -> Vec<String> {
                            let mut v = vec!["Damage".to_string()];
                            for x in types {
                                let k = format!("{x}Damage");
                                if !v.contains(&k) {
                                    v.push(k);
                                }
                            }
                            if types.iter().any(|x| matches!(*x, "Fire" | "Cold" | "Lightning")) {
                                v.push("ElementalDamage".into());
                            }
                            v
                        };
                        let m_dot = |types: &[&str]| {
                            let v = names_of(types);
                            let r: Vec<&str> = v.iter().map(String::as_str).collect();
                            modv(&*db, &r, dcfg)
                        };
                        let one = |_: &[&str]| 1.;
                        let (lo, hi) = chain(i, &mut vec![dtype], bt, cv, gn, &m_dot);
                        let (blo, bhi) = chain(i, &mut vec![dtype], bt, cv, gn, &one);
                        let more_lo = db.more_c(&[&format!("Min{t}Damage")], dcfg);
                        let more_hi = db.more_c(&[&format!("Max{t}Damage")], dcfg);
                        let avg = (lo * more_lo + hi * more_hi) / 2. * ml[i];
                        if avg <= 0. {
                            continue;
                        }
                        let part = avg * scaled * if *t == "Chaos" { 1. } else { non_chaos_mult };
                        let inc_v = names_of(&[t, dtype]);
                        let inc_n: Vec<&str> = inc_v.iter().map(String::as_str).collect();
                        source += part;
                        parts.push((t, part));
                        part_info.push((t, (blo + bhi) / 2. * ml[i] * scaled, db.sum_c("INC", &inc_n, dcfg), db.more_c(&inc_n, dcfg)));
                        used.push(t);
                        continue;
                    }
                    let hit_mod = modv(&*db, &n, *tcfg);
                    if hit_mod <= 0. {
                        continue;
                    }
                    let part = type_avg * scaled * modv(&*db, &dn, dcfg) / hit_mod * if *t == "Chaos" { 1. } else { non_chaos_mult };
                    source += part;
                    parts.push((t, part));
                    part_info.push((t, type_avg * scaled / hit_mod, db.sum_c("INC", &dn, dcfg), db.more_c(&dn, dcfg)));
                    used.push(t);
                }
                if source <= 0. {
                    continue;
                }
                // DotMultiplier (bucket próprio, não "increased Damage"): sem
                // crítico e com crítico (CalcOffence sub_pass 1/2), pesados mais
                // abaixo pela porção de instâncias criadas por críticos.
                let dm_names = ["DotMultiplier".to_string(), format!("{dtype}DotMultiplier")];
                let dmn: Vec<&str> = dm_names.iter().map(String::as_str).collect();
                let dot_multi_crit = 1. + db.sum_c("BASE", &dmn, dot_cfg) / 100.;
                let dot_multi_hit = 1. + db.sum_c("BASE", &dmn, Cfg { crit: false, ..dot_cfg }) / 100.;
                // O ailment usa o dano BASE do golpe × DotMultiplier — NÃO o
                // multiplicador de crítico (ailments não dão crítico; o crit só
                // decide se é aplicado, não a magnitude). CalcOffence:
                // sourceCritDmg usa o CritDotMulti, não o crit do golpe.
                // Chance total por golpe (p/ stacks): porção de golpes +
                // porção de críticos (CalcOffence calcAilmentDamage).
                let (fh, fc) = (on_hit * (1. - cc), on_crit * cc);
                let chance = fh + fc;
                if chance <= 0. {
                    continue;
                }
                let Some(pct_raw) = c.opt("misc", &format!("{ail}PercentBase")) else {
                    c.note_missing(&format!("misc.{ail}PercentBase"));
                    continue;
                };
                let pct = if ail == "Bleed" { pct_raw / 100. } else { pct_raw };
                let effect = modv(&*db, &["AilmentEffect"], dot_cfg);
                // CalcOffence (PoE1): ignite — stacks potenciais (aplicados ×
                // duração ÷ max(cooldown, tempo do golpe)), roll médio
                // (só o ignite mais forte conta: (n − (max−1)/2)/(n+1), senão
                // 50%) e chance de a fonte ser crítica 1 − (1 − cc)^n.
                // Peso crítico/não-crítico do DoT multi como calcAilmentDamage.
                let (roll_mult, src_cc) = if ail == "Ignite" && !db.flag("IgniteCanStack", cfg) {
                    let ch = chance / 100. * hc / 100.;
                    let n = match cooldown.as_ref() {
                        Some((cd, _)) if *cd > 0. => ch * dps_mult * dur / cd.max(if rate > 0. { 1. / rate } else { 0. }),
                        _ if rate > 0. => ch * dps_mult * dur * rate,
                        _ => ch * dps_mult,
                    };
                    let roll = if n > 1. { n / (n + 1.) } else { 0.5 };
                    let mut rolled = 0.;
                    for (t, part) in &parts {
                        rolled += match damage.iter().find(|d: &&DamageRange| d.damage_type == *t) {
                            Some(d) if d.max + d.min > 0. => part * (d.min + (d.max - d.min) * roll) / ((d.min + d.max) / 2.),
                            _ => *part,
                        };
                    }
                    (rolled / source, 1. - (1. - cc).powf(n.max(1.)))
                } else {
                    (1., cc)
                };
                let (from_hit, from_crit) = (on_hit * (1. - src_cc), on_crit * src_cc);
                let w_crit = if from_hit + from_crit > 0. { from_crit / (from_hit + from_crit) } else { 0. };
                let dot_multi = dot_multi_hit * (1. - w_crit) + dot_multi_crit * w_crit;
                let base_src = source * roll_mult * dot_multi;
                let base_val = base_src * pct;
                // Defesa do inimigo (resist + taken, sem armadura). Bleed usa
                // redução física; poison/ignite a resistência do tipo.
                let (eff, eff_res) = dot_eff_mult(db, c, dtype);
                let cap = c.k("misc", "DotDpsCap");
                let single = (base_val * effect * rate_mod * eff).min(cap);
                if single <= 0. {
                    continue;
                }
                // Stacks: poison acumula (dur × hits/s × chance × hit chance);
                // ignite = 1 (o mais forte) salvo IgniteCanStack; bleed limitado
                // a BleedStacksMax (1 base).
                let chance_per_hit = chance / 100.;
                let per_sec = if rate > 0. && !show_average {
                    match cooldown.as_ref() {
                        Some((cd, _)) if *cd > 0. => 1. / cd,
                        _ => rate,
                    }
                } else {
                    0.
                };
                let raw_stacks = if per_sec > 0. {
                    dur * per_sec * chance_per_hit * hc / 100. * dps_mult
                } else {
                    1.
                };
                // Poison acumula (stacks simultâneos); ignite e bleed não — fica
                // o mais forte, assumido mantido (1 instância), salvo
                // IgniteCanStack / BleedStacksMax (Crimson Dance).
                let stacking = ail == "Poison" || db.flag(&format!("{ail}CanStack"), cfg);
                let max_stacks = match ail {
                    "Bleed" => db
                        .override_c("BleedStacksMax", cfg)
                        .unwrap_or_else(|| (1. + db.sum_c("BASE", &["BleedStacksMax"], cfg)).max(1.)),
                    "Poison" => db.override_c("PoisonStacksMax", cfg).unwrap_or(f64::INFINITY),
                    _ => db.override_c(&format!("{ail}StacksMax"), cfg).unwrap_or(1.),
                };
                // showAverage: TotalPoisonDPS = PoisonDPS (um poison), como o PoB.
                let active = match poison_stacks {
                    Some(_) if show_average => 1.,
                    Some((st, _, _)) => st.min(max_stacks),
                    None if stacking => raw_stacks.min(max_stacks),
                    None => 1.,
                };
                let total = (single * active).min(cap);
                if total <= 0. {
                    continue;
                }
                ailment_dps += total;
                ailment_damage += single * dur;
                let mut bd = vec![
                    Contribution {
                        source: format!("Source damage ({}) with DoT config", used.join("+")),
                        mod_type: "BASE".into(),
                        value: base_src,
                    },
                    Contribution {
                        source: format!("{}% per second (base {ail})", round2(pct * 100.)),
                        mod_type: "MORE".into(),
                        value: (pct - 1.) * 100.,
                    },
                ];
                if (dot_multi - 1.).abs() > 1e-9 {
                    bd.push(Contribution {
                        source: "DoT Multiplier".into(),
                        mod_type: "MORE".into(),
                        value: (dot_multi - 1.) * 100.,
                    });
                }
                bd.extend(db.breakdown_c(&["AilmentEffect"], dot_cfg));
                if (eff - 1.).abs() > 1e-9 {
                    bd.push(Contribution {
                        source: format!("{dtype}: enemy defence (resist {}%, ×{:.3})", round2(eff_res), eff),
                        mod_type: "MORE".into(),
                        value: (eff - 1.) * 100.,
                    });
                }
                // Um stack (o `{ail}DPS` do PoB): o mesmo breakdown sem os stacks.
                let single_bd = bd.clone();
                if (active - 1.).abs() > 1e-9 {
                    bd.push(Contribution {
                        source: format!("{} active stacks", round2(active)),
                        mod_type: "MORE".into(),
                        value: (active - 1.) * 100.,
                    });
                }
                stats.insert(format!("{ail}DPS"), Stat { value: total, breakdown: bd });
                // Os números das secções Ignite/Poison/Bleed do PoB: dano de
                // origem, DoT multi efetivo, mod efetivo do inimigo, dano total
                // de uma instância (DPS × duração).
                // Detalhe da origem por tipo (como as linhas "Source X" do PoB):
                // intervalo min–max (do golpe do tipo), base sem mods de golpe,
                // INC/MORE da config de DoT; + chances e DoT multis.
                let mut src_bd: Vec<Contribution> = vec![];
                for (t, base_t, inc_t, more_t) in &part_info {
                    let part = parts.iter().find(|p| p.0 == *t).map_or(0., |p| p.1);
                    let (lo, hi) = match damage.iter().find(|d: &&DamageRange| d.damage_type == *t) {
                        Some(d) if d.max + d.min > 0. => {
                            let avg = (d.min + d.max) / 2.;
                            (part * d.min / avg, part * d.max / avg)
                        }
                        _ => (part, part),
                    };
                    stats.insert(format!("{ail}Source{t}Min"), Stat { value: round1(lo), breakdown: vec![] });
                    stats.insert(format!("{ail}Source{t}Max"), Stat { value: round1(hi), breakdown: vec![] });
                    src_bd.push(Contribution { source: format!("{t}: base {:.0} (sem mods de golpe)", base_t), mod_type: "BASE".into(), value: *base_t });
                    if *inc_t != 0. {
                        src_bd.push(Contribution { source: format!("{t}: increased (DoT config)"), mod_type: "INC".into(), value: *inc_t });
                    }
                    if (*more_t - 1.).abs() > 1e-9 {
                        src_bd.push(Contribution { source: format!("{t}: more (DoT config)"), mod_type: "MORE".into(), value: (*more_t - 1.) * 100. });
                    }
                    src_bd.push(Contribution { source: format!("{t}: source {:.0}–{:.0}", lo, hi), mod_type: "BASE".into(), value: part });
                }
                src_bd.push(Contribution { source: format!("Chance on hit {on_hit:.0}% / on crit {on_crit:.0}% (crit source {:.1}%)", src_cc * 100.), mod_type: "BASE".into(), value: chance });
                src_bd.push(Contribution { source: format!("DoT multi: non-crit ×{dot_multi_hit:.2} / crit ×{dot_multi_crit:.2} (crit weight {:.0}%)", w_crit * 100.), mod_type: "MORE".into(), value: (dot_multi - 1.) * 100. });
                if (roll_mult - 1.).abs() > 1e-9 {
                    src_bd.push(Contribution { source: "Ignite roll (strongest ignite)".into(), mod_type: "MORE".into(), value: (roll_mult - 1.) * 100. });
                }
                stats.insert(format!("{ail}SourceDamage"), Stat { value: round1(base_src), breakdown: src_bd });
                stats.insert(format!("{ail}DotMulti"), Stat { value: round2(dot_multi), breakdown: vec![] });
                stats.insert(format!("{ail}EffectiveDPSMod"), Stat { value: (eff * 1000.).round() / 1000., breakdown: vec![] });
                stats.insert(format!("{ail}DamagePerInstance"), Stat { value: round1(single * dur), breakdown: vec![] });
                stats.insert(
                    format!("{ail}Stacks"),
                    Stat {
                        value: round2(active),
                        breakdown: poison_stacks
                            .iter()
                            .flat_map(|(_, add, lim)| {
                                let mut v = vec![];
                                if (*add - 1.).abs() > 1e-9 {
                                    v.push(Contribution {
                                        source: format!("{} avg. # of poisons inflicted per hit", round2(*add)),
                                        mod_type: "MORE".into(),
                                        value: (add - 1.) * 100.,
                                    });
                                }
                                for (m, what) in [(dps_mult, "dps"), (stack_mult, "stack")] {
                                    if (m - 1.).abs() > 1e-9 {
                                        v.push(Contribution {
                                            source: format!("×{} {what} multiplier for this skill", round2(m)),
                                            mod_type: "MORE".into(),
                                            value: (m - 1.) * 100.,
                                        });
                                    }
                                }
                                if let Some(l) = lim {
                                    v.push(Contribution { source: "Poison stack limit".into(), mod_type: "BASE".into(), value: *l });
                                }
                                v
                            })
                            .collect(),
                    },
                );
                stats.insert(
                    format!("Single{ail}DPS"),
                    Stat { value: round1(single), breakdown: single_bd },
                );
                stats.insert(
                    format!("{ail}Chance"),
                    Stat { value: round2(chance), breakdown: db.breakdown_c(&[&format!("{ail}Chance")], cfg) },
                );
                let mut dur_bd = vec![Contribution {
                    source: format!("Base {ail} duration"),
                    mod_type: "BASE".into(),
                    value: dur_base,
                }];
                dur_bd.extend(db.breakdown_c(&dur_names, dot_cfg));
                stats.insert(
                    format!("{ail}Duration"),
                    Stat { value: round2(dur), breakdown: dur_bd },
                );
            }

            // Ailments sem dano (CalcOffence "elemental ailments"): Shock e
            // Freeze por chance (`Enemy{ail}Chance`; críticos aplicam sempre,
            // salvo `CritsDontAlways{ail}`), Chill em qualquer golpe que o
            // possa causar. Tipos: os por omissão (Lightning → Shock, Cold →
            // Freeze/Chill) + `{t}Can{ail}`, menos `{t}Cannot{ail}` — as mesmas
            // flags genéricas dos ailments com dano (ModDb e da skill).
            for (ail, default_t) in [("Shock", "Lightning"), ("Freeze", "Cold"), ("Chill", "Cold")] {
                let fl = |n: &str| flags_set.contains(n) || db.flag(n, cfg);
                if fl(&format!("Cannot{ail}")) {
                    continue;
                }
                let types: Vec<&str> = type_avgs
                    .iter()
                    .filter(|(t, avg, _)| *avg > 0. && !fl(&format!("DealNo{t}")))
                    .map(|(t, _, _)| *t)
                    .filter(|t| {
                        if *t == default_t {
                            !fl(&format!("{t}Cannot{ail}"))
                        } else {
                            fl(&format!("{t}Can{ail}")) || fl(&format!("Can{ail}"))
                        }
                    })
                    .collect();
                if types.is_empty() {
                    continue;
                }
                let chance_names = [format!("Enemy{ail}Chance")];
                let cn: Vec<&str> = chance_names.iter().map(String::as_str).collect();
                let (chance, chance_bd) = if ail == "Chill" {
                    (100., vec![Contribution { source: format!("{} hits always Chill", types.join("/")), mod_type: "BASE".into(), value: 100. }])
                } else {
                    let base = db.sum_c("BASE", &cn, cfg).clamp(0., 100.);
                    let on_crit = if fl(&format!("CritsDontAlways{ail}")) { base } else { 100. };
                    let total = base * (1. - cc) + on_crit * cc;
                    let mut bd = db.breakdown_c(&cn, cfg);
                    if on_crit > base && cc > 0. {
                        bd.push(Contribution { source: format!("Crits ({}%) always apply", round2(cc * 100.)), mod_type: "BASE".into(), value: (on_crit - base) * cc });
                    }
                    (total, bd)
                };
                if chance <= 0. {
                    continue;
                }
                stats.insert(format!("{ail}Chance"), Stat { value: round2(chance), breakdown: chance_bd });
                // Freeze: a duração depende do dano vs. limiar de ailment do
                // inimigo (ainda não modelado) — só a chance.
                if ail != "Freeze" {
                    let base = c.k("misc", &format!("{ail}DurationBase"));
                    let n1 = format!("Enemy{ail}Duration");
                    let names: Vec<&str> = vec![&n1, "EnemyAilmentDuration", "EnemyElementalAilmentDuration"];
                    let dur = base * modv(&*db, &names, cfg).max(0.);
                    let mut bd = vec![Contribution { source: format!("Base {ail} duration"), mod_type: "BASE".into(), value: base }];
                    bd.extend(db.breakdown_c(&names, cfg));
                    stats.insert(format!("{ail}Duration"), Stat { value: round2(dur), breakdown: bd });
                }
            }
        }
    }

    // ---- Projéteis (CalcOffence.lua: base 1 + ProjectileCount) ----
    if base_flags.contains("projectile") || has_type("Projectile") {
        let count = if db.flag("NoAdditionalProjectiles", cfg) {
            1.
        } else {
            (1. + db.sum_c("BASE", &["ProjectileCount"], cfg)
                + 2. * db.sum_c("BASE", &["TwoAdditionalProjectilesChance"], cfg) / 100.
                + db.sum_c("BASE", &["SurpassingProjectileChance"], cfg) / 100.)
                * db.more_c(&["ProjectileCount"], cfg)
        };
        let mut bd = vec![Contribution {
            source: "Base".into(),
            mod_type: "BASE".into(),
            value: 1.,
        }];
        bd.extend(db.breakdown_c(&["ProjectileCount", "TwoAdditionalProjectilesChance", "SurpassingProjectileChance"], cfg));
        stats.insert(
            "ProjectileCount".into(),
            Stat {
                value: round2(count),
                breakdown: bd,
            },
        );
    }

    // ---- Duração (CalcOffence.lua "Skill duration") ----
    for (key, data_key, kind_name) in [
        ("Duration", "duration", "PrimaryDuration"),
        ("DurationSecondary", "durationSecondary", "SecondaryDuration"),
    ] {
        let names = ["Duration", kind_name, "DamagingAilmentDuration"];
        let base = skill_data.get(data_key).copied().unwrap_or(0.)
            + db.sum_c("BASE", &["Duration", kind_name], cfg);
        if base <= 0. {
            continue;
        }
        let m = ((1. + db.sum_c("INC", &names, cfg) / 100.) * db.more_c(&names, cfg)).max(0.);
        // Arredonda pra cima ao tick do servidor (33 ms).
        let tick = c.tick_rate;
        let v = (base * m * tick).ceil() / tick;
        let mut bd = vec![Contribution {
            source: format!("Skill: {}", active.name),
            mod_type: "BASE".into(),
            value: base,
        }];
        bd.extend(db.breakdown_c(&names, cfg));
        stats.insert(
            key.into(),
            Stat {
                value: round2(v),
                breakdown: bd,
            },
        );
    }

    // ---- DoT da própria skill (CalcOffence.lua "Calculate skill DOT
    // components"): `{Tipo}Dot` dos dados da skill × INC/MORE × DotMultiplier.
    let mut dot_total = 0.;
    {
        let fl = |k: &str| c.pob_flags.get(k).copied().unwrap_or(0);
        let mut dflags = flags | fl("ModFlag:Dot");
        for (bit, key) in [
            (0x200, "dotIsArea"),
            (0x400, "dotIsProjectile"),
            (mf::SPELL, "dotIsSpell"),
            (mf::ATTACK, "dotIsAttack"),
            (mf::HIT, "dotIsHit"),
        ] {
            if !skill_data.contains_key(key) {
                dflags &= !bit;
            }
        }
        let mut instance = 0.;
        for t in UI_ORDER {
            let base = skill_data.get(&format!("{t}Dot")).copied().unwrap_or(0.);
            if base <= 0.
                || flags_set.contains(&format!("DealNo{t}"))
                || db.flag(&format!("DealNo{t}"), cfg)
            {
                continue;
            }
            let dcfg = Cfg {
                flags: dflags,
                keyword_flags: (kw & !kf::HIT) | fl(&format!("KeywordFlag:{t}Dot")),
                ..cfg
            };
            let dn = format!("{t}Damage");
            let mut names = vec!["Damage", dn.as_str()];
            if matches!(t, "Fire" | "Cold" | "Lightning") {
                names.push("ElementalDamage");
            }
            let mult = db.override_c("DotMultiplier", dcfg).unwrap_or(
                db.sum_c("BASE", &["DotMultiplier"], dcfg) + db.sum_c("BASE", &[&format!("{t}DotMultiplier")], dcfg),
            );
            let total = base
                * (1. + db.sum_c("INC", &names, dcfg) / 100.)
                * db.more_c(&names, dcfg)
                * (1. + mult / 100.);
            instance += total;
            let mut bd = vec![Contribution {
                source: format!("Skill: {} ({t} per second)", active.name),
                mod_type: "BASE".into(),
                value: base,
            }];
            bd.extend(db.breakdown_c(&names, dcfg));
            stats.insert(format!("{t}Dot"), Stat { value: total, breakdown: bd });
        }
        if instance > 0. {
            // DoTs que acumulam (cada uso cria outro): × usos/s × duração.
            dot_total = if db.flag("DotCanStack", cfg) {
                instance
                    * stats.get("Speed").map_or(1., |s| s.value)
                    * stats.get("Duration").map_or(1., |s| s.value)
                    * dps_mult
            } else {
                instance
            };
            // CalcOffence: `dotIsCorruptingBlood` (Corrupting Cry, Bloodbarrier…)
            // → TotalDot = 0 e o DoT conta como `CorruptingBloodDPS` (somado
            // ao CombinedDPS, ao lado do Bleed — não é o ailment).
            let key = if db.flag("dotIsCorruptingBlood", cfg) || flags_set.contains("dotIsCorruptingBlood") {
                "CorruptingBloodDPS"
            } else {
                "TotalDot"
            };
            stats.insert(
                key.into(),
                Stat {
                    value: dot_total,
                    breakdown: vec![],
                },
            );
        }
    }

    // ---- Custo / reserva ----
    for (res, amount) in &main.costs {
        let names = [format!("{res}Cost"), "Cost".to_string()];
        let n: Vec<&str> = names.iter().map(String::as_str).collect();
        // CalcOffence "costs": floor(max(0, (base + {res}CostBase) × mult
        // (2 casas) × inc × more + flat {res}Cost/Cost)) — o flat ("-7 to
        // Total Mana Cost of Skills") soma-se DEPOIS dos multiplicadores.
        let mult = (cost_mult * 100. + 0.0001).floor() / 100.;
        let base_add = db.sum_c("BASE", &[&format!("{res}CostBase")], cfg);
        let flat = db.sum_c("BASE", &n, cfg);
        // Eficiência (`{res}CostEfficiency` / `CostEfficiency`, calcLib.mod):
        // divide o custo final, como a eficiência de reserva.
        let eff_names = [format!("{res}CostEfficiency"), "CostEfficiency".to_string()];
        let en: Vec<&str> = eff_names.iter().map(String::as_str).collect();
        let efficiency = ((1. + db.sum_c("INC", &en, cfg) / 100.) * db.more_c(&en, cfg)).max(1e-6);
        let cost = ((amount + base_add) * mult * (1. + db.sum_c("INC", &n, cfg) / 100.) * db.more_c(&n, cfg) + flat)
            .max(0.)
            .floor()
            / efficiency;
        let mut bd = vec![Contribution {
            source: format!("Gem level {}", active.level),
            mod_type: "BASE".into(),
            value: *amount,
        }];
        if cost_mult != 1. {
            bd.push(Contribution {
                source: "Support multiplier".into(),
                mod_type: "MORE".into(),
                value: (cost_mult - 1.) * 100.,
            });
        }
        bd.extend(db.breakdown_c(&n, cfg));
        if efficiency != 1. {
            bd.push(Contribution { source: "Cost efficiency (÷)".into(), mod_type: "MORE".into(), value: (efficiency - 1.) * 100. });
        }
        stats.insert(
            format!("Cost{res}"),
            Stat {
                value: round1(cost),
                breakdown: bd,
            },
        );
    }
    // ---- Reserva (CalcDefence `doActorLifeManaSpiritReservation`) ----
    if has_type("HasReservation") && !has_type("ReservationBecomesCost") {
        if let Some(m) = extra(&main, "reservationMultiplier") {
            res_mult *= 1. + m / 100.;
        }
        let mult = (db.more_c(&["ReservationMultiplier"], cfg) * res_mult * 10000.).floor() / 10000.;
        let lv = |k: &str| skill_data.get(k).copied().or_else(|| extra(&main, k)).unwrap_or(0.);
        const POOLS: [&str; 3] = ["Life", "Mana", "Spirit"];
        let mut flat = [
            lv("lifeReservationFlat"),
            lv("manaReservationFlat"),
            lv("spiritReservationFlat") + db.sum_c("BASE", &["ExtraSpirit"], cfg) + extra_spirit,
        ];
        let mut pct = [lv("lifeReservationPercent"), lv("manaReservationPercent"), lv("spiritReservationPercent")];
        // Blasphemy: reserva por cada curse que suporta.
        if has_type("IsBlasphemy") {
            for (i, p) in POOLS.iter().enumerate() {
                flat[i] += skill_data.get(&format!("blasphemyReservationFlat{p}")).copied().unwrap_or(0.) * curses_in_group as f64;
            }
        }
        if db.flag("BloodMagicReserved", cfg) {
            flat[0] += flat[1];
            pct[0] += pct[1];
            (flat[1], pct[1]) = (0., 0.);
        }
        // Atziri's Communion: % de vida por cada Spirit, em vez de Spirit.
        let per_spirit = db.sum_c("BASE", &["LifeReservePercentPerSpirit"], cfg);
        if per_spirit > 0. {
            pct[0] += (flat[2] + pct[2]) * per_spirit;
            (flat[2], pct[2]) = (0., 0.);
        }
        for (i, p) in POOLS.iter().enumerate() {
            let (rn, en) = (format!("{p}Reserved"), format!("{p}ReservationEfficiency"));
            let more = db.more_c(&[&rn, "Reserved"], cfg);
            let inc = db.sum_c("INC", &[&rn, "Reserved"], cfg);
            let eff = db.sum_c("INC", &[&en, "ReservationEfficiency"], cfg).max(-100.);
            let eff_more = db.more_c(&[&en, "ReservationEfficiency"], cfg);
            if more <= 0. || inc <= -100. {
                continue;
            }
            let k = (100. + inc) / 100. * more / (1. + eff / 100.) / eff_more;
            let mut bd = vec![Contribution { source: format!("Gem level {}", active.level), mod_type: "BASE".into(), value: 0. }];
            if mult != 1. {
                bd.push(Contribution { source: "Reservation multiplier".into(), mod_type: "MORE".into(), value: (mult - 1.) * 100. });
            }
            if eff != 0. {
                bd.push(Contribution { source: "Reservation efficiency".into(), mod_type: "INC".into(), value: eff });
            }
            bd.extend(db.breakdown_c(&[&rn, "Reserved"], cfg));
            for (v, label, digits) in [(flat[i], format!("Reservation{p}"), 0), (pct[i], format!("Reservation{p}Percent"), 2)] {
                if v == 0. {
                    continue;
                }
                let scale = 10f64.powi(digits);
                let r = ((v * mult * k * scale).round() / scale).max(0.);
                let mut bd = bd.clone();
                bd[0].value = v;
                stats.insert(label, Stat { value: r, breakdown: bd });
            }
        }
    }
    if let Some((cd, bd)) = cooldown {
        stats.insert(
            "Cooldown".into(),
            Stat {
                value: round2(cd),
                breakdown: bd,
            },
        );
    }
    let _ = (c, main.level_req);

    if let Some((eff_avg, rate, avg_only, mut bd)) = effective.filter(|e| e.0 > 0.) {
        let hit = stats.get("HitChance").map_or(100., |h| h.value);
        bd.insert(
            0,
            Contribution {
                source: format!("Enemy level {}", c.enemy_level),
                mod_type: "BASE".into(),
                value: c.enemy_level,
            },
        );
        if hit < 100. {
            bd.push(Contribution {
                source: format!("Hit chance {hit}%"),
                mod_type: "MORE".into(),
                value: hit - 100.,
            });
        }
        let per_hit = eff_avg * hit / 100.;
        // A média efetiva por golpe sai sempre (é o «dano médio» vs o inimigo);
        // com ritmo, o DPS efetivo sai também e é dele que parte o Combined.
        if !(avg_only || rate <= 0.) {
            stats.insert("EffectiveDPS".into(), Stat { value: per_hit * rate * dps_mult, breakdown: bd.clone() });
        }
        stats.insert("EffectiveAverageDamage".into(), Stat { value: per_hit, breakdown: bd });
        // Totens: o totem cast a skill ao RITMO DELE (cast rate do totem, com os
        // nodes de totem cast speed e o MORE do Spell Totem — não o ritmo de
        // colocar o totem); o dano total da build = por-cast × cast rate × nº de
        // totens. `TotemsSummoned` já tem o Ancestral Bond (×2).
        if has_type("UsedByTotem") && rate > 0. {
            let totems = db.stat("TotemsSummoned").max(1.);
            stats.insert(
                "TotemDPS".into(),
                Stat {
                    value: per_hit * rate * dps_mult * totems,
                    breakdown: vec![
                        Contribution { source: "Damage per cast".into(), mod_type: "BASE".into(), value: per_hit },
                        Contribution { source: format!("Totem cast rate (×{:.3})", rate), mod_type: "MORE".into(), value: (rate - 1.) * 100. },
                        Contribution { source: format!("{} totens", round1(totems)), mod_type: "MORE".into(), value: (totems - 1.) * 100. },
                    ],
                },
            );
        }
    }
    // Depois do efetivo (senão os golpes entram sem a defesa do inimigo).
    // CalcOffence CombinedDPS = TotalDPS (efetivo) + ailments + DoT.
    let hit_dps = stats
        .get("EffectiveDPS")
        .or_else(|| stats.get("EffectiveAverageDamage"))
        .or_else(|| stats.get("DPSWithHit"))
        .or_else(|| stats.get("DPS"))
        .map_or(0., |s| s.value);
    // showAverage: CombinedDPS = só o golpe; os ailments (dano total, não
    // DPS) vão pro CombinedAvg e o DoT da skill não conta (CalcOffence).
    let impale_avg = if show_average { stats.get("ImpaleDPS").map_or(0., |s| s.value) } else { 0. };
    if show_average && ailment_damage + impale_avg > 0. {
        stats.insert(
            "CombinedAvg".into(),
            Stat {
                value: hit_dps + ailment_damage + impale_avg,
                breakdown: vec![
                    Contribution { source: "Hit".into(), mod_type: "BASE".into(), value: hit_dps },
                    Contribution { source: "Ailments (DPS × duration)".into(), mod_type: "BASE".into(), value: ailment_damage },
                    Contribution { source: "Impale".into(), mod_type: "BASE".into(), value: impale_avg },
                ],
            },
        );
    }
    let (ailment_dps, dot_total) = if show_average { (0., 0.) } else { (ailment_dps, dot_total) };
    // Impale entra no CombinedDPS (DPS) ou, em showAverage, já foi somado no
    // CombinedAvg acima.
    let impale_dps = if show_average { 0. } else { stats.get("ImpaleDPS").map_or(0., |s| s.value) };
    if ailment_dps + dot_total + impale_dps > 0. {
        stats.insert(
            "CombinedDPS".into(),
            Stat {
                value: hit_dps + ailment_dps + dot_total + impale_dps,
                breakdown: [
                    ("Hits", hit_dps),
                    ("Bleed", stats.get("BleedDPS").map_or(0., |s| s.value)),
                    ("Poison", stats.get("PoisonDPS").map_or(0., |s| s.value)),
                    ("Ignite", stats.get("IgniteDPS").map_or(0., |s| s.value)),
                    ("Impale", impale_dps),
                    (if stats.contains_key("CorruptingBloodDPS") { "Corrupting Blood" } else { "Skill DoT" }, dot_total),
                ]
                .into_iter()
                .filter(|(_, v)| *v > 0.)
                .map(|(k, v)| Contribution {
                    source: k.into(),
                    mod_type: "BASE".into(),
                    value: v,
                })
                .collect(),
            },
        );
    }
    if let Some(mut u) = db.used.take() {
        u.scan(&db.mods[start..], false);
        u.skills.insert(active.name.clone());
        u.skill_types.extend(types.iter().cloned());
        u.flags.extend(base_flags.iter().cloned());
        u.flags.extend(flags_set.iter().cloned());
        u.skill_data.extend(skill_data.keys().cloned());
        db.used = Some(u);
    }
    db.truncate_mods(start);
    db.skill = None;

    Ok(SkillOut {
        group,
        // Nome do efeito, como o PoB ("Load Ice Shards" = a munição da gem
        // Ice Shards); as embutidas/variantes ficam com o nome da linha.
        name: d
            .get("name")
            .and_then(|n| n.as_str())
            .filter(|n| !active.granted && n.starts_with("Load ") && active.name != *n)
            .map_or_else(|| active.name.clone(), String::from),
        level: active.level,
        quality: active.quality,
        source: active.source.clone(),
        kind: if attack {
            "attack"
        } else if spell {
            "spell"
        } else {
            "other"
        }
        .into(),
        types,
        icon: d.get("icon").and_then(|i| i.as_str()).filter(|s| !s.is_empty()).map(String::from),
        description: d.get("description").and_then(|i| i.as_str()).filter(|s| !s.is_empty()).map(String::from),
        stat_lines: gem_lines(game_db, game, id, part.set as i64 + 1, active.level),
        supports: supports_out,
        hand: hand.map(|h| {
            if h.hand == 1 {
                "MainHand".into()
            } else {
                "OffHand".into()
            }
        }),
        damage,
        stats,
        notes,
        part: part.label.clone(),
        parent: String::new(),
        wrong_set,
        weapon_set: None,
        bound_set: active.slot.as_deref().and_then(|sl| {
            (sl.starts_with("Weapon") || sl.starts_with("Offhand")).then(|| if sl.ends_with('2') { 2 } else { 1 })
        }),
    })
}

// Ordem de conversão do PoB (dmgTypeList).
// CalcOffence.lua (`env.mode_effective`): multiplicador do dano dum tipo
// contra o inimigo — resistência (ou redução física da armour, que depende
// do tamanho do golpe), penetração e "damage taken". Devolve (mult, resist
// efetiva usada).
pub struct HitFlags {
    pub projectile: bool,
    pub attack: bool,
    pub trap_mine: bool,
}

// CalcOffence (ailments em `mode_effective`): resistência do tipo (sem
// armadura — `calcResistForType`) × DamageTaken/DamageTakenOverTime do
// inimigo. Devolve (multiplicador, resistência).
fn dot_eff_mult(db: &ModDb, c: &Constants, t: &str) -> (f64, f64) {
    let Some(enemy) = db.enemy.as_deref() else {
        return (1., 0.);
    };
    let misc = |k: &str| c.k("misc", k);
    let ele = matches!(t, "Fire" | "Cold" | "Lightning");
    let rn = format!("{t}Resist");
    let names: Vec<&str> = if ele { vec![&rn, "ElementalResist"] } else { vec![&rn] };
    let enemy_max = misc("EnemyMaxResist");
    let max = if enemy.flag("DoNotChangeMaxResFromConfig", GLOBAL) {
        enemy_max
    } else {
        let input = c.config_num.get(&format!("enemy{t}Resist")).copied().unwrap_or(enemy_max);
        input.max(enemy_max).min(misc("MaxResistCap"))
    };
    let r = enemy.override_c(&rn, GLOBAL).unwrap_or_else(|| {
        let m = (1. + enemy.sum_c("INC", &names, GLOBAL) / 100.) * enemy.more_c(&names, GLOBAL);
        enemy.sum_c("BASE", &names, GLOBAL) * m.max(0.)
    });
    let resist = r.min(max).max(misc("ResistFloor"));
    let (dt, dto) = (format!("{t}DamageTaken"), format!("{t}DamageTakenOverTime"));
    let mut taken: Vec<&str> = vec!["DamageTaken", "DamageTakenOverTime", &dt, &dto];
    if ele {
        taken.push("ElementalDamageTaken");
    }
    let mult = (1. - resist / 100.) * (1. + enemy.sum_c("INC", &taken, GLOBAL) / 100.) * enemy.more_c(&taken, GLOBAL);
    (mult, resist)
}

fn eff_mult(db: &ModDb, c: &Constants, t: &str, hit: f64, cfg: Cfg, f: &HitFlags) -> (f64, f64) {
    let Some(enemy) = db.enemy.as_deref() else {
        return (1., 0.);
    };
    let misc = |k: &str| c.k("misc", k);
    let ele = matches!(t, "Fire" | "Cold" | "Lightning");
    let dt = format!("{t}DamageTaken");
    let mut taken_inc = enemy.sum_c("INC", &["DamageTaken", &dt], GLOBAL);
    let taken_more = enemy.more_c(&["DamageTaken", &dt], GLOBAL);
    let (mut pen, mut min_pen) = (0., 0.);
    let resist = if t == "Physical" {
        let armour = enemy.override_c("Armour", GLOBAL).unwrap_or_else(|| {
            let (b, i, m) = (enemy.sum_c("BASE", &["Armour"], GLOBAL), enemy.sum_c("INC", &["Armour"], GLOBAL), enemy.more_c(&["Armour"], GLOBAL));
            (b * (1. + i / 100.) * m).max(0.)
        });
        let ignore_chance = (db.sum_c("BASE", &["ChanceToIgnoreEnemyArmour"], cfg) / 100.).min(1.);
        let armour = if db.flag("IgnoreEnemyArmour", cfg) { 0. } else { armour };
        let ratio = misc("ArmourRatio");
        let raw = hit * db.more_c(&["CalcArmourAsThoughDealing"], cfg);
        let red = if armour == 0. && raw == 0. { 0. } else { armour / (armour + raw * ratio) * 100. };
        let ignore_dr = db.sum_c("BASE", &["ChanceToIgnoreEnemyPhysicalDamageReduction"], cfg).min(100.);
        if db.flag("IgnoreEnemyPhysicalDamageReduction", cfg) || ignore_dr >= 100. {
            0.
        } else {
            let r = (enemy.sum_c("BASE", &["PhysicalDamageReduction"], GLOBAL)
                + db.sum_c("BASE", &["EnemyPhysicalDamageReduction"], cfg)
                + red * (1. - ignore_chance))
                .clamp(-misc("NegArmourDmgBonusCap"), misc("EnemyPhysicalDamageReductionCap"));
            if r > 0. {
                r * (1. - (db.sum_c("BASE", &["PartialIgnoreEnemyPhysicalDamageReduction"], GLOBAL) + ignore_dr) / 100.)
            } else {
                r
            }
        }
    } else {
        let rn = format!("{t}Resist");
        let names: Vec<&str> = if ele { vec![&rn, "ElementalResist"] } else { vec![&rn] };
        let enemy_max = misc("EnemyMaxResist");
        let max = if enemy.flag("DoNotChangeMaxResFromConfig", GLOBAL) {
            enemy_max
        } else {
            let input = c.config_num.get(&format!("enemy{t}Resist")).copied().unwrap_or(enemy_max);
            input.max(enemy_max).min(misc("MaxResistCap"))
        };
        let enemy_res = |t: &str| {
            let rn = format!("{t}Resist");
            let e = matches!(t, "Fire" | "Cold" | "Lightning");
            let names: Vec<&str> = if e { vec![&rn, "ElementalResist"] } else { vec![&rn] };
            enemy.override_c(&rn, GLOBAL).unwrap_or_else(|| {
                let m = (1. + enemy.sum_c("INC", &names, GLOBAL) / 100.) * enemy.more_c(&names, GLOBAL);
                enemy.sum_c("BASE", &names, GLOBAL) * m.max(0.)
            })
        };
        let mut r = enemy_res(t);
        // CalcOffence: "Chaos Damage with Hits is Resisted by highest
        // Resistance instead" (flag genérica, ex. Hexblast of Contradiction).
        if t == "Chaos" && db.flag("ChaosDamageUsesHighestResistance", cfg) {
            for o in ["Fire", "Cold", "Lightning"] {
                r = r.max(enemy_res(o));
            }
        }
        let _ = &names;
        if ele {
            pen = db.sum_c("BASE", &[&format!("{t}Penetration"), "ElementalPenetration"], cfg);
            min_pen = db.sum_c("BASE", &[&format!("{t}PenetrationMinimum"), "ElementalPenetrationMinimum"], cfg);
            taken_inc += enemy.sum_c("INC", &["ElementalDamageTaken"], GLOBAL);
        } else {
            pen = db.sum_c("BASE", &["ChaosPenetration"], cfg);
        }
        r.min(max).max(misc("ResistFloor"))
    };
    if f.projectile {
        taken_inc += enemy.sum_c("INC", &["ProjectileDamageTaken"], GLOBAL);
        if f.attack {
            taken_inc += enemy.sum_c("INC", &["ProjectileAttackDamageTaken"], GLOBAL);
        }
    }
    if f.trap_mine {
        taken_inc += enemy.sum_c("INC", &["TrapMineDamageTaken"], GLOBAL);
    }
    let mut mult = (1. + taken_inc / 100.) * taken_more;
    let ignored = db.flag(&format!("Ignore{t}Resistance"), cfg)
        || (ele && db.flag("IgnoreElementalResistances", cfg))
        || enemy.flag(&format!("SelfIgnore{t}Resistance"), GLOBAL);
    let cannot_pen = ele && db.flag("CannotElePenIgnore", cfg);
    let mut eff = resist;
    if cannot_pen || !ignored {
        // CalcOffence `calcHitResist`.
        let hit_res = |r: f64| {
            if cannot_pen {
                r
            } else if ele && db.flag("IgnoreNonNegativeEleRes", cfg) && r >= 0. {
                0.
            } else if r > min_pen {
                (r - pen).max(min_pen)
            } else {
                r
            }
        };
        // Rakiata's Flow: chance de tratar a resistência como invertida.
        let invert = if ele { db.sum_c("CHANCE", &["HitsInvertEleResChance"], cfg).clamp(0., 1.) } else { 0. };
        eff = if invert > 0. { hit_res(resist) * (1. - invert) + hit_res(-resist) * invert } else { hit_res(resist) };
        mult *= 1. - eff / 100.;
    }
    (mult, eff)
}

const ORDER: [&str; 5] = ["Physical", "Lightning", "Cold", "Fire", "Chaos"];
const UI_ORDER: [&str; 5] = ["Physical", "Fire", "Cold", "Lightning", "Chaos"];

fn type_kf(t: &str) -> i64 {
    match t {
        "Physical" => kf::PHYSICAL,
        "Fire" => kf::FIRE,
        "Cold" => kf::COLD,
        "Lightning" => kf::LIGHTNING,
        _ => kf::CHAOS,
    }
}

fn round2(v: f64) -> f64 {
    (v * 100.).round() / 100.
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn set(t: &[&str]) -> HashSet<String> {
        t.iter().map(|x| x.to_string()).collect()
    }
    fn list(t: &[&str]) -> Vec<String> {
        t.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn skill_data_respeita_skill_part() {
        // Blade Flurry: skill("stackMultiplier", 2, { type = "SkillPart", skillPart = 2 }).
        let t = vec![json!({"type": "SkillPart", "skillPart": 2})];
        assert!(!skill_part_ok(&t, 1));
        assert!(skill_part_ok(&t, 2));
        let l = vec![json!({"type": "SkillPart", "skillPartList": [1, 3], "neg": true})];
        assert!(!skill_part_ok(&l, 3));
        assert!(skill_part_ok(&l, 2));
        assert!(skill_part_ok(&[], 1));
    }

    #[test]
    fn type_expressions() {
        // Lista simples = algum destes.
        assert!(type_expr_match(&list(&["Area", "Projectile"]), &set(&["Projectile"]), None));
        assert!(!type_expr_match(&list(&["Area"]), &set(&["Melee"]), None));
        // Culmination: require Attack AND Melee.
        let req = list(&["Attack", "Melee", "AND"]);
        assert!(type_expr_match(&req, &set(&["Attack", "Melee"]), None));
        assert!(!type_expr_match(&req, &set(&["Attack"]), None));
        // Culmination exclude: HasUsageCondition AND NOT SupportedByComboMastery.
        let exc = list(&["HasUsageCondition", "SupportedByComboMastery", "NOT", "AND"]);
        assert!(type_expr_match(&exc, &set(&["HasUsageCondition"]), None));
        assert!(!type_expr_match(&exc, &set(&["HasUsageCondition", "SupportedByComboMastery"]), None));
        assert!(!type_expr_match(&exc, &set(&["SupportedByComboMastery"]), None));
    }

    fn row(name: &str, def: JsonValue) -> SupportRow {
        SupportRow {
            gem: GemRow {
                group: 0,
                slot: None,
                name: name.into(),
                id: Some(name.into()),
                support: true,
                level: 1,
                quality: 0,
                source: None,
                host: None,
                item: None,
                raw_level: None,
                granted: false,
                from_support: None,
                level_bonus: vec![],
                quality_bonus: vec![],
                gem: None,
                explode: None,
            },
            def: Some(def.into()),
        }
    }

    // Ordem do grupo ao contrário de propósito: Charge Profusion precisa
    // de GeneratesCharges (Ailith's), que precisa de ComboStacking
    // (Culmination) — o ciclo tem de os apanhar na mesma.
    #[test]
    fn add_skill_types_chain() {
        let skill = json!({ "skillTypes": ["Attack", "Melee", "Area"] });
        let sups = vec![
            row("Charge Profusion", json!({ "requireSkillTypes": ["GeneratesCharges"] })),
            row("Ailith's Chimes", json!({ "requireSkillTypes": ["ComboStacking"], "addSkillTypes": ["GeneratesCharges"] })),
            row("Culmination", json!({
                "requireSkillTypes": ["Attack", "Melee", "AND"],
                "addSkillTypes": ["ComboStacking", "SupportedByComboMastery", "HasUsageCondition"],
                "excludeSkillTypes": ["HasUsageCondition", "SupportedByComboMastery", "NOT", "AND"],
            })),
            row("Projectile only", json!({ "requireSkillTypes": ["Projectile"] })),
        ];
        let (types, applies) = support_compat(&skill, &sups);
        assert_eq!(applies, vec![Fit::Player, Fit::Player, Fit::Player, Fit::No]);
        assert!(types.contains(&"GeneratesCharges".to_string()));
    }

    // Summon Wolf: o jogador não ataca, o lobo sim (`minionSkillTypes`).
    #[test]
    fn minion_types_fit() {
        let skill = json!({ "skillTypes": ["CreatesMinion", "Minion"], "minionSkillTypes": ["Attack", "Melee"] });
        let sups = vec![
            row("Brittle Armour", json!({ "requireSkillTypes": ["Attack", "Damage"] })),
            row("Ignores minion", json!({ "requireSkillTypes": ["Attack"], "ignoreMinionTypes": true })),
            row("Minion", json!({ "requireSkillTypes": ["Minion"] })),
            row("Excl. melee", json!({ "excludeSkillTypes": ["Melee"] })),
        ];
        let (_, applies) = support_compat(&skill, &sups);
        assert_eq!(applies, vec![Fit::Minion, Fit::No, Fit::Player, Fit::Player]);
    }

    // Resistência 50 − 10 de penetração = ×0,6; físico com 1000 de armour
    // contra um golpe de 1000 (rácio 10 do PoE2) = 1000/11000 ≈ 9,09%.
    #[test]
    fn effective_multiplier() {
        let c = super::super::test_constants(
            "poe2",
            &[("ArmourRatio", 10.), ("EnemyMaxResist", 75.), ("MaxResistCap", 90.), ("ResistFloor", -200.), ("NegArmourDmgBonusCap", 100.), ("EnemyPhysicalDamageReductionCap", 75.)],
        );
        let mut db = ModDb::default();
        let mut enemy = ModDb::default();
        enemy.add("FireResist", "BASE", 50., "Config");
        enemy.add("Armour", "BASE", 1000., "Config");
        db.enemy = Some(Box::new(enemy));
        db.add("FirePenetration", "BASE", 10., "Item");
        let f = HitFlags { projectile: false, attack: true, trap_mine: false };
        let (m, r) = eff_mult(&db, &c, "Fire", 100., GLOBAL, &f);
        assert!((m - 0.6).abs() < 1e-9 && (r - 40.).abs() < 1e-9);
        let (m, _) = eff_mult(&db, &c, "Physical", 1000., GLOBAL, &f);
        assert!((m - (1. - 1000. / 11000.)).abs() < 1e-9);
    }

    #[test]
    fn levels_snap_and_step_only_through_stored_levels() {
        let lv = [5, 20];
        assert_eq!(snap_level(&lv, 1), 5);
        assert_eq!(snap_level(&lv, 7), 5);
        assert_eq!(snap_level(&lv, 20), 20);
        assert_eq!(snap_level(&lv, 25), 20);
        assert_eq!(step_level(&lv, 5, true), 20);
        assert_eq!(step_level(&lv, 20, true), 20);
        assert_eq!(step_level(&lv, 20, false), 5);
        assert_eq!(step_level(&lv, 5, false), 5);
        assert_eq!(step_level(&lv, 7, false), 5);
        // Sem níveis guardados: de 1 em 1.
        assert_eq!(snap_level(&[], 7), 7);
        assert_eq!(step_level(&[], 7, true), 8);
        assert_eq!(step_level(&[], 1, false), 1);
    }

    #[test]
    fn rows_and_lines_use_nearest_stored_level() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE TABLE gem_levels (game TEXT, granted_effect_id TEXT, level INTEGER, level_requirement INTEGER, crit_chance REAL);
             CREATE TABLE gem_level_lines (game TEXT, granted_effect_id TEXT, stat_set INTEGER, level INTEGER, lines TEXT);
             INSERT INTO gem_levels VALUES ('poe2','StoredLv',5,11,NULL), ('poe2','StoredLv',20,60,NULL);
             INSERT INTO gem_level_lines VALUES ('poe2','StoredLv',1,5,'[\"five\"]'), ('poe2','StoredLv',1,20,'[\"twenty\"]');",
        )
        .unwrap();
        assert_eq!(*stored_levels(&db, "poe2", "StoredLv"), vec![5, 20]);
        assert_eq!(gem_lines_db(&db, "poe2", "StoredLv", 1, 3), vec!["five".to_string()]);
        assert_eq!(gem_lines_db(&db, "poe2", "StoredLv", 1, 12), vec!["five".to_string()]);
        assert_eq!(gem_lines_db(&db, "poe2", "StoredLv", 1, 21), vec!["twenty".to_string()]);
    }
}
