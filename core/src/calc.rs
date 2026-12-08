// Calculator (passo 3 dos "dados ligados", início 2026-10-20): stats da
// personagem como a tab Calcs do PoB / o painel de personagem do jogo.
//
// Só lê tabelas — nunca texto:
//   - BD do ExilePanel: `character_mod_lines` (template + números de cada
//     linha, já ligadas no import, ver account/character_link.rs),
//     `character_items` (defesas finais de cada item), `character_passives`
//     (weapon set);
//   - BD de jogo (Admin → pacote): `stat_line_effects` por `game + template`
//     (o que o ModParser do PoB faz com a linha) e `passive_classes` /
//     `passive_ascendancies` (atributos base da classe).
//
// Atributos, vida/mana/ES/spirit, armour/evasion, block, resistências,
// regeneração/recarga e um ataque base por arma (sem skill) + resumo de
// feitiços. Efeitos com flags de skill (ModFlag/KeywordFlag ≠ 0) entram no
// ModDb e só contam onde o contexto bate (como o `cfg` do PoB); os que não
// bateram em nenhum contexto, os com condições (tags que não sejam `Global`)
// e as linhas `partial`/`unsupported` são listados em `ignored` — nada é
// silencioso. Ainda sem skills/gems, conversões, "gain as extra", charges.
//
// Fórmulas = as do PoB (Modules/CalcSetup.lua, CalcPerform.lua,
// CalcDefence.lua): total = BASE × (1 + ΣINC/100) × Π(1 + MORE/100).
use rusqlite::{Connection, OptionalExtension};
use serde::Serialize;
use serde_json::Value as JsonValue;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};

#[path = "calc_skills.rs"]
pub mod skills;
#[path = "calc_mods.rs"]
mod mods;
#[path = "calc_config.rs"]
pub mod config;
#[path = "calc_ehp.rs"]
mod ehp;
#[path = "calc_charms.rs"]
pub mod charms;
use mods::{Cfg, ModDb, GLOBAL};

/// `query_row` com o statement em cache da ligação (`prepare_cached`). O
/// `Connection::query_row` do rusqlite recompila o SQL em cada chamada — o
/// samply (perf/2026-11-10_analise.md) mostrou ~4 s de parse/prepare num
/// punhado de hovers. Mesma assinatura/semântica.
pub(crate) trait QueryRowCached {
    fn query_row_c<T, P, F>(&self, sql: &str, params: P, f: F) -> rusqlite::Result<T>
    where
        P: rusqlite::Params,
        F: FnOnce(&rusqlite::Row<'_>) -> rusqlite::Result<T>;
}
impl QueryRowCached for Connection {
    fn query_row_c<T, P, F>(&self, sql: &str, params: P, f: F) -> rusqlite::Result<T>
    where
        P: rusqlite::Params,
        F: FnOnce(&rusqlite::Row<'_>) -> rusqlite::Result<T>,
    {
        self.prepare_cached(sql)?.query_row(params, f)
    }
}

/// Linhas extra (em memória) a juntar à modlist — o "addNodes" do node power
/// sem escrever na BD (antes inseria linhas `test` em `character_mod_lines`
/// dentro de um SAVEPOINT: escrita + lock por cada hover).
#[derive(Default, Clone)]
pub struct Extra {
    /// Nós a considerar alocados (keystones).
    pub nodes: Vec<i64>,
    /// (owner_type, owner_id, kind, text, template, values) — mesmo formato
    /// das linhas de `character_mod_lines`.
    pub rows: Vec<(String, String, String, String, String, String)>,
    /// Slot (lado PoB: "Ring"/"Ring2"/"Amulet"/…) do item sintético
    /// "pricecheck". Dá-lhe o `bonus_slot`/`bonus` certo pra que o
    /// multiplicador "increased bonuses gained from Equipped Rings/Amulet"
    /// se aplique igual ao item que substitui — senão a remoção tira o valor
    /// JÁ escalado e a adição só põe o valor base (delta falso, sempre perda).
    pub item_slot: Option<String>,
}

// Constantes de jogo, todas da game DB (tabela `game_constants`): as do PoB
// (`misc`, `gameConstants`, `characterConstants`, tabelas de monstros) e a
// linha `exilepanelConstants` (valores que o PoB só tem em código Lua —
// CalcSetup/CalcPerform —, editada à mão no Admin). Nada de valores de jogo
// no código: o que faltar fica registado (`missing`) e vira nota no
// resultado, com 0 no lugar.
#[derive(Clone)]
pub struct Constants {
    life_base: f64,
    mana_regen_pct: f64,
    es_recharge_pct: f64,
    es_recharge_delay: f64,
    crit_multi_base: f64,
    // characterConstants "critical_ailment_dot_multiplier_+" (PoE1 50): DoT
    // multi base dos ailments de críticos (CalcSetup).
    pub crit_ailment_dot_multi: f64,
    accuracy_per_level: f64,
    accuracy_per_dex: f64,
    block_max: f64,
    // Desarmado: (APS, crit %, físico min, máx) — Data.lua `unarmedWeaponData`.
    unarmed: (f64, f64, f64, f64),
    flags: &'static Flags,
    life_per_level: f64,
    mana_base: f64,
    mana_per_level: f64,
    evasion_base: f64,
    max_res: f64,
    res_penalty: f64,
    chaos_penalty: f64,
    // Inimigo (Misc.lua `monsterEvasionTable`, Data.lua `data.misc`).
    pub monster_evasion: Vec<f64>,
    // `monsterAccuracyTable` (accuracy do inimigo por nível) — evasão/deflect no EHP.
    pub monster_accuracy: Vec<f64>,
    pub monster_ailment_threshold: Vec<f64>,
    // `monsterLifeTable` (vida base por nível) — explosão de cadáveres
    // (Detonate Dead) e "enemies explode on kill".
    pub monster_life: Vec<f64>,
    // `data.misc` e `gameConstants` do PoB (números), e os ModFlag /
    // KeywordFlag ("ModFlag:Dot") da tabela `pob_flags`.
    pub misc: HashMap<String, f64>,
    pub game_k: HashMap<String, f64>,
    // `characterConstants` do PoB (números).
    pub char_k: HashMap<String, f64>,
    // `exilepanelConstants` (JSON por chave: números e listas de mods).
    pub ep: HashMap<String, JsonValue>,
    pub pob_flags: HashMap<String, i64>,
    pub max_enemy_level: f64,
    pub tick_rate: f64,
    // Nível do inimigo: o da personagem até MaxEnemyLevel (CalcSetup.lua).
    pub enemy_level: f64,
    // Constantes que vieram do Admin (pras notas: "BD antiga").
    pub from_admin: bool,
    // Números postos na Configuração (o `configInput` do PoB).
    pub config_num: HashMap<String, f64>,
    // Configuração "physMode" (dano de elemento aleatório): AVERAGE | FIRE | COLD | LIGHTNING.
    pub phys_mode: String,
    // Data/Misc.lua `hollowPalmAddedPhys`: (mín, máx) por nível da gem.
    pub hollow_palm: Vec<(f64, f64)>,
    // Valores de jogo pedidos e que a game DB não tem ("tabela.chave").
    missing: std::cell::RefCell<std::collections::BTreeSet<String>>,
}

static EMPTY_K: OnceLock<HashMap<String, f64>> = OnceLock::new();

impl Constants {
    /// Valor de jogo da game DB: `table` (`misc` | `gameConstants` |
    /// `characterConstants` | `exilepanelConstants`) e, se o PoB não o tiver,
    /// a linha manual `exilepanelConstants` com a mesma chave.
    pub fn opt(&self, table: &str, key: &str) -> Option<f64> {
        let m = match table {
            "misc" => &self.misc,
            "gameConstants" => &self.game_k,
            "characterConstants" => &self.char_k,
            _ => EMPTY_K.get_or_init(HashMap::new),
        };
        m.get(key).copied().or_else(|| self.ep.get(key).and_then(|v| v.as_f64()))
    }

    /// Como `opt`, mas um valor em falta fica registado (nota no resultado) e
    /// vale 0 — nunca um valor inventado.
    pub fn k(&self, table: &str, key: &str) -> f64 {
        self.opt(table, key).unwrap_or_else(|| {
            self.note_missing(&format!("{table}.{key}"));
            0.
        })
    }

    /// Valor JSON (listas de mods) da linha `exilepanelConstants`.
    pub fn ep_json(&self, key: &str) -> Option<&JsonValue> {
        let v = self.ep.get(key);
        if v.is_none() {
            self.note_missing(&format!("exilepanelConstants.{key}"));
        }
        v
    }

    pub fn note_missing(&self, what: &str) {
        self.missing.borrow_mut().insert(what.to_string());
    }

    /// Nota com os valores de jogo em falta (vazio = nenhum).
    pub fn missing_note(&self) -> Option<String> {
        let m = self.missing.borrow();
        (!m.is_empty()).then(|| {
            format!(
                "The game DB is missing: {} — in the Admin, import the Gems levels and skills again (or add them as manual edits).",
                m.iter().cloned().collect::<Vec<_>>().join(", ")
            )
        })
    }
}

/// Testes: constantes com só os valores `misc` dados (fixture, sem BD).
#[cfg(test)]
pub(crate) fn test_constants(game: &str, misc: &[(&str, f64)]) -> Constants {
    let mut c = constants(game);
    c.misc = misc.iter().map(|(k, v)| (k.to_string(), *v)).collect();
    c
}

/// Constantes vazias do jogo (só o formato dos ModFlags, que é do PoB e não
/// valor de jogo); os valores vêm de `with_game_data`.
pub(crate) fn constants(game: &str) -> Constants {
    Constants {
        life_base: 0.,
        mana_regen_pct: 0.,
        es_recharge_pct: 0.,
        es_recharge_delay: 0.,
        crit_multi_base: 0.,
        crit_ailment_dot_multi: 0.,
        accuracy_per_level: 0.,
        accuracy_per_dex: 0.,
        block_max: 0.,
        unarmed: (0., 0., 0., 0.),
        flags: if game == "poe2" { &POE2_FLAGS } else { &POE1_FLAGS },
        life_per_level: 0.,
        mana_base: 0.,
        mana_per_level: 0.,
        evasion_base: 0.,
        max_res: 0.,
        res_penalty: 0.,
        chaos_penalty: 0.,
        monster_evasion: vec![],
        monster_accuracy: vec![],
        monster_ailment_threshold: vec![],
        monster_life: vec![],
        misc: HashMap::new(),
        game_k: HashMap::new(),
        char_k: HashMap::new(),
        ep: HashMap::new(),
        pob_flags: HashMap::new(),
        max_enemy_level: 0.,
        tick_rate: 0.,
        from_admin: false,
        enemy_level: 1.,
        config_num: HashMap::new(),
        phys_mode: "AVERAGE".into(),
        hollow_palm: vec![],
        missing: Default::default(),
    }
}

// Sobrepõe as constantes com as do Admin (`game_constants`, exportadas do
// PoB): characterConstants, data.misc e a tabela de evasion dos monstros.
// Constantes do Admin por jogo — estáticas, relidas a cada cálculo (~3 s de
// SQL no samply). Cache limpa com `clear_effects_cache`.
static CONSTANTS_CACHE: OnceLock<Mutex<HashMap<String, Constants>>> = OnceLock::new();

// Nome de cada nó (todas as versões da árvore) — estático, milhares de linhas
// relidas em cada cálculo. Cache por jogo.
static NODE_NAMES: OnceLock<Mutex<HashMap<String, Arc<HashMap<i64, String>>>>> = OnceLock::new();

fn node_names_cached(game_db: &Connection, game: &str) -> Result<Arc<HashMap<i64, String>>, String> {
    let cache = NODE_NAMES.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(m) = cache.lock().unwrap().get(game) {
        return Ok(m.clone());
    }
    let m: HashMap<i64, String> = {
        let mut st = game_db
            .prepare_cached("SELECT node_id, name FROM passive_nodes WHERE game = ?1")
            .map_err(|e| e.to_string())?;
        let r = st
            .query_map([game], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(|e| e.to_string())?;
        r.filter_map(Result::ok).collect()
    };
    let m = Arc::new(m);
    cache.lock().unwrap().insert(game.to_string(), m.clone());
    Ok(m)
}

// Estáticos pequenos do Admin usados em cada cálculo (por item / por jogo).
static SKILL_TYPE_NAMES: skills::Cache<String, HashMap<i64, String>> = OnceLock::new();
static BASE_INFO: skills::Cache<(String, String), (Option<String>, Option<f64>)> = OnceLock::new();

/// (item_type, charm_limit) da base.
fn base_info(game_db: &Connection, game: &str, base: &str) -> (Option<String>, Option<f64>) {
    skills::cached(&BASE_INFO, (game.to_string(), base.to_string()), || {
        game_db
            .query_row_c("SELECT item_type, charm_limit FROM base_items WHERE game = ?1 AND name = ?2", (game, base), |r| {
                Ok((r.get::<_, Option<String>>(0)?, r.get::<_, Option<f64>>(1)?))
            })
            .unwrap_or((None, None))
    })
}

fn with_game_data_cached(game_db: &Connection, game: &str) -> Constants {
    let cache = CONSTANTS_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(c) = cache.lock().unwrap().get(game) {
        return c.clone();
    }
    let c = with_game_data(constants(game), game_db, game);
    cache.lock().unwrap().insert(game.to_string(), c.clone());
    c
}

fn with_game_data(mut c: Constants, game_db: &Connection, game: &str) -> Constants {
    let get = |name: &str| -> Option<JsonValue> {
        game_db
            .query_row_c(
                "SELECT data FROM game_constants WHERE game = ?1 AND name = ?2",
                (game, name),
                |r| r.get::<_, String>(0),
            )
            .ok()
            .and_then(|d| serde_json::from_str(&d).ok())
    };
    let nums = |v: &JsonValue| -> HashMap<String, f64> {
        v.as_object()
            .map(|o| o.iter().filter_map(|(k, x)| Some((k.clone(), x.as_f64()?))).collect())
            .unwrap_or_default()
    };
    if let Some(cc) = get("characterConstants") {
        c.from_admin = true;
        c.char_k = nums(&cc);
    }
    if let Some(m) = get("misc") {
        c.misc = nums(&m);
    }
    if let Some(g) = get("gameConstants") {
        c.game_k = nums(&g);
    }
    if let Some(JsonValue::Object(o)) = get("exilepanelConstants") {
        c.ep = o.into_iter().collect();
    }
    if let Some(JsonValue::Array(t)) = get("hollowPalmAddedPhys") {
        c.hollow_palm = t.iter().map(|r| (r[0].as_f64().unwrap_or(0.), r[1].as_f64().unwrap_or(0.))).collect();
    }
    if let Some(JsonValue::Array(t)) = get("monsterAilmentThresholdTable") {
        c.monster_ailment_threshold = t.iter().filter_map(|v| v.as_f64()).collect();
    }
    if let Some(JsonValue::Array(t)) = get("monsterLifeTable") {
        c.monster_life = t.iter().filter_map(|v| v.as_f64()).collect();
    }
    if let Ok(mut st) = game_db.prepare_cached("SELECT kind, name, value FROM pob_flags WHERE game = ?1") {
        if let Ok(rows) = st.query_map([game], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?))) {
            c.pob_flags = rows.flatten().map(|(k, n, v)| (format!("{k}:{n}"), v)).collect();
        }
    }
    if let Some(JsonValue::Array(t)) = get("monsterEvasionTable") {
        c.monster_evasion = t.iter().filter_map(|v| v.as_f64()).collect();
    }
    if let Some(JsonValue::Array(t)) = get("monsterAccuracyTable") {
        c.monster_accuracy = t.iter().filter_map(|v| v.as_f64()).collect();
    }
    // Campos do personagem: do PoB quando existe (characterConstants/misc),
    // senão da linha manual exilepanelConstants (CalcSetup.lua do PoB).
    let ch = "characterConstants";
    let ep = "exilepanelConstants";
    c.life_base = c.k(ep, "life_base");
    c.life_per_level = c.k(ch, "life_per_level");
    c.mana_base = c.k(ep, "mana_base");
    c.mana_per_level = c.k(ch, "mana_per_level");
    c.evasion_base = c.k(ch, "base_evasion_rating");
    c.max_res = c.k(ch, "base_maximum_all_resistances_%");
    c.res_penalty = c.k(ep, "resistance_penalty");
    c.chaos_penalty = c.k(ep, "chaos_resistance_penalty");
    c.mana_regen_pct = c
        .opt(ch, "character_inherent_mana_regeneration_rate_per_minute_%")
        .unwrap_or_else(|| c.k(ch, "mana_regeneration_rate_per_minute_%"))
        / 60.;
    c.es_recharge_pct = c.k(ch, "energy_shield_recharge_rate_per_minute_%") / 60.;
    c.es_recharge_delay = c.k("misc", "EnergyShieldRechargeDelay");
    c.crit_multi_base = c
        .opt(ch, "base_critical_hit_damage_bonus")
        .unwrap_or_else(|| c.k(ch, "base_critical_strike_multiplier") - 100.);
    c.crit_ailment_dot_multi = c.k(ch, "critical_ailment_dot_multiplier_+");
    c.accuracy_per_level = c.k(ch, "accuracy_rating_per_level");
    c.accuracy_per_dex = c.k("misc", "AccuracyPerDexBase");
    c.block_max = c
        .opt(ch, "object_inherent_base_maximum_block_%_from_ot")
        .unwrap_or_else(|| c.k(ch, "maximum_block_%"));
    c.unarmed = (
        c.k(ep, "unarmed_attack_rate"),
        c.k(ch, "unarmed_base_critical_strike_chance") / 100.,
        c.k(ep, "unarmed_physical_min"),
        c.k(ep, "unarmed_physical_max"),
    );
    c.max_enemy_level = c.k("misc", "MaxEnemyLevel");
    c.tick_rate = c.k("misc", "ServerTickRate");
    c
}

// ModFlag (Data/Global.lua): iguais nos dois jogos até ao Fishing; as
// classes de arma (melee/ranged/1H/2H) mudaram de bits no PoB2.
struct Flags {
    weapon_melee: i64,
    weapon_ranged: i64,
    weapon_1h: i64,
    weapon_2h: i64,
}
static POE1_FLAGS: Flags = Flags {
    weapon_melee: 0x0400_0000,
    weapon_ranged: 0x0800_0000,
    weapon_1h: 0x1000_0000,
    weapon_2h: 0x2000_0000,
};
static POE2_FLAGS: Flags = Flags {
    weapon_melee: 0x1_0000_0000,
    weapon_ranged: 0x2_0000_0000,
    weapon_1h: 0x4_0000_0000,
    weapon_2h: 0x8_0000_0000,
};
mod mf {
    pub const ATTACK: i64 = 0x1;
    pub const SPELL: i64 = 0x2;
    pub const HIT: i64 = 0x4;
    pub const CAST: i64 = 0x10;
    pub const MELEE: i64 = 0x100;
    pub const WEAPON: i64 = 0x2000;
    pub const UNARMED: i64 = 0x0100_0000;
}
mod kf {
    pub const PHYSICAL: i64 = 0x10;
    pub const FIRE: i64 = 0x20;
    pub const COLD: i64 = 0x40;
    pub const LIGHTNING: i64 = 0x80;
    pub const CHAOS: i64 = 0x100;
    pub const ATTACK: i64 = 0x1_0000;
    pub const SPELL: i64 = 0x2_0000;
    pub const HIT: i64 = 0x4_0000;
}

// Tipo de arma → (bit ModFlag, uma mão, melee) — Data.lua `weaponTypeInfo`.
// `kind` = `item_type` da base no Admin (+ sub_type Warstaff/Thrusting).
fn weapon_type(_game: &str, kind: &str) -> Option<(i64, bool, bool)> {
    Some(match kind {
        "Bow" => (0x2_0000, false, false),
        "Crossbow" => (0x400_0000, false, false),
        "Claw" => (0x4_0000, true, true),
        "Dagger" => (0x8_0000, true, true),
        "Spear" => (0x1000_0000, true, true),
        "Flail" => (0x800_0000, true, true),
        "Staff" => (0x20_0000, false, true),
        // PoB2: a Quarterstaff é `type = "Staff"` (subType Warstaff), flag Staff.
        "Warstaff" => (0x20_0000, false, true),
        "Wand" => (0x80_0000, true, false),
        "Sceptre" => (0x10_0000, true, true),
        "One Hand Axe" | "One Handed Axe" => (0x1_0000, true, true),
        "One Hand Mace" | "One Handed Mace" => (0x10_0000, true, true),
        "One Hand Sword" | "One Handed Sword" => (0x40_0000, true, true),
        "Two Hand Axe" | "Two Handed Axe" => (0x1_0000, false, true),
        "Two Hand Mace" | "Two Handed Mace" => (0x10_0000, false, true),
        "Two Hand Sword" | "Two Handed Sword" => (0x40_0000, false, true),
        "Talisman" => (0x4000_0000, false, true),
        "Fishing Rod" => (0x200_0000, false, true),
        _ => return None,
    })
}

// Nome da flag de arma pras condições "Using<X>" (Data.lua `weaponTypeInfo`).
fn weapon_flag_name(kind: &str) -> &str {
    match kind {
        "Staff" | "Warstaff" => "Staff",
        "Sceptre" => "Mace",
        "Fishing Rod" => "Fishing",
        k if k.ends_with("Axe") => "Axe",
        k if k.ends_with("Mace") => "Mace",
        k if k.ends_with("Sword") => "Sword",
        k => k,
    }
}

// Tipo da base (`item_type`, ou Warstaff = Quarterstaff do PoE2).
fn base_kind(game_db: &Connection, game: &str, base: &str) -> Option<String> {
    if base.is_empty() {
        return None;
    }
    game_db
        .query_row_c(
            "SELECT item_type, sub_type FROM base_items WHERE game = ?1 AND name = ?2",
            (game, base),
            |r| Ok((r.get::<_, Option<String>>(0)?, r.get::<_, Option<String>>(1)?)),
        )
        .optional()
        .ok()
        .flatten()
        .and_then(|(t, sub)| match sub.as_deref() {
            Some("Warstaff") => Some("Warstaff".to_string()),
            _ => t,
        })
}

#[derive(Debug, Clone, Serialize)]
pub struct Contribution {
    pub source: String,
    #[serde(rename = "type")]
    pub mod_type: String,
    pub value: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Stat {
    pub value: f64,
    // Pro tooltip de breakdown (como o PoB): BASE/INC/MORE por origem.
    pub breakdown: Vec<Contribution>,
}

#[derive(Debug, Serialize)]
pub struct Ignored {
    pub source: String,
    pub text: String,
    pub reason: String,
}

/// Bónus de nível/qualidade de gem dum mod («+1 to Level of all Chaos
/// Skills»): o grupo de gems a que se aplica (`keywords` do PoB, ou só as
/// gems encaixadas no item) e o valor. Usado p/ o delta agregado por fonte.
#[derive(Debug, Clone, PartialEq)]
pub struct GemBonus {
    /// `level` | `quality`.
    pub key: String,
    pub keywords: Vec<String>,
    /// Só gems encaixadas no próprio item (PoE1 «Socketed Gems»).
    pub socketed: bool,
    pub value: f64,
}

#[derive(Debug, Serialize)]
pub struct CalcResult {
    pub game: String,
    pub character: String,
    pub class: String,
    pub base_class: Option<String>,
    pub ascendancy: Option<String>,
    pub level: i64,
    pub league: Option<String>,
    pub weapon_set: i64,
    pub linked_at: Option<String>,
    pub stats: HashMap<String, Stat>,
    // Ataque base por arma do set ativo (as stats de cada mão estão em
    // `stats` com prefixo `MainHand`/`OffHand`, pro tooltip).
    pub weapons: Vec<WeaponOut>,
    pub skills: Vec<skills::SkillOut>,
    // Opções da Configuração (todas; `shown` = relevantes pro build).
    pub config: Vec<config::OptionOut>,
    // Avisos pra mostrar por cima (ex. ligação antiga sem dados de arma).
    pub notes: Vec<String>,
    pub flasks: Vec<FlaskOut>,
    /// Charm slots (PoE2): totais, ocupados, vazios e de onde vêm.
    pub charm_slots: Option<charms::CharmSlotsOut>,
    pub ignored: Vec<Ignored>,
    /// Linhas Bonded de runas/idols que NÃO contaram (sem o nó que dá
    /// `CanUseBonded`, nem item que as active): (item_id, texto). A UI usa
    /// isto para as mostrar inactivas, igual ao que o cálculo fez.
    pub inactive_bonded: Vec<(String, String)>,
    pub lines_used: usize,
    // Opções automáticas que esta passagem encontrou (pra a 2ª passagem).
    #[serde(skip)]
    pub auto_found: config::Auto,
    // Buffs das skills (pra o cálculo do outro weapon set).
    #[serde(skip)]
    pub buffs: Vec<skills::Buff>,
    // Bónus de nível/qualidade de gem dos mods (delta agregado por grupo).
    #[serde(skip)]
    pub gem_bonuses: Vec<GemBonus>,
}

#[derive(Debug, Serialize)]
pub struct DamageRange {
    #[serde(rename = "type")]
    pub damage_type: String,
    pub min: f64,
    pub max: f64,
}

#[derive(Debug, Default, Serialize)]
pub struct FlaskOut {
    pub label: String,
    pub kind: String, // flask | charm
    pub life: Option<f64>,
    pub mana: Option<f64>,
    pub duration: Option<f64>,
    pub charges_used: Option<f64>,
    pub charges_max: Option<f64>,
}

#[derive(Debug, Serialize)]
pub struct WeaponOut {
    pub hand: String, // MainHand | OffHand
    pub label: String,
    pub kind: String,
    pub damage: Vec<DamageRange>,
}

// `{"$slot": i, "$scale": s, "$offset": o}` / `{"$ratio": [i, j]}` /
// `{"$product": [i, j], ...}` / número (ver ExilePanelAdmin stat_lines.rs).
fn eval(v: &JsonValue, values: &[f64]) -> Option<f64> {
    match v {
        JsonValue::Number(n) => n.as_f64(),
        JsonValue::Bool(b) => Some(if *b { 1. } else { 0. }),
        JsonValue::Object(o) => {
            let scale = o.get("$scale").and_then(|x| x.as_f64()).unwrap_or(1.);
            let offset = o.get("$offset").and_then(|x| x.as_f64()).unwrap_or(0.);
            let idx = |k: &str, i: usize| o.get(k)?.get(i)?.as_u64().map(|x| x as usize);
            let base = if let Some(i) = o.get("$slot").and_then(|x| x.as_u64()) {
                values.get(i as usize)? * scale + offset
            } else if o.contains_key("$ratio") {
                values.get(idx("$ratio", 0)?)? / values.get(idx("$ratio", 1)?)? * scale + offset
            } else if let Some(t) = o.get("$text").and_then(|x| x.as_str()) {
                // O PoB deu o número como texto ("{0}" = valor do slot 0).
                let mut t = t.to_string();
                for (i, v) in values.iter().enumerate() {
                    t = t.replace(&format!("{{{i}}}"), &v.to_string());
                }
                t.trim().parse::<f64>().ok()? * scale + offset
            } else if o.contains_key("$product") {
                values.get(idx("$product", 0)?)? * values.get(idx("$product", 1)?)? * scale + offset
            } else {
                return None;
            };
            // Caps das opções de Configuração (ex. Critical Weakness
            // min(stacks, 20)/2, Cruelty até 40): o valor satura.
            let base = match o.get("$max").and_then(|x| x.as_f64()) {
                Some(m) => base.min(m),
                None => base,
            };
            let base = match o.get("$min").and_then(|x| x.as_f64()) {
                Some(m) => base.max(m),
                None => base,
            };
            Some(base)
        }
        _ => None,
    }
}

struct Effect {
    name: String,
    kind: String,
    value: JsonValue,
    flags: i64,
    keyword_flags: i64,
    tags: JsonValue,
}

// O mapa de efeitos (stat_lines + stat_line_effects, ~14k linhas de JSON por
// jogo) é dado ESTÁTICO mas era reconstruído a CADA cálculo (~277ms). Cache por
// jogo — a contribuição/node-power faz muitos cálculos. `clear_effects_cache`
// limpa-o quando o Admin muda (relink/reimport).
type EffectsMap = HashMap<String, (String, Vec<Effect>)>;
static EFFECTS_CACHE: OnceLock<Mutex<HashMap<String, Arc<EffectsMap>>>> = OnceLock::new();

/// Limpa TODOS os caches de dados estáticos do Admin (efeitos, constantes,
/// níveis/info/linhas de gems) — chamado quando o Admin muda (religar).
pub fn clear_effects_cache() {
    if let Some(c) = EFFECTS_CACHE.get() {
        c.lock().unwrap().clear();
    }
    if let Some(c) = CONSTANTS_CACHE.get() {
        c.lock().unwrap().clear();
    }
    if let Some(c) = NODE_NAMES.get() {
        c.lock().unwrap().clear();
    }
    skills::clear_static_caches();
    config::clear_cache();
    use skills::Clearable;
    SKILL_TYPE_NAMES.clear_all();
    BASE_INFO.clear_all();
}

fn load_effects_cached(game_db: &Connection, game: &str) -> Result<Arc<EffectsMap>, String> {
    let cache = EFFECTS_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(e) = cache.lock().unwrap().get(game) {
        return Ok(e.clone());
    }
    let m = Arc::new(load_effects(game_db, game)?);
    cache.lock().unwrap().insert(game.to_string(), m.clone());
    Ok(m)
}

fn load_effects(
    game_db: &Connection,
    game: &str,
) -> Result<HashMap<String, (String, Vec<Effect>)>, String> {
    let mut stmt = game_db
        .prepare_cached(
            "SELECT s.template, s.status, e.name, e.type, e.value, e.flags, e.keyword_flags, e.tags
             FROM stat_lines s LEFT JOIN stat_line_effects e ON e.stat_line_id = s.id WHERE s.game = ?1 ORDER BY s.id, e.idx",
        )
        .map_err(|e| format!("stat lines missing in the game DB — {e}"))?;
    let mut out: HashMap<String, (String, Vec<Effect>)> = HashMap::new();
    let rows = stmt
        .query_map([game], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, Option<String>>(4)?,
                r.get::<_, Option<i64>>(5)?,
                r.get::<_, Option<i64>>(6)?,
                r.get::<_, Option<String>>(7)?,
            ))
        })
        .map_err(|e| e.to_string())?;
    let parse = |s: Option<String>| {
        s.and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or(JsonValue::Null)
    };
    for row in rows {
        let (template, status, name, kind, value, flags, kw, tags) =
            row.map_err(|e| e.to_string())?;
        let entry = out.entry(template).or_insert_with(|| (status, vec![]));
        if let (Some(name), Some(kind)) = (name, kind) {
            entry.1.push(Effect {
                name,
                kind,
                value: parse(value),
                flags: flags.unwrap_or(0),
                keyword_flags: kw.unwrap_or(0),
                tags: parse(tags),
            });
        }
    }
    Ok(out)
}

// "+# to Level of all X Skills" e afins: mod LIST `GemProperty` (ModParser)
// que o PoB aplica às gems antes do cálculo (CalcSetup.lua `applyGemMods`).
pub struct GemProp {
    key: String, // level | quality
    // Todas têm de bater (`keyword` ou `keywordList`, calcLib.gemIsType).
    keywords: Vec<String>,
    // `gemRequirements`: reqStr/reqDex/reqInt da gem > valor.
    reqs: Vec<(String, f64)>,
    value: f64,
    // Tag SocketedIn (PoE1 "Socketed Gems"): só gems neste item.
    item: Option<String>,
    source: String,
}

// None = tem condições que ainda não avaliamos (ex. cor do socket, "if #
// Hunter Items") — a linha fica nas ignoradas como condicional.
fn gem_prop(e: &Effect, values: &[f64], item: Option<&str>, source: &str) -> Option<GemProp> {
    let mut socketed = None;
    for t in e.tags.as_array().into_iter().flatten() {
        match t["type"].as_str() {
            Some("Global") => {}
            Some("SocketedIn") if t.get("socketColor").is_none() => socketed = Some(item?.to_string()),
            _ => return None,
        }
    }
    let v = e.value.as_object()?;
    let keywords = match (v.get("keywordList"), v.get("keyword")) {
        (Some(JsonValue::Array(a)), _) => a.iter().filter_map(|k| k.as_str().map(String::from)).collect(),
        (_, Some(JsonValue::String(k))) => vec![k.clone()],
        _ => return None,
    };
    let reqs = v
        .get("gemRequirements")
        .and_then(|r| r.as_object())
        .map(|o| o.iter().filter_map(|(k, x)| Some((k.clone(), x.as_f64()?))).collect())
        .unwrap_or_default();
    Some(GemProp {
        key: v.get("key")?.as_str()?.to_string(),
        keywords,
        reqs,
        value: eval(v.get("value")?, values)?,
        item: socketed,
        source: source.to_string(),
    })
}

const DEFENCE_NAMES: &[&str] = &[
    "Armour",
    "Evasion",
    "EnergyShield",
    "Ward",
    "ArmourAndEvasion",
    "ArmourAndEnergyShield",
    "EvasionAndEnergyShield",
    "Defences",
];

// Nomes "marcador" que o PoB devolve junto dos atributos separados
// ("+# to all Attributes" = Str + Dex + Int + All): não somar outra vez.
const MARKERS: &[&str] = &["All", "StrDex", "StrInt", "DexInt"];

// (classe base, ascendancy). PoE1: a API dá o nome da ascendancy
// ("Hierophant") ou da classe; PoE2: o id interno ("Huntress3").
fn class_names(game_db: &Connection, game: &str, class: &str) -> (Option<String>, Option<String>) {
    let by_asc: Option<(Option<String>, String)> = game_db
        .query_row_c(
            "SELECT class_name, name FROM passive_ascendancies WHERE game = ?1 AND (name = ?2 OR json_extract(extra, '$.internalId') = ?2) LIMIT 1",
            (game, class),
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .ok()
        .flatten();
    match by_asc {
        Some((base, asc)) => (base, Some(asc)),
        None => (
            Some(
                class
                    .trim_end_matches(|c: char| c.is_ascii_digit())
                    .to_string(),
            ),
            None,
        ),
    }
}

// Duas passagens: a 1ª (sem automáticos) vê o que a build tem e decide as
// opções automáticas da Configuração; a 2ª calcula com elas.
/// Tooltip de uma gem p/ a tab Personagens (que só tem a gem crua — no PoE2 o
/// item cru não traz os mods da skill nem os números). `props` = os campos tipo
/// PoB (Custo, Cooldown, Tempo de ataque/cast, Crítico), lidos da BD por nível;
/// `lines` = as linhas descritivas azuis (`gem_level_lines`, todos os stat_sets).
/// Sem cálculo em runtime. Espelha `GemTooltip.lua addGrantedEffectInfo`.
#[derive(serde::Serialize, Default)]
pub struct GemTip {
    pub lines: Vec<String>,
    pub props: Vec<[String; 2]>,
    /// Tags da gem ("Chaos, Support") — linha de topo do tooltip.
    #[serde(default)]
    pub tags: String,
    /// Requisito de nível no nível efetivo (gem_levels.level_requirement).
    #[serde(default)]
    pub req_level: Option<i64>,
    /// Requisitos de atributo da gem (Str/Dex/Int), 0 = não aplicável.
    #[serde(default)]
    pub req_str: i64,
    #[serde(default)]
    pub req_dex: i64,
    #[serde(default)]
    pub req_int: i64,
    /// Descrição da skill (`skills.data.$.description`) — itálico no tooltip.
    #[serde(default)]
    pub description: Option<String>,
}

pub fn gem_tip_for(game_db: &rusqlite::Connection, game: &str, name: &str, level: i64) -> GemTip {
    let mut tip = GemTip::default();
    #[allow(clippy::type_complexity)]
    type GemRow = (Option<String>, String, String, f64, i64, i64, i64, Option<String>);
    let lookup = |nm: &str| -> Option<GemRow> {
        game_db
            .query_row_c(
                "SELECT g.granted_effect_id, COALESCE(g.tag_string, g.tags, ''), COALESCE(g.gem_type, ''),
                        COALESCE(s.cast_time, 0), COALESCE(g.req_str, 0), COALESCE(g.req_dex, 0),
                        COALESCE(g.req_int, 0), json_extract(s.data, '$.description')
                 FROM gems g LEFT JOIN skills s ON s.game = g.game AND s.granted_effect_id = g.granted_effect_id
                 WHERE g.game = ?1 AND g.name = ?2 LIMIT 1",
                (game, nm),
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?)),
            )
            .optional()
            .ok()
            .flatten()
    };
    // Nome exato; senão, variantes do nome na BD de jogo. PoE1: os supports na
    // BD não têm o sufixo " Support" (char traz "Ice Bite Support" → BD tem
    // "Ice Bite"). PoE2: os supports na BD têm numeral romano ("Ice Bite I").
    let row: Option<GemRow> = lookup(name)
        .or_else(|| name.strip_suffix(" Support").and_then(lookup))
        .or_else(|| lookup(&format!("{name} I")))
        .or_else(|| {
            name.strip_suffix(" Support")
                .and_then(|base| lookup(&format!("{base} I")))
        });
    let Some((Some(id), tags, gem_type, cast_time, req_str, req_dex, req_int, description)) = row
    else {
        return tip;
    };
    let is_support = gem_type.eq_ignore_ascii_case("support") || tags.to_lowercase().contains("support");
    let is_attack = tags.to_lowercase().contains("attack");
    tip.tags = tags.clone();
    tip.req_str = req_str;
    tip.req_dex = req_dex;
    tip.req_int = req_int;
    tip.description = description.filter(|s| !s.is_empty());

    // Nível efetivo: o guardado mais próximo por baixo (ver skills::snap_level).
    let lv = skills::snap_level(&skills::stored_levels(game_db, game, &id), level.max(1));
    tip.req_level = game_db
        .query_row_c(
            "SELECT level_requirement FROM gem_levels WHERE game = ?1 AND granted_effect_id = ?2 AND level = ?3",
            (game, &id, lv),
            |r| r.get::<_, Option<i64>>(0),
        )
        .ok()
        .flatten();

    // Extras do nível (achatados por chave; critChance/attackTime/cooldown/…).
    let mut extras: std::collections::HashMap<String, f64> = std::collections::HashMap::new();
    if let Ok(mut st) = game_db.prepare_cached("SELECT key, value FROM gem_level_extras WHERE game = ?1 AND granted_effect_id = ?2 AND level = ?3") {
        if let Ok(rows) = st.query_map((game, &id, lv), |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<f64>>(1)?))) {
            for (k, v) in rows.flatten() {
                if let Some(v) = v { extras.insert(k, v); }
            }
        }
    }

    // Custo (por recurso).
    let mut costs = vec![];
    if let Ok(mut st) = game_db.prepare_cached("SELECT resource, amount FROM gem_level_costs WHERE game = ?1 AND granted_effect_id = ?2 AND level = ?3") {
        if let Ok(rows) = st.query_map((game, &id, lv), |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<f64>>(1)?))) {
            for (res, amount) in rows.flatten() {
                if let Some(a) = amount.filter(|a| *a > 0.) { costs.push(format!("{} {res}", round1(a))); }
            }
        }
    }
    if !costs.is_empty() {
        tip.props.push(["Cost".into(), costs.join(" · ")]);
    } else if is_support {
        // Multiplicador de custo/reserva do support.
        if let Some(m) = extras.get("manaMultiplier") {
            tip.props.push(["Cost multiplier".into(), format!("{}%", round1(m + 100.))]);
        }
    }

    if let Some(cd) = extras.get("cooldown") {
        let uses = extras.get("storedUses").copied().unwrap_or(0.);
        let v = if uses > 1. { format!("{:.2}s ({} usos)", cd, round1(uses)) } else { format!("{cd:.2}s") };
        tip.props.push(["Cooldown".into(), v]);
    }

    if is_attack {
        if let Some(at) = extras.get("attackTime") {
            tip.props.push(["Attack time".into(), format!("{:.2}s", at / 1000.)]);
        } else if let Some(asm) = extras.get("attackSpeedMultiplier") {
            tip.props.push(["Attack speed".into(), format!("{}% of base", round1(asm + 100.))]);
        }
    } else if !is_support {
        tip.props.push(["Cast time".into(), if cast_time > 0. { format!("{cast_time:.2}s") } else { "Instant".into() }]);
    }

    // Crítico (extras critChance, senão gem_levels.crit_chance).
    let crit = extras.get("critChance").copied().or_else(|| {
        game_db
            .query_row_c(
                "SELECT crit_chance FROM gem_levels WHERE game = ?1 AND granted_effect_id = ?2 AND level = ?3",
                (game, &id, lv),
                |r| r.get::<_, Option<f64>>(0),
            )
            .ok()
            .flatten()
    });
    if let Some(c) = crit.filter(|c| *c > 0.) {
        tip.props.push(["Critical".into(), format!("{c:.2}%")]);
    }

    // Linhas descritivas (azuis) de todos os stat_sets.
    let sets: Vec<i64> = game_db
        .prepare_cached("SELECT DISTINCT stat_set FROM gem_level_lines WHERE game = ?1 AND granted_effect_id = ?2 ORDER BY stat_set")
        .and_then(|mut s| s.query_map((game, &id), |r| r.get(0)).map(|rs| rs.flatten().collect()))
        .unwrap_or_default();
    for ss in sets {
        tip.lines.extend(skills::gem_lines(game_db, game, &id, ss, lv));
    }
    tip
}

pub fn calculate(
    conn: &Connection,
    game_db: &Connection,
    game: &str,
    name: &str,
    weapon_set: i64,
) -> Result<CalcResult, String> {
    calculate_ex(conn, game_db, game, name, weapon_set, &[])
}

/// Contribuição de uma fonte: delta de um stat entre o cálculo base e o
/// cálculo sem essa fonte. `delta = base − sem` (quanto a fonte dá). Como no
/// hover verde/vermelho do PoB (`AddStatComparesToTooltip`).
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug)]
pub struct StatDelta {
    pub stat: String,
    pub base: f64,
    pub delta: f64,
    pub pct: f64,
}

/// Skill de maior "headline" (CombinedDPS→EffectiveDPS→DPS→AverageDamage) —
/// a referência por omissão p/ a contribuição, como o PoB usa a main skill.
pub fn top_skill(r: &CalcResult) -> Option<(i64, String, Option<String>)> {
    let head = |s: &skills::SkillOut| {
        for k in ["CombinedDPS", "EffectiveDPS", "DPS", "AverageDamage"] {
            if let Some(v) = s.stats.get(k) {
                return v.value;
            }
        }
        0.
    };
    // Explosões de inimigos (dano por kill) não são a skill principal.
    r.skills
        .iter()
        .filter(|s| s.source.as_deref() != Some("Explode"))
        .max_by(|a, b| head(a).total_cmp(&head(b)))
        .map(|s| (s.group, s.name.clone(), s.part.clone()))
}

/// Sufixos de stats ABSOLUTOS (propriedades: nível, qualidade, duração,
/// multiplicadores de eficácia) que o calc só emite quando a mecânica existe
/// (ex. `GemLevel` só com bónus de nível, `IgniteDuration` só com ignite). A
/// ausência não é 0 — é «não se aplica» —, por isso só entram no diff quando
/// existem dos dois lados; senão o delta era o valor inteiro.
pub const ABSOLUTE_SUFFIXES: [&str; 7] =
    ["Level", "Quality", "Duration", "DurationBase", "EffectiveDPSMod", "DotMulti", "Faster"];

/// `key` é absoluto e falta num dos lados → fica fora do diff.
pub fn absent_not_zero(key: &str, in_base: bool, in_without: bool) -> bool {
    (!in_base || !in_without) && ABSOLUTE_SUFFIXES.iter().any(|s| key.ends_with(s))
}

/// Chave do grupo dum bónus de gem: `GemLevel:` / `GemQuality:` + as
/// keywords (ordenadas, `,`), com `socketed` à frente quando só vale para as
/// gems do item. Sem keywords = todas as gems.
pub fn gem_bonus_key(b: &GemBonus) -> String {
    let kind = if b.key == "quality" { "GemQuality" } else { "GemLevel" };
    let mut kws: Vec<String> = b.keywords.iter().map(|k| k.to_lowercase()).collect();
    kws.sort();
    kws.dedup();
    if b.socketed {
        kws.insert(0, "socketed".into());
    }
    format!("{kind}:{}", kws.join(","))
}

/// Deltas agregados de nível/qualidade de gem por grupo (com − sem).
pub fn gem_bonus_deltas(base: &CalcResult, without: &CalcResult) -> Vec<StatDelta> {
    let mut net: Vec<(String, f64)> = vec![];
    let mut add = |k: String, v: f64| match net.iter_mut().find(|(n, _)| *n == k) {
        Some((_, x)) => *x += v,
        None => net.push((k, v)),
    };
    for b in &base.gem_bonuses {
        add(gem_bonus_key(b), b.value);
    }
    for b in &without.gem_bonuses {
        add(gem_bonus_key(b), -b.value);
    }
    let pair = |s: &skills::SkillOut| {
        without
            .skills
            .iter()
            .find(|w| w.group == s.group && w.name == s.name && w.part == s.part)
    };
    let level_changed = base.skills.iter().any(|s| pair(s).is_some_and(|w| w.level != s.level));
    let quality_changed = base.skills.iter().any(|s| pair(s).is_some_and(|w| w.quality != s.quality));
    net.into_iter()
        .filter(|(k, v)| {
            v.abs() > 1e-6
                && if k.starts_with("GemQuality:") { quality_changed } else { level_changed }
        })
        .map(|(stat, delta)| StatDelta { stat, base: 0., delta: round1(delta), pct: 0. })
        .collect()
}

/// Diff base vs sem-fonte p/ um conjunto de stats (a skill de referência +
/// globais de defesa/recursos, subconjunto do `displayStats` do PoB). Só devolve
/// os que mudam. `group`/`sname`/`part` escolhem a skill cujo DPS medimos.
pub fn contribution_deltas(
    base: &CalcResult,
    without: &CalcResult,
    group: Option<i64>,
    sname: Option<&str>,
    part: Option<&str>,
) -> Vec<StatDelta> {
    let mut out = vec![];
    let mut push = |stat: &str, b: f64, w: f64| {
        let delta = b - w;
        if delta.abs() < 1e-6 {
            return;
        }
        // Dedupe: um stat de skill (empurrado primeiro) manda sobre o global
        // homónimo (ex. CritChance) — senão apareceria duas vezes.
        if out.iter().any(|d: &StatDelta| d.stat == stat) {
            return;
        }
        out.push(StatDelta {
            stat: stat.into(),
            base: round1(b),
            delta: round1(delta),
            pct: if b.abs() > 1e-9 { round1(delta / b * 100.) } else { 0. },
        });
    };
    // Skill de referência: o headline (CombinedDPS → EffectiveDPS → … ).
    fn find<'a>(r: &'a CalcResult, g: i64, sname: Option<&str>, part: Option<&str>) -> Option<&'a skills::SkillOut> {
        r.skills.iter().find(|s| {
            s.group == g
                && sname.map_or(true, |n| s.name == n)
                && part.map_or(true, |p| s.part.as_deref() == Some(p))
        })
    }
    if let Some(g) = group {
        if let (Some(sb), Some(sw)) = (find(base, g, sname, part), find(without, g, sname, part)) {
            // Headline primeiro (fica no topo da ordenação).
            for key in ["CombinedDPS", "EffectiveDPS", "DPS", "AverageDamage", "TotalDot"] {
                if let Some(b) = sb.stats.get(key).map(|s| s.value) {
                    push(key, b, sw.stats.get(key).map_or(0., |s| s.value));
                    break;
                }
            }
            // TUDO o que a gem/fonte muda NA SKILL — não só o DPS: custo de
            // mana/vida, reserva, velocidade, crit, duração, etc. (pedido do
            // user 2026-11-19: um support numa skill de DPS ~0 como Shield
            // Shatter dava "sem efeito" apesar de mudar mana/reserva).
            let mut skeys: std::collections::HashSet<&str> = sb.stats.keys().map(String::as_str).collect();
            skeys.extend(sw.stats.keys().map(String::as_str));
            for key in skeys {
                // Nível/qualidade da gem vêm dos campos da skill (abaixo).
                if matches!(key, "GemLevel" | "GemQuality")
                    || absent_not_zero(key, sb.stats.contains_key(key), sw.stats.contains_key(key))
                {
                    continue;
                }
                push(key, sb.stats.get(key).map_or(0., |s| s.value), sw.stats.get(key).map_or(0., |s| s.value));
            }
        }
    }
    // Globais: diferença de TODOS os stats que mudam (união das chaves), não só
    // uma lista fixa — senão nós de atributo/evasion/accuracy/etc não apareciam.
    // O frontend ordena por |%| e mostra os maiores.
    // TODOS os stats que mudam (pedido do user 2026-11-07) — união das chaves.
    let mut keys: std::collections::HashSet<&str> = base.stats.keys().map(String::as_str).collect();
    keys.extend(without.stats.keys().map(String::as_str));
    for key in keys {
        if absent_not_zero(key, base.stats.contains_key(key), without.stats.contains_key(key)) {
            continue;
        }
        push(
            key,
            base.stats.get(key).map_or(0., |s| s.value),
            without.stats.get(key).map_or(0., |s| s.value),
        );
    }
    // Nível/qualidade de gem: uma linha por grupo do mod (`GemLevel:chaos`),
    // nunca por gem. Valor = soma dos bónus com − sem a fonte; só conta se
    // alguma skill mudou mesmo de nível/qualidade. (O stat `GemLevel` da skill
    // só existe com bónus — sem a fonte dava o nível inteiro; fica de fora.)
    out.extend(gem_bonus_deltas(base, without));
    // Maiores primeiro (o frontend corta); % quando há base, senão por |delta|.
    out.sort_by(|a, b| {
        let ka = if a.base.abs() > 1e-9 { a.pct.abs() } else { a.delta.abs() };
        let kb = if b.base.abs() > 1e-9 { b.pct.abs() } else { b.delta.abs() };
        kb.total_cmp(&ka)
    });
    out
}

/// Uma linha cai na exclusão (contribuição de uma fonte)?
/// - `(tipo, id)` exato;
/// - `("item", X)` também apanha as linhas que a jewel X espalha pelos nós do
///   raio (dono `radius`/`X` ou `X@setN` — Time-Lost "Notable Passive Skills in
///   Radius also grant…"; antes a contribuição dessas jewels dava 0);
/// - `("runes", X)` = as linhas de runa/idol (`rune`/`bonded`) do item X.
fn is_excluded(exclude: &[(String, String)], owner_type: &str, owner_id: &str, kind: &str) -> bool {
    exclude.iter().any(|(t, id)| {
        (t == owner_type && id == owner_id)
            || (t == "item" && owner_type == "radius" && (owner_id == id || owner_id.strip_prefix(id.as_str()).is_some_and(|r| r.starts_with('@'))))
            || (t == "runes" && owner_type == "item" && owner_id == id && (kind == "rune" || kind == "bonded"))
    })
}

/// Como `calculate`, mas pode **excluir uma fonte** (`exclude` = (owner_type,
/// owner_id) de `character_mod_lines`: um item, nó, etc.) ao montar a modlist —
/// as linhas dessa fonte não entram. Base da contribuição % (item 4, estilo
/// PoB `getMiscCalculator(override)`): corre-se com e sem a fonte e faz-se o
/// diff dos stats. `exclude = None` = cálculo normal.
pub fn calculate_ex(
    conn: &Connection,
    game_db: &Connection,
    game: &str,
    name: &str,
    weapon_set: i64,
    exclude: &[(String, String)],
) -> Result<CalcResult, String> {
    calculate_ex_added(conn, game_db, game, name, weapon_set, exclude, &Extra::default())
}

/// `calculate_ex` + linhas/nós extra em memória (`added`, o addNodes do node
/// power) — sem escrever na BD.
pub fn calculate_ex_added(
    conn: &Connection,
    game_db: &Connection,
    game: &str,
    name: &str,
    weapon_set: i64,
    exclude: &[(String, String)],
    added: &Extra,
) -> Result<CalcResult, String> {
    // Normalizado aqui também: o "outro" set (abaixo) depende dele.
    let weapon_set = active_weapon_set(weapon_set);
    let mut r = calculate_set(conn, game_db, game, name, weapon_set, None, exclude, added)?;
    // SkillsTab `ReconcileSocketGroupWeaponSets`: grupo sem arma aceite no
    // set ativo mas válido no outro (Crossbow Shot com a besta no swap) é
    // calculado com o outro set.
    // Gems presas ao outro set (armas do swap, skills dadas por elas): o
    // cálculo deste set não as tem — vêm do cálculo do outro.
    let other = if weapon_set == 2 { 1 } else { 2 };
    let slots: &[&str] = if other == 2 { &["Weapon2", "Offhand2"] } else { &["Weapon", "Offhand"] };
    let bound_other: bool = conn
        .query_row_c(
            "SELECT EXISTS(SELECT 1 FROM character_skills s LEFT JOIN character_items i ON i.game = s.game AND i.character = s.character AND i.item_id = COALESCE(s.host_item_id, s.item_id)
             WHERE s.game = ?1 AND s.character = ?2 AND COALESCE(i.slot, s.source) IN (?3, ?4))",
            (game, name, slots[0], slots[1]),
            |r| r.get(0),
        )
        .unwrap_or(false);
    if r.skills.iter().any(|s| s.wrong_set) || bound_other {
        // Grupos sem skills a mudar de set ficam no contexto do set ativo.
        let moved: HashSet<i64> = r.skills.iter().filter(|s| s.wrong_set).map(|s| s.group).collect();
        let keep: HashSet<i64> = r.skills.iter().map(|s| s.group).filter(|g| !moved.contains(g)).collect();
        let fixed = (std::mem::take(&mut r.buffs), keep);
        if let Ok(mut o) = calculate_set(conn, game_db, game, name, other, Some(&fixed), exclude, added) {
            // CalcSetup `replaceWeaponSetActiveSkills` (só PoB2/PoE2): os buffs
            // dos grupos presos ao outro set (aura dum cetro no swap) também
            // valem aqui — refaz este set com eles. No PoE1 (PoB1 CalcSetup
            // `group.slotEnabled`) as gems da arma inativa não estão ativas:
            // os buffs delas não chegam ao set em uso.
            let bound_groups: HashSet<i64> = o.skills.iter().filter(|x| x.bound_set == Some(other)).map(|x| x.group).collect();
            if game == "poe2" && o.buffs.iter().any(|b| bound_groups.contains(&b.group)) {
                let extra = (o.buffs.clone(), bound_groups);
                if let Ok(r2) = calculate_set(conn, game_db, game, name, weapon_set, Some(&extra), exclude, added) {
                    r = r2;
                }
            }
            for s in r.skills.iter_mut().filter(|s| s.wrong_set) {
                if let Some(i) = o.skills.iter().position(|x| !x.wrong_set && x.group == s.group && x.name == s.name && x.part == s.part && x.types == s.types) {
                    let mut x = o.skills.swap_remove(i);
                    x.weapon_set = Some(other);
                    x.notes.insert(0, format!("Calculated with weapon set {other} (the weapon the skill needs is there)."));
                    *s = x;
                }
            }
            for mut x in o.skills.into_iter().filter(|x| x.bound_set == Some(other) && !x.wrong_set) {
                x.weapon_set = Some(other);
                x.notes.insert(0, format!("Gem bound to weapon set {other} (calculated with it)."));
                r.skills.push(x);
            }
            r.skills.sort_by_key(|s| s.group);
        }
    }
    Ok(r)
}

/// Cálculo RÁPIDO para a contribuição/node-power: 1 só passagem, com o
/// auto-config já conhecido (do cálculo base), em vez das 2 passagens que o
/// `calculate` faz (detetar config + aplicar). Metade do tempo. Ignora a
/// reconciliação de weapon sets (`calculate`) — a skill de referência está no
/// set ativo. `exclude` tira fontes como no `calculate_ex`.
pub fn calculate_fast(
    conn: &Connection,
    game_db: &Connection,
    game: &str,
    name: &str,
    weapon_set: i64,
    exclude: &[(String, String)],
    auto: &config::Auto,
) -> Result<CalcResult, String> {
    calculate_with(conn, game_db, game, name, weapon_set, auto, None, exclude, &Extra::default())
}

fn calculate_set(
    conn: &Connection,
    game_db: &Connection,
    game: &str,
    name: &str,
    weapon_set: i64,
    fixed: Option<&(Vec<skills::Buff>, HashSet<i64>)>,
    exclude: &[(String, String)],
    added: &Extra,
) -> Result<CalcResult, String> {
    let first = calculate_with(conn, game_db, game, name, weapon_set, &config::Auto::new(), fixed, exclude, added)?;
    if first.auto_found.is_empty() {
        return Ok(first);
    }
    let auto = first.auto_found.clone();
    calculate_with(conn, game_db, game, name, weapon_set, &auto, fixed, exclude, added)
}

/// Weapon set efetivo. A UI manda 0 ("set ativo"); o filtro dos items só
/// aceita 1/2, e com 0 ficavam de fora a arma, o off-hand e os mods deles
/// (F1 2026-12-01: Shield Charge sem dano, crit/armour errados). PoB: set 1
/// por omissão. Aplicado em `calculate_with` — todos os caminhos passam lá.
fn active_weapon_set(weapon_set: i64) -> i64 {
    if weapon_set <= 0 { 1 } else { weapon_set }
}

fn calculate_with(
    conn: &Connection,
    game_db: &Connection,
    game: &str,
    name: &str,
    weapon_set: i64,
    auto: &config::Auto,
    fixed: Option<&(Vec<skills::Buff>, HashSet<i64>)>,
    exclude: &[(String, String)],
    added: &Extra,
) -> Result<CalcResult, String> {
    let weapon_set = active_weapon_set(weapon_set);
    let (class, level, league): (String, i64, Option<String>) = conn
        .query_row_c(
            "SELECT class, level, league FROM characters WHERE game = ?1 AND name = ?2",
            (game, name),
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("character '{name}' not imported"))?;
    let linked_at: Option<String> = conn
        .query_row_c(
            "SELECT linked_at FROM character_link_status WHERE game = ?1 AND character = ?2",
            (game, name),
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    if linked_at.is_none() {
        return Err("character not yet linked to the game data — click \"Religar\" in the Characters tab".into());
    }

    let mut c = with_game_data_cached(game_db, game);
    c.enemy_level = (level as f64).min(c.max_enemy_level).max(1.);
    let _t_eff = std::time::Instant::now();
    let effects = load_effects_cached(game_db, game)?;
    if std::env::var("TIME").is_ok() {
        eprintln!("[TIME] load_effects = {} ms", _t_eff.elapsed().as_millis());
    }
    let (base_class, ascendancy) = class_names(game_db, game, &class);
    let mut db = ModDb::default();
    // Condições/multiplicadores automáticos (CalcSetup.lua `initModDB`: o
    // PoB calcula em modo "Effective DPS" — em combate, com buffs).
    for k in ["Buffed", "Combat", "Effective"] {
        db.conditions.insert(k.into(), true);
    }
    db.multipliers.insert("Level".into(), level.clamp(1, 100) as f64);
    // CalcSetup.lua: Condition:WeaponSet{n} do weapon set em uso (Rigwald's
    // Ferocity, "in Weapon Set 1"...).
    db.conditions.insert(format!("WeaponSet{}", weapon_set.max(1)), true);
    // O PoB faz `initModDB` também ao enemyDB: as opções da Configuração do
    // inimigo ("Is the enemy Blinded?") têm a tag Condition Effective.
    let mut enemy = ModDb::default();
    for k in ["Buffed", "Combat", "Effective"] {
        enemy.conditions.insert(k.into(), true);
    }
    db.enemy = Some(Box::new(enemy));
    db.used = Some(Box::default());
    // Configuração (tab Configuration do PoB, calc_config.rs).
    let cfg_opts = config::load(game_db, game);
    // Bandit/pantheon da API → automáticos (o utilizador manda sempre).
    let mut auto = auto.clone();
    config::choices_auto(conn, game, name, &cfg_opts, &mut auto);
    // Recompensas de quest numa só fonte: as linhas `quest` do import da API,
    // se houver (e as opções "Quest Rewards" mostram-nas como automáticas);
    // senão a secção "Quest Rewards" da Configuração (builds do PoB).
    let quest_texts: Vec<String> = conn
        .prepare_cached("SELECT text FROM character_mod_lines WHERE game = ?1 AND character = ?2 AND owner_type = 'quest' AND active = 1")
        .and_then(|mut st| st.query_map((game, name), |r| r.get::<_, String>(0)).map(|r| r.flatten().collect()))
        .unwrap_or_default();
    let api_quests = !quest_texts.is_empty();
    config::quests_auto(&cfg_opts, &quest_texts, &mut auto);
    let auto = &auto;
    let cfg = config::values(&cfg_opts, config::load_input(conn, game, name), auto, level as f64, c.max_enemy_level);
    c.enemy_level = cfg.enemy_level;
    c.config_num = cfg.user.iter().filter_map(|(k, v)| Some((k.clone(), v.as_f64()?))).collect();
    // Distâncias (input ou placeholder) p/ o skillDist das skills.
    for k in ["meleeDistance", "projectileDistance"] {
        if !c.config_num.contains_key(k) {
            if let Some(v) = cfg.input.get(k).or_else(|| cfg.placeholder.get(k)).and_then(|v| v.as_f64()) {
                c.config_num.insert(k.into(), v);
            }
        }
    }
    c.phys_mode = cfg.input.get("physMode").and_then(|v| v.as_str()).unwrap_or("AVERAGE").to_string();
    if let Some(p) = cfg.input.get("resistancePenalty").and_then(|v| v.as_f64()) {
        c.res_penalty = p;
    }
    let cfg_applied = config::apply(&cfg_opts, &cfg, &mut db, api_quests);
    // Linhas `quest` da API substituídas por opções postas à mão (override).
    let mut quest_overridden = if api_quests { config::quest_overridden_lines(&cfg_opts, &cfg) } else { vec![] };
    db.skill_types = skills::cached(&SKILL_TYPE_NAMES, game.to_string(), || {
        game_db
            .prepare_cached("SELECT name, value FROM pob_flags WHERE game = ?1 AND kind = 'SkillType'")
            .and_then(|mut st| st.query_map([game], |r| Ok((r.get::<_, i64>(1)?, r.get::<_, String>(0)?))).map(|r| r.flatten().collect()))
            .unwrap_or_default()
    });
    let mut ignored: Vec<Ignored> = vec![];
    let mut inactive_bonded: Vec<(String, String)> = vec![];
    let mut gem_props: Vec<GemProp> = vec![];
    // "Socketed Gems are Supported by Level X Y" (ExtraSupport).
    let mut item_supports: Vec<skills::ItemSupport> = vec![];
    // "Curse Enemies with X on Hit" e afins (ExtraSkill).
    let mut item_skills: Vec<skills::ItemSkill> = vec![];
    // "Enemies you Kill Explode..." (ExplodeMod).
    let mut explodes: Vec<skills::Explode> = vec![];

    // Base (CalcSetup.lua).
    if let Some(bc) = &base_class {
        let attrs: Option<(i64, i64, i64)> = game_db
            .query_row_c(
                "SELECT base_str, base_dex, base_int FROM passive_classes WHERE game = ?1 AND name = ?2 ORDER BY tree_version NOT LIKE '%ruthless%' DESC LIMIT 1",
                (game, bc),
                |r| Ok((r.get::<_, Option<i64>>(0)?.unwrap_or(0), r.get::<_, Option<i64>>(1)?.unwrap_or(0), r.get::<_, Option<i64>>(2)?.unwrap_or(0))),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        if let Some((s, d, i)) = attrs {
            db.add("Str", "BASE", s as f64, "Class");
            db.add("Dex", "BASE", d as f64, "Class");
            db.add("Int", "BASE", i as f64, "Class");
        }
    }
    let lvl = level.clamp(1, 100) as f64;
    db.add(
        "Life",
        "BASE",
        c.life_base + c.life_per_level * lvl,
        "Level",
    );
    db.add(
        "Mana",
        "BASE",
        c.mana_base + c.mana_per_level * lvl,
        "Level",
    );
    db.add("Evasion", "BASE", c.evasion_base, "Base");
    for r in ["FireResist", "ColdResist", "LightningResist"] {
        db.add(r, "BASE", c.res_penalty, "Penalidade (campanha)");
    }
    if c.chaos_penalty != 0. {
        db.add(
            "ChaosResist",
            "BASE",
            c.chaos_penalty,
            "Penalidade (campanha)",
        );
    }
    for r in [
        "FireResistMax",
        "ColdResistMax",
        "LightningResistMax",
        "ChaosResistMax",
    ] {
        db.add(r, "BASE", c.max_res, "Base");
    }

    // Items: defesas finais (já com locais) + nome pra mostrar.
    struct ItemInfo {
        label: String,
        has_defence: bool,
        weapon_set: Option<i64>,
        // Arma/escudo: dano/crit/APS/block finais (o import já os tira das
        // properties — os mods locais que os formam não se somam outra vez).
        weapon: Option<JsonValue>,
        hand: u8,
        // Slot do PoB pros "bonuses gained from Equipped Rings/Amulet".
        bonus_slot: Option<&'static str>,
        // Focus em uso (EffectOfBonusesFromFocus) — label das defesas.
        focus: Option<String>,
        // "increased bonuses gained from Equipped X" que escala este item
        // (Focus, Quiver em uso, Amulet).
        bonus: Option<&'static str>,
        // Slot do item equipado (Gloves, Ring2...) — origem das skills dadas
        // pelo item (prioridade das curses).
        slot: Option<String>,
    }
    // Armas/escudo em uso no set ativo: (mão, nome pra mostrar, base, props).
    let mut hands: Vec<(u8, String, String, JsonValue)> = vec![];
    // Ligada antes de existir a coluna `weapon` (2026-10-20).
    let mut stale_weapons = false;
    let mut items: HashMap<String, ItemInfo> = HashMap::new();
    // Charms equipados e slots de charm das bases (coluna `charm_limit`).
    let mut charms = 0.;
    let mut charm_base_sources: Vec<charms::CharmSlotSource> = vec![];
    // Defesas dos itens em uso por slot do PoB (CalcDefence `slotCfg`):
    // (slot, [armour, evasion, energy shield, ward]).
    let mut slot_defences: Vec<(&'static str, [f64; 4])> = vec![];
    {
        let mut stmt = conn
            .prepare_cached(
                "SELECT item_id, container, slot, COALESCE(name, ''), COALESCE(base_type, ''), parent_item_id,
                        COALESCE(armour, 0), COALESCE(evasion, 0), COALESCE(energy_shield, 0), COALESCE(ward, 0), COALESCE(spirit, 0), weapon,
                        EXISTS (SELECT 1 FROM json_each(data, '$.properties') p WHERE json_extract(p.value, '$.type') IN (9, 15))
                 FROM character_items WHERE game = ?1 AND character = ?2",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map((game, name), |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<String>>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, Option<String>>(5)?,
                    [
                        r.get::<_, i64>(6)?,
                        r.get::<_, i64>(7)?,
                        r.get::<_, i64>(8)?,
                        r.get::<_, i64>(9)?,
                        r.get::<_, i64>(10)?,
                    ],
                    r.get::<_, Option<String>>(11)?,
                    r.get::<_, bool>(12)?,
                ))
            })
            .map_err(|e| e.to_string())?;
        for row in rows {
            let (id, container, slot, iname, base, parent, d, weapon, has_weapon_props) =
                row.map_err(|e| e.to_string())?;
            let weapon: Option<JsonValue> = weapon.and_then(|w| serde_json::from_str(&w).ok());
            let slot = slot.unwrap_or_default();
            // Weapon set: PoE1 `Weapon2`/`Offhand2` = swap; PoE2 idem (set 2).
            let set = if slot.ends_with('2')
                && (slot.starts_with("Weapon") || slot.starts_with("Offhand"))
            {
                Some(2)
            } else if slot == "Weapon" || slot == "Offhand" {
                Some(1)
            } else {
                None
            };
            let label = if iname.is_empty() {
                base.clone()
            } else {
                format!("{iname}, {base}")
            };
            if container == "equipment" && parent.is_none() {
                if slot == "Flask" && base.contains("Charm") {
                    charms += 1.;
                }
                if let Some(n) = base_info(game_db, game, &base).1.filter(|n| *n != 0.) {
                    charm_base_sources.push(charms::CharmSlotSource { source: label.clone(), value: n });
                }
            }
            let in_use = container == "equipment"
                && parent.is_none()
                && set.map_or(true, |s| s == weapon_set)
                && slot != "Flask";
            let hand = match set {
                Some(_) if slot.starts_with("Weapon") => 1,
                Some(_) => 2,
                None => 0,
            };
            if in_use && hand > 0 && weapon.is_none() && has_weapon_props {
                stale_weapons = true;
            }
            if in_use {
                if let (Some(w), true) = (&weapon, hand > 0) {
                    hands.push((hand, label.clone(), base.clone(), w.clone()));
                }
                let pob_slot = match slot.as_str() {
                    "Helm" => Some("Helmet"),
                    "BodyArmour" => Some("Body Armour"),
                    "Gloves" => Some("Gloves"),
                    "Boots" => Some("Boots"),
                    "Weapon" | "Weapon2" => Some("Weapon 1"),
                    "Offhand" | "Offhand2" => Some("Weapon 2"),
                    _ => None,
                };
                if let Some(ps) = pob_slot.filter(|_| d[..4].iter().any(|x| *x > 0)) {
                    slot_defences.push((ps, [d[0] as f64, d[1] as f64, d[2] as f64, d[3] as f64]));
                }
                let label = format!("{slot}: {label}");
                for (k, n) in [
                    ("Armour", d[0]),
                    ("Evasion", d[1]),
                    ("EnergyShield", d[2]),
                    ("Ward", d[3]),
                    ("Spirit", d[4]),
                ] {
                    if n > 0 {
                        db.add(k, "BASE", n as f64, &label);
                    }
                }
            }
            let top = container == "equipment" && parent.is_none();
            let item_type = base_info(game_db, game, &base).0;
            let is_focus = in_use && item_type.as_deref() == Some("Focus");
            let focus = is_focus.then(|| format!("{slot}: {label}"));
            let bonus = match item_type.as_deref() {
                Some("Focus") if in_use => Some("EffectOfBonusesFromFocus"),
                Some("Quiver") if in_use => Some("EffectOfBonusesFromQuiver"),
                Some("Amulet") if top => Some("EffectOfBonusesFromAmulet"),
                _ => None,
            };
            items.insert(
                id,
                ItemInfo {
                    label,
                    has_defence: d[..4].iter().any(|x| *x > 0),
                    weapon_set: if top { set } else { None },
                    weapon,
                    hand: if top { hand } else { 0 },
                    bonus_slot: match (top, slot.as_str()) {
                        (true, "Ring") => Some("Ring 1"),
                        (true, "Ring2") => Some("Ring 2"),
                        (true, "Ring3") => Some("Ring 3"),
                        (true, "Amulet") => Some("Amulet"),
                        _ => None,
                    },
                    focus,
                    bonus,
                    slot: top.then(|| slot.clone()),
                },
            );
        }
        // Itens socketed (abyss jewels) herdam o set do pai.
        let parents: Vec<(String, Option<String>)> = {
            let mut st = conn.prepare_cached("SELECT item_id, parent_item_id FROM character_items WHERE game = ?1 AND character = ?2 AND parent_item_id IS NOT NULL").map_err(|e| e.to_string())?;
            let r = st
                .query_map((game, name), |r| Ok((r.get(0)?, r.get(1)?)))
                .map_err(|e| e.to_string())?;
            r.collect::<Result<_, _>>().map_err(|e| e.to_string())?
        };
        // "per Socket filled": Multiplier:RunesSocketedIn{SlotName} = nº de
        // runas/soul cores/idols no item (CalcSetup: sockets ocupados).
        let filled: Vec<(String, f64)> = conn
            .prepare_cached("SELECT host_item_id, COUNT(*) FROM character_socketed WHERE game = ?1 AND character = ?2 AND kind NOT IN ('gem', 'support') GROUP BY host_item_id")
            .and_then(|mut st| st.query_map((game, name), |r| Ok((r.get(0)?, r.get(1)?)))?.collect())
            .unwrap_or_default();
        for (host, n) in filled {
            *db.multipliers.entry(format!("RunesSocketedIn{host}")).or_default() += n;
        }
        for (child, parent) in parents {
            let set = parent
                .as_ref()
                .and_then(|p| items.get(p))
                .and_then(|p| p.weapon_set);
            if let Some(it) = items.get_mut(&child) {
                it.weapon_set = set;
            }
        }
    }
    // Ponto 2 (price check vs item equipado): itens sintéticos injetados via
    // `added` (owner_type "item", ex. "pricecheck") não existem em
    // character_items → sem um ItemInfo, o loop de linhas salta-os (continue no
    // `items.get`). Registamos um ItemInfo neutro: os mods entram como globais
    // (a defesa/dano-base do próprio item não são modelados nesta comparação).
    for (ot, id, _, _, _, _) in &added.rows {
        if ot == "item" && !items.contains_key(id) {
            // Item sintético (price check): herda o bonus_slot/bonus do slot
            // que vai ocupar, pra que o multiplicador de bónus de anéis/amuleto
            // o escale igual ao item removido (ver `Extra::item_slot`).
            let bonus_slot = match added.item_slot.as_deref() {
                Some("Ring") => Some("Ring 1"),
                Some("Ring2") => Some("Ring 2"),
                Some("Ring3") => Some("Ring 3"),
                Some("Amulet") => Some("Amulet"),
                _ => None,
            };
            let bonus = (added.item_slot.as_deref() == Some("Amulet"))
                .then_some("EffectOfBonusesFromAmulet");
            items.insert(
                id.clone(),
                ItemInfo {
                    label: id.clone(),
                    has_defence: false,
                    weapon_set: None,
                    weapon: None,
                    hand: 0,
                    bonus_slot,
                    focus: None,
                    bonus,
                    slot: added.item_slot.clone(),
                },
            );
        }
    }
    let flask_or_off: std::collections::HashSet<String> = {
        let mut st = conn
            .prepare_cached("SELECT item_id FROM character_items WHERE game = ?1 AND character = ?2 AND (slot IN ('Flask') OR container = 'skills')")
            .map_err(|e| e.to_string())?;
        let r = st
            .query_map((game, name), |r| r.get(0))
            .map_err(|e| e.to_string())?;
        r.collect::<Result<_, _>>().map_err(|e| e.to_string())?
    };

    // Nodes por weapon set (PoE2).
    let node_set: HashMap<String, i64> = {
        let mut st = conn
            .prepare_cached("SELECT node_id, weapon_set FROM character_passives WHERE game = ?1 AND character = ?2 AND weapon_set IS NOT NULL")
            .map_err(|e| e.to_string())?;
        let r = st
            .query_map((game, name), |r| {
                Ok((r.get::<_, i64>(0)?.to_string(), r.get::<_, i64>(1)?))
            })
            .map_err(|e| e.to_string())?;
        r.collect::<Result<_, _>>().map_err(|e| e.to_string())?
    };
    let node_names = node_names_cached(game_db, game)?;

    // Todas as linhas da personagem.
    let mut stmt = conn
        .prepare_cached(
            r#"SELECT owner_type, owner_id, kind, text, template, "values" FROM character_mod_lines
               WHERE game = ?1 AND character = ?2 AND active = 1 ORDER BY owner_type, owner_id, line_index"#,
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map((game, name), |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, String>(5)?,
            ))
        })
        .map_err(|e| e.to_string())?;
    // Efeito dos nodes no raio duma jewel ("increased Effect of Small Passive
    // Skills in Radius", marcado no link): mods escalados como ScaleAddList.
    // Idem pra jewel encaixada num node que aumenta o efeito da jewel
    // ("increased Effect of bonuses gained from Socketed Jewel"): todos os
    // mods do item escalam (`flags.jewel_effect`, marcado no link).
    let owner_effect: HashMap<(String, String), f64> = conn
        .prepare_cached(
            "SELECT DISTINCT owner_type, owner_id, json_extract(flags, '$.node_effect') FROM character_mod_lines WHERE game = ?1 AND character = ?2 AND owner_type = 'node' AND json_extract(flags, '$.node_effect') IS NOT NULL
             UNION SELECT DISTINCT owner_type, owner_id, json_extract(flags, '$.jewel_effect') FROM character_mod_lines WHERE game = ?1 AND character = ?2 AND owner_type = 'item' AND json_extract(flags, '$.jewel_effect') IS NOT NULL",
        )
        .and_then(|mut st| st.query_map((game, name), |r| Ok(((r.get::<_, String>(0)?, r.get::<_, String>(1)?), r.get::<_, f64>(2)?))).map(|r| r.flatten().collect()))
        .unwrap_or_default();
    let mut lines_used = 0;
    // (slot do PoB, índice do mod) dos mods de anéis/amuleto.
    let mut slot_mods: Vec<(&'static str, usize)> = vec![];
    let mut pending: Vec<(std::ops::Range<usize>, Ignored)> = vec![];
    let mut rows: Vec<(String, String, String, String, String, String)> =
        rows.collect::<Result<_, _>>().map_err(|e| e.to_string())?;
    if !added.rows.is_empty() {
        // Mesma ordem do SQL (owner_type, owner_id; sort estável mantém a
        // ordem das linhas de cada fonte).
        rows.extend(added.rows.iter().cloned());
        rows.sort_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));
    }
    // Keystones alocados: o PoB junta um mod com o NOME do keystone
    // (PassiveTree.lua `keystoneMod` + CalcSetup `mergeKeystones`) — ex.
    // "Hollow Palm Technique" → Condition:HaveHollowPalmTechnique.
    let tree_version = conn
        .query_row_c(
            "SELECT tree_version FROM character_link_status WHERE game = ?1 AND character = ?2",
            (game, name),
            |r| r.get::<_, Option<String>>(0),
        )
        .ok()
        .flatten();
    if let Some(tv) = tree_version {
        let mut ids: Vec<i64> = conn
            .prepare_cached("SELECT node_id FROM character_passives WHERE game = ?1 AND character = ?2")
            .and_then(|mut st| st.query_map((game, name), |r| r.get(0)).map(|r| r.flatten().collect()))
            .unwrap_or_default();
        ids.extend(added.nodes.iter().copied().filter(|n| !ids.contains(n)).collect::<Vec<_>>());
        for id in ids {
            let ks: Option<String> = game_db
                .query_row_c(
                    "SELECT name FROM passive_nodes WHERE game = ?1 AND tree_version = ?2 AND node_id = ?3 AND node_type = 'keystone'",
                    (game, &tv, id),
                    |r| r.get(0),
                )
                .ok();
            if let Some(n) = ks.filter(|n| effects.contains_key(n)) {
                rows.push(("node".into(), id.to_string(), "passive".into(), n.clone(), n, "[]".into()));
            }
        }
    }
    // Linhas "Bonded:" das runas só contam com o nó que dá `CanUseBonded`
    // ("Gain the benefits of Bonded modifiers on Runes and Idols") —
    // CalcSetup.lua `canUseBonded`.
    let can_use_bonded = rows.iter().any(|r| {
        r.0 == "node"
            && node_set.get(&r.1).map_or(true, |s| *s == weapon_set)
            && effects
                .get(&r.4)
                .is_some_and(|(_, effs)| effs.iter().any(|e| e.name == "CanUseBonded"))
    });
    // Item com "Idols socketed in this item gain the benefits of their Bonded
    // modifiers" (Item.lua `socketedIdolsUseBondedModifiers`): as linhas
    // Bonded dos Idols nele contam, mesmo sem o nó.
    let shape = |s: &str| {
        let re = regex::Regex::new(r"\(?[+-]?\d+(\.\d+)?(-\d+(\.\d+)?\)?)?").unwrap();
        re.replace_all(s.trim_start_matches("Bonded:").trim(), "#").to_string()
    };
    let idol_bonded: HashMap<String, Vec<String>> = rows
        .iter()
        .filter(|r| r.0 == "item" && r.3.contains("Idols socketed in this item gain the benefits of their Bonded modifiers"))
        .map(|r| {
            let names: Vec<String> = conn
                .prepare_cached("SELECT name FROM character_socketed WHERE game = ?1 AND character = ?2 AND host_item_id = ?3")
                .and_then(|mut st| st.query_map((game, name, &r.1), |x| x.get(0)).map(|x| x.flatten().collect()))
                .unwrap_or_default();
            let lines: Vec<String> = names
                .iter()
                .flat_map(|n| {
                    game_db
                        .prepare_cached(
                            "SELECT l.description FROM mod_runes m JOIN mod_rune_stat_lines l ON l.rune_id = m.id
                             WHERE m.game = ?1 AND m.rune_name = ?2 AND m.rune_type = 'Idol' AND l.bonded = 1",
                        )
                        .and_then(|mut st| st.query_map((game, n), |x| x.get::<_, String>(0)).map(|x| x.flatten().collect::<Vec<_>>()))
                        .unwrap_or_default()
                })
                .map(|d| shape(&d))
                .collect();
            (r.1.clone(), lines)
        })
        .collect();
    for (owner_type, owner_id, kind, text, template, values) in rows {
        // Contribuição %: exclui as linhas desta fonte (item/nó) p/ o diff.
        if is_excluded(exclude, &owner_type, &owner_id, &kind) {
            continue;
        }
        if owner_type == "quest" && !quest_overridden.is_empty() {
            let key = config::quest_line_key(&text);
            if let Some(i) = quest_overridden.iter().position(|l| *l == key) {
                quest_overridden.swap_remove(i);
                continue;
            }
        }
        let idol_ok = kind == "bonded"
            && idol_bonded.get(&owner_id).is_some_and(|l| l.contains(&shape(&text)));
        if kind == "bonded" && !can_use_bonded && !idol_ok {
            if owner_type == "item" {
                inactive_bonded.push((owner_id.clone(), text.clone()));
            }
            ignored.push(Ignored {
                source: items.get(&owner_id).map_or(owner_id.clone(), |i| i.label.clone()),
                text,
                reason: "Bonded: only counts with the \"Gain the benefits of Bonded modifiers\" node in the tree".into(),
            });
            continue;
        }
        let values: Vec<f64> = serde_json::from_str(&values).unwrap_or_default();
        let effect = owner_effect.get(&(owner_type.clone(), owner_id.clone())).copied();
        let mut item_weapon: Option<(&JsonValue, u8)> = None;
        let mut item_hand = 0;
        let (source, local_defence) = match owner_type.as_str() {
            "item" => {
                if flask_or_off.contains(&owner_id) {
                    continue;
                }
                let Some(it) = items.get(&owner_id) else {
                    continue;
                };
                if it.weapon_set.is_some_and(|s| s != weapon_set) {
                    continue;
                }
                // Também runas/enchants: "Adds # to # Chaos Damage" duma runa na
                // arma já está no dano que a API dá.
                item_weapon = it.weapon.as_ref().map(|w| (w, it.hand));
                item_hand = it.hand;
                // Defesas % (também de runas: "36% increased Armour, Evasion
                // and Energy Shield") são locais — já estão nas do item.
                (it.label.clone(), it.has_defence)
            }
            "node" => {
                if node_set.get(&owner_id).is_some_and(|s| *s != weapon_set) {
                    continue;
                }
                let n = owner_id
                    .parse::<i64>()
                    .ok()
                    .and_then(|id| node_names.get(&id).cloned())
                    .unwrap_or(owner_id.clone());
                (format!("Passive: {n}"), false)
            }
            "quest" => ("Quest rewards".to_string(), false),
            // Jewel de raio: "Passive Skills in Radius also grant" (expandido no link).
            // "<jewel>@set<N>": nodes dum weapon set — só contam nesse set.
            "radius" => {
                let (jewel, set) = match owner_id.split_once("@set") {
                    Some((j, n)) => (j, n.parse::<i64>().ok()),
                    // "<jewel>@radius": linhas extra de `radius_transform`.
                    None => (owner_id.split('@').next().unwrap_or(owner_id.as_str()), None),
                };
                if set.is_some_and(|n| n != weapon_set) {
                    continue;
                }
                (items.get(jewel).map_or("Jewel".into(), |i| format!("{} (raio)", i.label)), false)
            }
            _ => (owner_type.clone(), false),
        };
        let Some((status, effs)) = effects.get(&template) else {
            ignored.push(Ignored {
                source,
                text,
                reason: "no stat line in the game DB".into(),
            });
            continue;
        };
        if !matches!(status.as_str(), "ok" | "fixed") {
            ignored.push(Ignored {
                source,
                text,
                reason: format!("PoB: {status}"),
            });
            continue;
        }
        let mut used = false;
        let mut skipped: Vec<String> = vec![];
        let first_flagged = db.mods.len();
        let mut flagged = false;
        // Condições dos mods guardados (pra razão, se nenhum chegar a contar).
        let mut conds: Vec<String> = vec![];
        let mut names: Vec<String> = vec![];
        for e in effs {
            if MARKERS.contains(&e.name.as_str()) {
                continue;
            }
            if e.name == "ExtraSupport" && e.kind == "LIST" {
                let item = (owner_type == "item").then_some(owner_id.clone());
                let socketed = e.tags.as_array().into_iter().flatten().any(|t| t["type"] == "SocketedIn");
                match (e.value["skillId"].as_str(), eval(&e.value["level"], &values)) {
                    (Some(id), Some(level)) if !socketed || item.is_some() => {
                        item_supports.push(skills::ItemSupport { item: if socketed { item } else { None }, skill_id: id.to_string(), level: level as i64, source: source.clone() });
                        used = true;
                    }
                    _ => skipped.push("condition not supported yet".into()),
                }
                continue;
            }
            // ModParser `ExtraSkill`: só as disparadas (curse on hit / on
            // block) de items; "Grants Level X Skill" vem nas skills da API.
            // Nota: "Enemies you Kill Explode" (ExplodeMod/CanExplode) ainda
            // não tem cálculo — fica nas linhas ignoradas.
            if e.name == "ExtraSkill" && e.kind == "LIST" {
                let id = e.value["skillId"].as_str();
                let level = eval(&e.value["level"], &values).unwrap_or(1.);
                let triggered = e.value["triggered"].as_bool() == Some(true);
                let plain_tags = e.tags.as_array().map_or(true, |a| a.is_empty());
                match (id, owner_type.as_str()) {
                    (Some(id), "item") if triggered && plain_tags && e.value.get("itemRequirement").is_none() => {
                        item_skills.push(skills::ItemSkill {
                            item: Some(owner_id.clone()),
                            slot: items.get(&owner_id).and_then(|i| i.slot.clone()),
                            skill_id: id.to_string(),
                            level: level as i64,
                            source: source.clone(),
                        });
                        used = true;
                    }
                    _ => skipped.push("condition not supported yet".into()),
                }
                continue;
            }
            // ModParser `ExplodeMod` (+ o marcador `CanExplode`): chance (com
            // as condições da linha) num mod próprio por fonte; o dano é a
            // skill `EnemyExplode` (calc_skills `Explode`).
            if e.name == "CanExplode" {
                used = true;
                continue;
            }
            if e.name == "ExplodeMod" && e.kind == "LIST" {
                let item = (owner_type == "item").then_some(owner_id.as_str());
                let parsed = (|| {
                    let tags = mods::resolve_tags(&e.tags, &values, item, item_hand)?;
                    if mods::unsupported_tag(&tags).is_some() {
                        return None;
                    }
                    let amount = eval(&e.value["amount"], &values)?;
                    let chance = eval(&e.value["chance"], &values).unwrap_or(1.);
                    Some((tags, amount, chance, e.value["type"].as_str()?.to_string()))
                })();
                match parsed {
                    Some((tags, amount, chance, dtype)) => {
                        let key = format!("ExplodeChance:{}", explodes.len());
                        db.add_tagged(&key, "BASE", chance, &source, 0, 0, 0, tags);
                        explodes.push(skills::Explode { key, amount, dtype, source: source.clone() });
                        used = true;
                    }
                    None => skipped.push("condition not supported yet".into()),
                }
                continue;
            }
            if e.name == "GemProperty" && e.kind == "LIST" {
                let item = (owner_type == "item").then_some(owner_id.as_str());
                match gem_prop(e, &values, item, &source) {
                    Some(p) => {
                        gem_props.push(p);
                        used = true;
                    }
                    None => skipped.push("condition not supported yet".into()),
                }
                continue;
            }
            // "you and Allies in your Presence have X" (ExtraAura, CalcPerform
            // "Check for extra auras") e "Enemies ... have X" (EnemyModifier):
            // o mod de dentro vai pra ti / pro inimigo, com as condições da
            // linha. Só pra aliados (onlyAllies) não conta.
            if e.kind == "LIST" && matches!(e.name.as_str(), "ExtraAura" | "EnemyModifier") {
                let inner = &e.value["mod"];
                let item = (owner_type == "item").then_some(owner_id.as_str());
                let parsed = (|| {
                    if e.value["onlyAllies"].as_bool() == Some(true) {
                        return None;
                    }
                    let mut tags = mods::resolve_tags(&e.tags, &values, item, item_hand)?;
                    tags.extend(mods::resolve_tags(&inner["tags"], &values, item, item_hand)?);
                    if mods::unsupported_tag(&tags).is_some() {
                        return None;
                    }
                    let kind = inner["type"].as_str()?.to_string();
                    let v = if kind == "FLAG" { 1. } else { eval(&inner["value"], &values)? };
                    Some((inner["name"].as_str()?.to_string(), kind, v, tags))
                })();
                match parsed {
                    Some((n, kind, v, tags)) => {
                        let fl = inner["flags"].as_i64().unwrap_or(0);
                        let kw = inner["keywordFlags"].as_i64().unwrap_or(0);
                        if e.name == "EnemyModifier" {
                            if let Some(en) = db.enemy.as_deref_mut() {
                                en.add_tagged(&n, &kind, v, &source, fl, kw, 0, tags);
                            }
                        } else {
                            db.add_tagged(&n, &kind, v, &source, fl, kw, 0, tags);
                        }
                        used = true;
                    }
                    None => skipped.push("ally-only aura or condition not supported yet".into()),
                }
                continue;
            }
            // Mods locais de defesa do item já estão nas defesas do item.
            if local_defence
                && DEFENCE_NAMES.contains(&e.name.as_str())
                && !e
                    .tags
                    .as_array()
                    .is_some_and(|a| a.iter().any(|t| t["type"] == "Global"))
            {
                used = true;
                continue;
            }
            // Mods locais de arma/escudo (Item.lua `calcLocal`: flags exatas,
            // sem keywords nem tags) — já estão no dano/crit/APS/block do item.
            let no_tags = e.tags.as_array().map_or(true, |a| a.is_empty());
            let mut hand = 0;
            if let (Some((w, h)), true) = (item_weapon, no_tags && e.keyword_flags == 0) {
                let n = e.name.as_str();
                let is_weapon = w.get("AttackRate").is_some();
                let damage_base = ["Physical", "Fire", "Cold", "Lightning", "Chaos"]
                    .iter()
                    .any(|t| n == format!("{t}Min") || n == format!("{t}Max"));
                let local = (is_weapon
                    && e.flags == 0
                    && ((damage_base && e.kind == "BASE")
                        || (n == "PhysicalDamage" && e.kind == "INC")
                        || n.starts_with("Local")
                        || n == "CritChance"))
                    || (is_weapon && n == "Speed" && e.kind == "INC" && e.flags == mf::ATTACK)
                    || (w.get("BlockChance").is_some() && n == "BlockChance" && e.flags == 0);
                if local {
                    used = true;
                    continue;
                }
                // Accuracy / crit multi da arma: só pros ataques dessa mão.
                if is_weapon && e.flags == 0 && (n == "Accuracy" || n == "CritMultiplier") {
                    hand = h;
                }
            }
            if !matches!(e.kind.as_str(), "BASE" | "INC" | "MORE" | "FLAG" | "OVERRIDE" | "MAX") {
                skipped.push("type not supported yet".into());
                continue;
            }
            let item = (owner_type == "item").then_some(owner_id.as_str());
            let (Some(tags), Some(mut v)) = (
                mods::resolve_tags(&e.tags, &values, item, item_hand),
                eval(&e.value, &values),
            ) else {
                skipped.push("non-numeric value".into());
                continue;
            };
            if let (true, Some(eff)) = (e.kind != "FLAG", effect) {
                v = mods::scale_mod_value(&e.name, &e.kind, v, 1. + eff / 100.);
            }
            if let Some(t) = mods::unsupported_tag(&tags) {
                skipped.push(format!("condition not supported yet: {t}"));
                continue;
            }
            let conditional = tags
                .iter()
                .any(|t| !matches!(t["type"].as_str(), Some("Global" | "GlobalEffect")));
            if conditional {
                conds.push(mods::describe_tags(&tags));
            }
            let plain = !conditional
                && e.flags == 0
                && e.keyword_flags == 0
                && hand == 0
                && matches!(e.kind.as_str(), "BASE" | "INC" | "MORE");
            if let Some(bs) = item.and_then(|i| items.get(i)).and_then(|i| i.bonus_slot) {
                slot_mods.push((bs, db.mods.len()));
            }
            db.add_tagged(&e.name, &e.kind, v, &source, e.flags, e.keyword_flags, hand, tags);
            // Decide-se no fim pelo `used` (algum cálculo leu o mod) — assim
            // mods que ainda não calculamos (ex. DamageGainAsChaos) aparecem.
            flagged = true;
            if plain && !names.contains(&e.name) {
                names.push(e.name.clone());
            }
        }
        if used {
            lines_used += 1;
        } else if flagged {
            // Decide-se no fim: conta se algum contexto (ataque/feitiço) o usou.
            pending.push((
                first_flagged..db.mods.len(),
                Ignored {
                    source,
                    text,
                    reason: match conds.iter().find(|c| !c.is_empty()) {
                        Some(c) => format!("condition: {c}"),
                        None if !names.is_empty() => format!("no calculation uses it yet: {}", names.join(", ")),
                        None => "only for certain skills".into(),
                    },
                },
            ));
        } else if let Some(r) = skipped.first() {
            ignored.push(Ignored {
                source,
                text,
                reason: r.to_string(),
            });
        }
    }

    // ---- Charms (CalcPerform.lua): slots = soma das fontes (bases + mods
    // `CharmLimit` BASE: cinto, quests, passivas, items), cortada pelo máximo
    // do jogo (game DB); EmptyCharms = slots − charms equipados (o PoB conta
    // os ativos; aqui os equipados, como o jogo). ----
    let charm_slots_out = {
        let mut sources = std::mem::take(&mut charm_base_sources);
        sources.extend(
            db.breakdown(&["CharmLimit"])
                .into_iter()
                .filter(|b| b.mod_type == "BASE")
                .map(|b| charms::CharmSlotSource { source: b.source, value: b.value }),
        );
        let over = db.override_c("CharmLimit", GLOBAL);
        // Sem fontes nem charms (ex. PoE1) não há charm slots: o máximo só se
        // pede à game DB quando conta.
        let relevant = charms > 0. || sources.iter().any(|s| s.value != 0.);
        let max = if relevant { c.k("exilepanelConstants", "CharmSlotsMax") } else { 0. };
        let out = charms::charm_slots(sources, over, max, charms);
        db.set_stat("CharmLimit", out.total);
        db.set_stat("EmptyCharms", out.empty);
        db.set_stat("CharmsEquipped", out.occupied);
        if charms > 0. {
            db.conditions.insert("UsingCharm".into(), true);
        }
        relevant.then_some(out)
    };

    // ---- "X% increased bonuses gained from Equipped Rings and Amulets" ----
    // (CalcPerform.lua: anéis = mods BASE/INC agrupados por parâmetros e
    // escalados; CalcSetup.lua: amuleto = cada mod escalado; ScaleAddMod
    // corta a inteiro). Mods SocketedIn ficam de fora. O amuleto não entra
    // aqui (CalcPerform: `slot ~= "Amulet"`): o PoB escala-o uma só vez no
    // CalcSetup — o "Focus / Quiver / Amulet" abaixo.
    for bs in ["Ring 1", "Ring 2", "Ring 3"] {
        let eff = db.sum("INC", &[&format!("EffectOfBonusesFrom{bs}")]) / 100.;
        if eff <= 0. {
            continue;
        }
        let label = if bs == "Amulet" { "amuleto" } else { "anel" };
        let source = format!("{}% {label} bonus ({bs})", round1(eff * 100.));
        let mut extra: Vec<mods::Mod> = vec![];
        for (_, i) in slot_mods.iter().filter(|(s, _)| *s == bs) {
            let m = &db.mods[*i];
            if !matches!(m.kind.as_str(), "BASE" | "INC" | "MORE")
                || m.tags.iter().any(|t| t["type"] == "SocketedIn")
            {
                continue;
            }
            let group = bs != "Amulet" && m.kind != "MORE";
            let same = |x: &mods::Mod| {
                x.name == m.name && x.kind == m.kind && x.flags == m.flags && x.keyword_flags == m.keyword_flags && x.hand == m.hand && x.tags == m.tags
            };
            match extra.iter_mut().find(|x| group && same(x)) {
                Some(x) => x.value += m.value,
                None => {
                    let mut c = m.clone();
                    c.source = source.clone();
                    c.used = Default::default();
                    extra.push(c);
                }
            }
        }
        for mut m in extra {
            m.value = ((m.value * eff * 100.).round() / 100.).trunc();
            if m.value != 0. {
                db.mods.push(m);
            }
        }
    }

    // ---- Condições das armas (CalcPerform.lua `doActorAttribsConditions`) ----
    {
        let mut set = |k: String| {
            db.conditions.insert(k, true);
        };
        let main = hands.iter().find(|h| h.0 == 1 && h.3.get("AttackRate").is_some());
        let off = hands.iter().find(|h| h.0 == 2);
        match off {
            Some(h) if h.3.get("AttackRate").is_none() => {
                if base_kind(game_db, game, &h.2).as_deref() == Some("Focus") {
                    set("UsingFocus".into());
                } else {
                    set("UsingShield".into());
                }
            }
            None => set("OffHandIsEmpty".into()),
            _ => {}
        }
        let mut weapons = 0;
        for h in [main, off.filter(|h| h.3.get("AttackRate").is_some())].into_iter().flatten() {
            let Some(kind) = base_kind(game_db, game, &h.2) else {
                continue;
            };
            let Some((_, one_hand, melee)) = weapon_type(game, &kind) else {
                continue;
            };
            weapons += 1;
            set(format!("Using{}", weapon_flag_name(&kind)));
            set("UsingMartialWeapon".into());
            if melee {
                set("UsingMeleeWeapon".into());
            }
            set(if one_hand { "UsingOneHandedWeapon" } else { "UsingTwoHandedWeapon" }.into());
        }
        if main.is_none() {
            set("Unarmed".into());
        }
        if weapons == 2 {
            set("DualWielding".into());
        }
        for (slot, cond) in [("Helm", "UsingHelmet"), ("BodyArmour", "UsingBody Armour"), ("Gloves", "UsingGloves"), ("Boots", "UsingBoots")] {
            let used: bool = conn
                .query_row_c(
                    "SELECT EXISTS (SELECT 1 FROM character_items WHERE game = ?1 AND character = ?2 AND container = 'equipment' AND slot = ?3)",
                    (game, name, slot),
                    |r| r.get(0),
                )
                .unwrap_or(false);
            if used {
                set(cond.into());
            }
        }
    }

    // ---- Kalandra's Touch (CalcSetup.lua): "Reflects opposite Ring" — os
    // mods do outro anel contam outra vez (se não for também Kalandra).
    {
        // Ignora o item substituído (price check): a sua ItemInfo continua no
        // mapa (a exclusão só salta as linhas de mod), mas o anel que ocupa o
        // slot agora é o sintético — senão o espelho copiava o anel removido
        // (sem mods em db.mods) e o novo não era refletido.
        let ring = |b: &str| {
            items
                .iter()
                .find(|(id, i)| i.bonus_slot == Some(b) && !is_excluded(exclude, "item", id, ""))
                .map(|(_, i)| i)
        };
        for (k, other) in [("Ring 1", "Ring 2"), ("Ring 2", "Ring 1")] {
            let (Some(kal), Some(o)) = (ring(k), ring(other)) else { continue };
            if !kal.label.starts_with("Kalandra's Touch") || o.label.starts_with("Kalandra's Touch") {
                continue;
            }
            let src = format!("{} (reflete {})", kal.label, o.label);
            let copies: Vec<_> = db
                .mods
                .iter()
                .filter(|m| m.source == o.label && !m.tags.iter().any(|t| t["type"] == "SocketedIn"))
                .cloned()
                .collect();
            for mut m in copies {
                m.source = src.clone();
                db.mods.push(m);
            }
        }
    }

    // ---- Focus / Quiver / Amulet (CalcSetup.lua): "X% increased/reduced
    // bonuses gained from Equipped Focus/Quiver/Amulet" escala todos os mods
    // do item (Instruments of Power: Focus com Staff; Master Fletching).
    for n in ["EffectOfBonusesFromFocus", "EffectOfBonusesFromQuiver", "EffectOfBonusesFromAmulet"] {
        let mult = (1. + db.sum("INC", &[n]) / 100.) * db.more_c(&[n], GLOBAL);
        if mult != 1. {
            let sources: std::collections::HashSet<String> = items
                .values()
                .filter(|i| i.bonus == Some(n))
                .flat_map(|i| std::iter::once(i.label.clone()).chain(i.focus.clone()))
                .collect();
            // PoB: soma a lista escalada por (mult − 1) à original.
            for m in db.mods.iter_mut().filter(|m| m.kind != "FLAG" && sources.contains(&m.source)) {
                m.value += mods::scale_mod_value(&m.name, &m.kind, m.value, mult - 1.);
            }
        }
    }

    // ---- Atributos (CalcPerform.lua) ----
    let mut stats: HashMap<String, Stat> = HashMap::new();
    let put =
        |stats: &mut HashMap<String, Stat>, key: &str, value: f64, names: &[&str], db: &ModDb| {
            stats.insert(
                key.to_string(),
                Stat {
                    value,
                    breakdown: db.breakdown(names),
                },
            );
        };
    // CalcPerform.lua: `round(calcLib.val(modDB, stat))`.
    let attr = |db: &ModDb, a: &str| db.calc(&[a], &[a, "Attributes"], 0.).2.round();
    let (str_, dex, int) = (attr(&db, "Str"), attr(&db, "Dex"), attr(&db, "Int"));
    put(&mut stats, "Str", str_, &["Str", "Attributes"], &db);
    put(&mut stats, "Dex", dex, &["Dex", "Attributes"], &db);
    put(&mut stats, "Int", int, &["Int", "Attributes"], &db);
    for (k, v) in [("Str", str_), ("Dex", dex), ("Int", int)] {
        db.set_stat(k, v);
    }
    {
        let mut a = [str_, dex, int];
        a.sort_by(|x, y| y.total_cmp(x));
        for (k, v) in [
            ("TwoHighestAttributesEqual", a[0] == a[1]),
            ("DexHigherThanInt", dex > int),
            ("StrHigherThanInt", str_ > int),
            ("IntHigherThanDex", int > dex),
            ("StrHigherThanDex", str_ > dex),
            ("IntHigherThanStr", int > str_),
            ("DexHigherThanStr", dex > str_),
            ("StrHighestAttribute", str_ >= dex && str_ >= int),
            ("IntHighestAttribute", int >= str_ && int >= dex),
            ("DexHighestAttribute", dex >= str_ && dex >= int),
            ("IntSingleHighestAttribute", int > str_ && int > dex),
            ("DexSingleHighestAttribute", dex > str_ && dex > int),
        ] {
            db.conditions.insert(k.into(), v);
        }
    }
    db.set_stat("LowestAttribute", str_.min(dex).min(int));
    // CalcPerform "Special case for Devotion": output.Devotion = soma BASE
    // (pros "per # Devotion" / "at least # Devotion").
    let devotion = db.sum("BASE", &["Devotion"]);
    db.set_stat("Devotion", devotion);
    if devotion > 0. {
        stats.insert("Devotion".into(), Stat { value: devotion, breakdown: db.breakdown(&["Devotion"]) });
    }
    // Presence / Surrounded (CalcPerform.lua `calcBuffRadius`): raio vs
    // distância do inimigo (Configuração); Surrounded sozinho só se o mínimo
    // de inimigos baixar a 1 ("Require 5 fewer enemies to be Surrounded").
    {
        let radius = |db: &ModDb, key: &str, base: f64| {
            let r = format!("{key}Radius");
            let a = format!("{key}Area");
            let scaled = db.override_c(&r, GLOBAL).unwrap_or(
                (base + db.sum("BASE", &[&r])) * (1. + db.sum("INC", &[&r]) / 100.) * db.more_c(&[&r], GLOBAL),
            );
            let area = std::f64::consts::PI * scaled * scaled;
            let area = db.override_c(&a, GLOBAL).unwrap_or(area * (1. + db.sum("INC", &[&a]) / 100.) * db.more_c(&[&a], GLOBAL));
            (area / std::f64::consts::PI).sqrt().floor()
        };
        let dist = db.sum("BASE", &["Multiplier:enemyDistance"]).max(0.);
        let presence = radius(&db, "Presence", c.k("characterConstants", "base_presence_radius"));
        let surrounded = radius(&db, "Surrounded", c.k("misc", "SurroundedRadiusBase"));
        let min = (c.k("gameConstants", "BaseRequiredEnemiesToBeConsideredSurrounded") + db.sum("BASE", &["SurroundedMinimum"])).max(1.);
        db.conditions.insert("EnemyInPresence".into(), presence >= dist);
        if min == 1. && surrounded >= dist {
            db.conditions.insert("Surrounded".into(), true);
        }
    }
    // Mageblood "Mage's Legacies" (CalcPerform.lua `legacies`): cada "Legacy of
    // X" no cinto concede os efeitos dessa legacy, × (1 + duplicados ×
    // MagesLegacyEffect). Ex. Legacy of Silver = +30% Speed (cast/ataque).
    if db.flag("MagebloodEquipped", GLOBAL) {
        // Efeitos por legacy: valores de jogo (game DB, `exilepanelConstants.magesLegacies`:
        // {legacy: [[stat, tipo, valor], ...]}).
        let legacies: Vec<(String, Vec<(String, String, f64)>)> = c
            .ep_json("magesLegacies")
            .and_then(|v| v.as_object())
            .map(|o| {
                o.iter()
                    .map(|(name, eff)| {
                        let eff = eff
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(|e| Some((e[0].as_str()?.to_string(), e[1].as_str()?.to_string(), e[2].as_f64()?)))
                            .collect();
                        (name.clone(), eff)
                    })
                    .collect()
            })
            .unwrap_or_default();
        let present: Vec<(&[(String, String, f64)], f64)> = legacies
            .iter()
            .filter_map(|(name, eff)| {
                let stacks = db.sum("BASE", &[name]);
                (stacks > 0.).then_some((eff.as_slice(), stacks))
            })
            .collect();
        if !present.is_empty() {
            let dup: f64 = present.iter().map(|(_, s)| (s - 1.).max(0.)).sum();
            let global = 1. + dup * db.sum("INC", &["MagesLegacyEffect"]) / 100.;
            for (eff, _) in &present {
                for (stat, ty, value) in *eff {
                    db.add(stat, ty, (global * value).floor(), "Mageblood");
                }
            }
        }
    }
    db.add(
        "Accuracy",
        "BASE",
        c.accuracy_per_level * (lvl - 1.),
        "Level",
    );
    // CalcPerform.lua: os bónus inerentes dos atributos respeitam as flags
    // NoAttributeBonuses / No{Strength,Dexterity,Intelligence}AttributeBonuses
    // e os específicos (NoStrBonusToLife, NoDexBonusToEvasion, NoIntBonusToMana,
    // NoIntBonusToES — ex. Magebane, Iron Reflexes). Genérico.
    let no_all = db.flag("NoAttributeBonuses", GLOBAL);
    let bonus = |attr: &str, specific: &str| {
        !no_all && !db.flag(&format!("No{attr}AttributeBonuses"), GLOBAL) && (specific.is_empty() || !db.flag(specific, GLOBAL))
    };
    let (str_life, str_phys) = (bonus("Strength", "NoStrBonusToLife"), bonus("Strength", ""));
    let (dex_acc, dex_eva) = (bonus("Dexterity", ""), bonus("Dexterity", "NoDexBonusToEvasion"));
    let (int_mana, int_es) = (bonus("Intelligence", "NoIntBonusToMana"), bonus("Intelligence", "NoIntBonusToES"));
    // PoE2 (CalcPerform): DoubledInherentAttributeBonuses ×2 em todos os
    // bónus inerentes; HalvesLifeFromStrength = 1 Life por Str em vez de 2.
    let inherent = if game == "poe2" && db.flag("DoubledInherentAttributeBonuses", GLOBAL) { 2. } else { 1. };
    if dex_acc {
        db.add("Accuracy", "BASE", dex * c.accuracy_per_dex * inherent, "Dexterity");
    }
    db.add("CritMultiplier", "BASE", c.crit_multi_base, "Base");
    // CalcSetup: ailments de críticos têm +X% DoT multi de base (PoE1 50).
    if c.crit_ailment_dot_multi != 0. {
        db.add_tagged(
            "DotMultiplier",
            "BASE",
            c.crit_ailment_dot_multi,
            "Base",
            0,
            0,
            0,
            vec![serde_json::json!({"type": "Condition", "var": "CriticalStrike"})],
        );
    }
    if game == "poe2" {
        // CalcSetup.lua: bleed faz +100% (MORE) com o inimigo a mexer-se ou
        // com o bleed Aggravated (Crimson Assault, Configuração).
        db.add_tagged(
            "AilmentMagnitude",
            "MORE",
            c.k("exilepanelConstants", "bleed_moving_magnitude_more"),
            "Base",
            0,
            c.pob_flags.get("KeywordFlag:Bleed").copied().unwrap_or(0),
            0,
            vec![
                serde_json::json!({"type": "ActorCondition", "actor": "enemy", "varList": ["Moving", "BleedAggravated"]}),
                serde_json::json!({"type": "Condition", "var": "NoExtraBleedDamageToMovingEnemy", "neg": true}),
            ],
        );
        if str_life {
            let per = c.k("exilepanelConstants", "life_per_strength") / if db.flag("HalvesLifeFromStrength", GLOBAL) { 2. } else { 1. };
            db.add("Life", "BASE", str_ * per * inherent, "Strength");
        }
        if int_mana {
            db.add("Mana", "BASE", int * c.k("exilepanelConstants", "mana_per_intelligence") * inherent, "Intelligence");
        }
    } else {
        // Atributos por ponto de bónus (CalcPerform.lua do PoB1).
        let per = |k: &str| c.k("exilepanelConstants", k);
        if str_phys {
            db.add_full("PhysicalDamage", "INC", (str_ / per("strength_per_melee_physical_damage_inc")).floor(), "Strength", mf::MELEE, 0, 0);
        }
        if str_life {
            db.add("Life", "BASE", (str_ / per("strength_per_life")).floor(), "Strength");
        }
        if int_mana {
            db.add("Mana", "BASE", (int / per("intelligence_per_mana")).floor(), "Intelligence");
        }
        if dex_eva {
            db.add("Evasion", "INC", (dex / per("dexterity_per_evasion_inc")).floor(), "Dexterity");
        }
        if int_es {
            db.add("EnergyShield", "INC", (int / per("intelligence_per_energy_shield_inc")).floor(), "Intelligence");
        }
    }

    // ---- Formas (CalcPerform.lua: mainSkill Bear/Wolf/Wyvern) ----
    // Sem "main skill" nos stats da personagem: com "Currently Shapeshifted?"
    // ligado, a forma das skills que a personagem tem (urso primeiro).
    if game == "poe2" && db.condition("Shapeshifted", GLOBAL) {
        let types: Vec<String> = conn
            .prepare_cached("SELECT granted_effect_id FROM character_skills WHERE game = ?1 AND character = ?2 AND granted_effect_id IS NOT NULL")
            .and_then(|mut st| st.query_map((game, name), |r| r.get::<_, String>(0)).map(|r| r.flatten().collect::<Vec<_>>()))
            .unwrap_or_default()
            .iter()
            .filter_map(|id| {
                game_db
                    .query_row_c("SELECT skill_types FROM skills WHERE game = ?1 AND granted_effect_id = ?2", (game, id), |r| r.get::<_, Option<String>>(0))
                    .ok()
                    .flatten()
            })
            .collect();
        let has = |t: &str| types.iter().any(|x| x.contains(&format!("\"{t}\"")));
        if let Some(form) = ["Bear", "Wolf", "Wyvern"].into_iter().find(|f| has(f)) {
            add_form_mods(&mut db, form, &c);
        }
    }

    // ---- Nº de totens (CalcPerform `ActiveTotemLimit`): base + "+1 to maximum
    // number of Summoned Totems" (tree/items/skills). Ancestral Bond ("Your
    // Totem Limit is doubled") dobra o total — o PoB não o modela, mas o jogo
    // sim (vai além do PoB, validado vs jogo). Guardado global pra todas as
    // skills (o dano do totem = por-cast × cast rate × nº de totens).
    {
        let doubled: bool = conn
            .query_row_c(
                "SELECT 1 FROM character_mod_lines WHERE game = ?1 AND character = ?2 AND active = 1 AND text LIKE 'Your Totem Limit is doubled%' LIMIT 1",
                (game, name),
                |_| Ok(true),
            )
            .optional()
            .ok()
            .flatten()
            .unwrap_or(false);
        let base = c.k("characterConstants", "base_number_of_totems_allowed");
        let limit = (base + db.sum("BASE", &["ActiveTotemLimit", "ActiveBallistaLimit"]))
            * if doubled { 2. } else { 1. };
        db.multipliers.insert("TotemsSummoned".into(), limit);
        db.set_stat("TotemsSummoned", limit);
        if doubled {
            db.add("TotemLimitDoubled", "FLAG", 1., "Ancestral Bond");
        }
    }

    // ---- Charges (CalcPerform.lua "Initialize Charges"): nº da Configuração
    // (Condition:Use*Charges + override) entre mín. e máx. → Multiplier:*Charge
    // pros "per Power Charge". PoE1 tem ainda os efeitos base (CalcSetup.lua).
    {
        let k = |n: &str| c.k("characterConstants", n);
        let mut counts = HashMap::new();
        for ch in ["Power", "Frenzy", "Endurance"] {
            let max_n = format!("{ch}ChargesMax");
            let max = db
                .override_c(&max_n, GLOBAL)
                .unwrap_or(k(&format!("max_{}_charges", ch.to_lowercase())) + db.sum("BASE", &[&max_n]))
                .max(0.);
            let mut min = db.sum("BASE", &[&format!("{ch}ChargesMin")]).max(0.);
            if db.flag(&format!("Minimum{ch}ChargesIsMaximum{ch}Charges"), GLOBAL) {
                min = max;
            }
            let mut n = 0.;
            if db.flag(&format!("Condition:Use{ch}Charges"), GLOBAL) {
                n = db.override_c(&format!("{ch}Charges"), GLOBAL).unwrap_or(max);
            }
            n = n.max(min.min(max));
            if db.flag(&format!("HaveMaximum{ch}Charges"), GLOBAL) {
                n = max;
            }
            db.multipliers.insert(format!("{ch}Charge"), n);
            // PerStat lê os outputs ({ch}Charges, {ch}ChargesMax).
            db.set_stat(&format!("{ch}Charges"), n);
            db.set_stat(&format!("{ch}ChargesMax"), max);
            db.multipliers.insert(format!("Removable{ch}Charge"), (n - min).max(0.));
            if ch == "Power" {
                db.multipliers.insert("PowerChargeMax".into(), max);
            }
            counts.insert(ch, (n, max));
            if n > 0. {
                stats.insert(format!("{ch}Charges"), Stat { value: n, breakdown: vec![Contribution { source: format!("Configuration (max. {max})"), mod_type: "BASE".into(), value: n }] });
            }
        }
        let total: f64 = counts.values().map(|v| v.0).sum();
        db.multipliers.insert("TotalCharges".into(), total);
        db.set_stat("TotalCharges", total);
        if game == "poe1" {
            let mut add = |name: &str, kind: &str, key: &str, flags: i64, var: &str| {
                if let Some(v) = c.char_k.get(key).copied().filter(|v| *v != 0.) {
                    db.add_tagged(name, kind, v, "Base", flags, 0, 0, vec![serde_json::json!({"type": "Multiplier", "var": var})]);
                }
            };
            add("CritChance", "INC", "critical_strike_chance_+%_per_power_charge", 0, "PowerCharge");
            add("Speed", "INC", "base_attack_speed_+%_per_frenzy_charge", mf::ATTACK, "FrenzyCharge");
            add("Speed", "INC", "base_cast_speed_+%_per_frenzy_charge", mf::CAST, "FrenzyCharge");
            add("Damage", "MORE", "object_inherent_damage_+%_final_per_frenzy_charge", 0, "FrenzyCharge");
            add("PhysicalDamageReduction", "BASE", "physical_damage_reduction_%_per_endurance_charge", 0, "EnduranceCharge");
            add("ElementalDamageReduction", "BASE", "elemental_damage_reduction_%_per_endurance_charge", 0, "EnduranceCharge");
        }
    }

    // ---- Rage (CalcPerform.lua): stacks da Configuração (Multiplier:RageStack)
    // limitados ao máximo → RageEffect = 1% more dano de ataque (ou feitiço)
    // por stack + Multiplier:RageEffect/Rage pros "Every Rage also grants...".
    // Aqui ainda sem os buffs das skills (as defesas abaixo já leem o Rage);
    // `rage` volta a correr depois deles em `combat_buffs`, como o
    // `doActorMisc` do PoB (ex. Berserk: `RageEffect` INC).
    db.set_stat("BaseMaximumRage", c.k("gameConstants", "BaseMaximumRage"));
    if let Some((stacks, max, _)) = rage(&mut db) {
        stats.insert("Rage".into(), Stat { value: stacks, breakdown: vec![Contribution { source: format!("Configuration (max. {max})"), mod_type: "BASE".into(), value: stacks }] });
    }

    // ---- Conversões entre defesas/recursos (CalcDefence `resourceList`:
    // `{de}ConvertTo{para}` + `{de}GainAs{para}`, ex. Eldritch Battery:
    // EnergyShieldConvertToMana 100) — base convertida antes dos INC do destino.
    let res_bases: [(&str, &[&str]); 5] = [
        ("Armour", &["Armour", "ArmourAndEvasion", "ArmourAndEnergyShield"]),
        ("Evasion", &["Evasion", "ArmourAndEvasion", "EvasionAndEnergyShield"]),
        ("EnergyShield", &["EnergyShield", "ArmourAndEnergyShield", "EvasionAndEnergyShield"]),
        ("Life", &["Life"]),
        ("Mana", &["Mana"]),
    ];
    let mut conv_keep: HashMap<&str, f64> = HashMap::new();
    for (src, names) in res_bases {
        if db.flag(&format!("{src}CannotBeConverted"), GLOBAL) {
            continue;
        }
        let rates: Vec<(&str, f64, f64)> = res_bases
            .iter()
            .filter(|(d, _)| *d != src)
            .map(|(d, _)| (*d, db.sum("BASE", &[&format!("{src}ConvertTo{d}")]).min(100.), db.sum("BASE", &[&format!("{src}GainAs{d}")])))
            .filter(|(_, c, g)| c + g > 0.)
            .collect();
        if rates.is_empty() {
            continue;
        }
        let total: f64 = rates.iter().map(|r| r.1).sum();
        let factor = if total > 100. { 100. / total } else { 1. };
        let base = db.sum("BASE", names);
        for (dst, c, g) in rates {
            // "Gain X% of Maximum Life/Mana as Extra …" usa o pool FINAL
            // (feito depois de Life/Mana, abaixo); aqui só a conversão.
            let g = if matches!(src, "Life" | "Mana") { 0. } else { g };
            if c * factor + g <= 0. {
                continue;
            }
            let mut v = base * (c * factor + g) / 100.;
            if matches!(src, "Life" | "Mana") {
                v = v.round();
            }
            db.add(&format!("Extra{dst}"), "BASE", v, &format!("Conversion from {src}"));
        }
        conv_keep.insert(src, 1. - total.min(100.) / 100.);
    }
    let pool = |db: &ModDb, base_names: &[&str], inc_names: &[&str], key: &str| -> f64 {
        let base = db.sum("BASE", base_names) * conv_keep.get(key).copied().unwrap_or(1.) + db.sum("BASE", &[&format!("Extra{key}")]);
        (base * (1. + db.sum("INC", inc_names) / 100.) * db.more_c(inc_names, GLOBAL)).max(0.)
    };

    // Defesas por slot de armadura (PoB `<Stat>On<Slot>`), pros PerStat tipo
    // "+X to Y per Z Item Evasion/ES on Equipped <slot>" — Spectral Ward (ES
    // per evasão do body armour), Subterfuge Mask (evasão per ES do helmet).
    // ANTES dos Recursos: o PerStat lê estes stats ao computar Life/ES/Evasão.
    // Nome do slot = o do PoB (com espaço em "Body Armour"); valor = a defesa
    // final do item (como a GGG a dá), igual aos EvasionOnAllArmourItems.
    for (slot, pob) in [("Helm", "Helmet"), ("BodyArmour", "Body Armour"), ("Gloves", "Gloves"), ("Boots", "Boots")] {
        if let Ok((ar, ev, es)) = conn.query_row_c(
            "SELECT COALESCE(armour, 0), COALESCE(evasion, 0), COALESCE(energy_shield, 0) FROM character_items
             WHERE game = ?1 AND character = ?2 AND slot = ?3 AND parent_item_id IS NULL",
            (game, name, slot),
            |r| Ok((r.get::<_, f64>(0)?, r.get::<_, f64>(1)?, r.get::<_, f64>(2)?)),
        ) {
            db.set_stat(&format!("ArmourOn{pob}"), ar);
            db.set_stat(&format!("EvasionOn{pob}"), ev);
            db.set_stat(&format!("EnergyShieldOn{pob}"), es);
        }
    }

    // ---- Recursos ----
    let life = pool(&db, &["Life"], &["Life"], "Life").round();
    put(&mut stats, "Life", life, &["Life", "ExtraLife"], &db);
    let mana = pool(&db, &["Mana"], &["Mana"], "Mana").round();
    put(&mut stats, "Mana", mana, &["Mana", "ExtraMana"], &db);
    // CalcDefence: "Gain X% of Maximum Life/Mana as Extra Maximum …"
    // (`{Life,Mana}GainAs{dst}`) parte do máximo final, antes das defesas.
    for (src, total) in [("Life", life), ("Mana", mana)] {
        for dst in ["Armour", "Evasion", "EnergyShield", "Life", "Mana"] {
            if dst == src {
                continue;
            }
            let g = db.sum("BASE", &[&format!("{src}GainAs{dst}")]);
            if g > 0. {
                db.add(&format!("Extra{dst}"), "BASE", (total * g / 100.).floor(), &format!("Gain from maximum {src}"));
            }
        }
    }
    if game == "poe2" {
        let spirit = db.calc(&["Spirit"], &["Spirit"], 0.).2.round();
        put(&mut stats, "Spirit", spirit, &["Spirit"], &db);
    }

    // ---- Defesas (CalcDefence.lua; os INC globais aplicam-se à soma) ----
    // Mods só dum slot (tag SlotName: "70% increased Energy Shield from
    // Equipped Helmet"): o PoB calcula cada item com `slotCfg.slotName`, aqui
    // soma-se a diferença desse item: base × ((1+INC_slot)×MORE_slot −
    // (1+INC)×MORE), INC/MORE_slot = com os mods desse slot.
    let by_slot = |db: &mut ModDb, i: usize, names: &[&str], keep: f64| -> (f64, Vec<Contribution>) {
        let (mut extra, mut bd) = (0., vec![]);
        let global = (1. + db.sum("INC", names) / 100.) * db.more_c(names, GLOBAL);
        for (slot, d) in &slot_defences {
            if d[i] <= 0. {
                continue;
            }
            db.slot_name = Some(slot.to_string());
            let here = (1. + db.sum("INC", names) / 100.) * db.more_c(names, GLOBAL);
            if here != global {
                extra += d[i] * keep * (here - global);
                for (m, v) in db.of("INC", names, GLOBAL).chain(db.of("MORE", names, GLOBAL)) {
                    if m.tags.iter().any(|t| t["type"] == "SlotName") {
                        bd.push(Contribution { source: format!("{} ({slot})", m.source), mod_type: m.kind.clone(), value: v });
                    }
                }
            }
            db.slot_name = None;
        }
        (extra, bd)
    };
    let armour_names = ["Armour", "ArmourAndEvasion", "ArmourAndEnergyShield", "Defences"];
    let evasion_names = ["Evasion", "ArmourAndEvasion", "EvasionAndEnergyShield", "Defences"];
    let es_names = ["EnergyShield", "ArmourAndEnergyShield", "EvasionAndEnergyShield", "Defences"];
    let slot_armour = by_slot(&mut db, 0, &armour_names, 1.);
    let slot_evasion = by_slot(&mut db, 1, &evasion_names, 1.);
    let slot_es = by_slot(&mut db, 2, &es_names, conv_keep.get("EnergyShield").copied().unwrap_or(1.));
    let slot_ward = by_slot(&mut db, 3, &["Ward", "Defences"], 1.);
    let armour = (db.calc(&["Armour"], &armour_names, 0.).2 + slot_armour.0).round();
    put(&mut stats, "Armour", armour, &armour_names, &db);
    let evasion = (db.calc(&["Evasion"], &evasion_names, 0.).2 + slot_evasion.0).round();
    put(&mut stats, "Evasion", evasion, &evasion_names, &db);
    let es = (pool(&db, &["EnergyShield"], &es_names, "EnergyShield") + slot_es.0).max(0.).round();
    put(&mut stats, "EnergyShield", es, &es_names, &db);
    let ward = (db.calc(&["Ward"], &["Ward", "Defences"], 0.).2 + slot_ward.0).round();
    for (k, (_, bd)) in [("Armour", slot_armour), ("Evasion", slot_evasion), ("EnergyShield", slot_es)] {
        if let Some(st) = stats.get_mut(k) {
            st.breakdown.extend(bd);
        }
    }
    for (k, v) in [("Life", life), ("Mana", mana), ("Armour", armour), ("Evasion", evasion), ("EnergyShield", es), ("Ward", ward)] {
        db.set_stat(k, v);
    }
    if let Some(s) = stats.get("Spirit") {
        db.set_stat("Spirit", s.value);
    }
    if ward > 0. {
        put(&mut stats, "Ward", ward, &["Ward"], &db);
        if let Some(st) = stats.get_mut("Ward") {
            st.breakdown.extend(slot_ward.1);
        }
    }

    // ---- Resistências ----
    for (res, elemental) in [
        ("Fire", true),
        ("Cold", true),
        ("Lightning", true),
        ("Chaos", false),
    ] {
        let mut names = vec![format!("{res}Resist")];
        let mut max_names = vec![format!("{res}ResistMax")];
        if elemental {
            names.push("ElementalResist".into());
            max_names.push("ElementalResistMax".into());
        }
        let n: Vec<&str> = names.iter().map(String::as_str).collect();
        let mn: Vec<&str> = max_names.iter().map(String::as_str).collect();
        let max = db.sum("BASE", &mn).min(c.k("misc", "MaxResistCap"));
        let total = db.sum("BASE", &n);
        stats.insert(
            format!("{res}Resist"),
            Stat {
                value: total.min(max),
                breakdown: db.breakdown(&n),
            },
        );
        stats.insert(
            format!("{res}ResistTotal"),
            Stat {
                value: total,
                breakdown: vec![],
            },
        );
        stats.insert(
            format!("{res}ResistMax"),
            Stat {
                value: max,
                breakdown: db.breakdown(&mn),
            },
        );
        // Resistência acima do máximo (PoB `ResistOverCap`): o que se pode
        // perder sem a efectiva descer.
        stats.insert(
            format!("{res}ResistOverCap"),
            Stat {
                value: (total - max).max(0.),
                breakdown: vec![],
            },
        );
    }

    // ---- Recuperação (CalcDefence.lua "Regeneration" / "Energy Shield Recharge") ----
    db.add("ManaRegenPercent", "BASE", c.mana_regen_pct, "Base");
    for (res, pool) in [("Life", life), ("Mana", mana), ("EnergyShield", es)] {
        let (flat, pct) = (format!("{res}Regen"), format!("{res}RegenPercent"));
        let base = db.sum("BASE", &[&flat]) + pool * db.sum("BASE", &[&pct]) / 100.;
        let rate = format!("{res}RecoveryRate");
        let names = [flat.as_str(), rate.as_str()];
        let regen = base * (1. + db.sum("INC", &names) / 100.) * db.more_c(&names, GLOBAL);
        if regen > 0. || res != "EnergyShield" {
            // % do recurso aparece no tooltip já convertido em pontos/seg.
            let mut bd: Vec<Contribution> = db
                .breakdown(&[&pct])
                .into_iter()
                .map(|c| Contribution {
                    value: pool * c.value / 100.,
                    source: format!("{} ({}% /s)", c.source, round1(c.value)),
                    ..c
                })
                .collect();
            bd.extend(db.breakdown(&names));
            stats.insert(
                format!("{res}Regen"),
                Stat {
                    value: round1(regen),
                    breakdown: bd,
                },
            );
        }
    }
    if es > 0. {
        let names = ["EnergyShieldRecharge", "EnergyShieldRecoveryRate"];
        let base = es * c.es_recharge_pct / 100.;
        let recharge = base * (1. + db.sum("INC", &names) / 100.) * db.more_c(&names, GLOBAL);
        let mut bd = vec![Contribution {
            source: format!("{}% of maximum ES /s", round1(c.es_recharge_pct)),
            mod_type: "BASE".into(),
            value: base,
        }];
        bd.extend(db.breakdown(&names));
        stats.insert(
            "EnergyShieldRecharge".into(),
            Stat {
                value: round1(recharge),
                breakdown: bd,
            },
        );
        let delay = (c.es_recharge_delay + db.sum("BASE", &["EnergyShieldRechargeFaster"]))
            / (1. + db.sum("INC", &["EnergyShieldRechargeFaster"]) / 100.);
        let mut bd = vec![Contribution {
            source: "Base".into(),
            mod_type: "BASE".into(),
            value: c.es_recharge_delay,
        }];
        bd.extend(db.breakdown(&["EnergyShieldRechargeFaster"]));
        stats.insert(
            "EnergyShieldRechargeDelay".into(),
            Stat {
                value: (delay * 100.).round() / 100.,
                breakdown: bd,
            },
        );
    }

    // ---- Block (CalcDefence.lua; o block do escudo já vem com os locais) ----
    let shield_block: f64 = hands
        .iter()
        .filter_map(|h| h.3.get("BlockChance")?.as_f64())
        .sum();
    let block_base = shield_block + db.sum("BASE", &["BlockChance"]);
    if block_base > 0. {
        let block_max = (c.block_max + db.sum("BASE", &["BlockChanceMax"])).min(c.k("misc", "BlockChanceCap"));
        let total = (block_base
            * (1. + db.sum("INC", &["BlockChance"]) / 100.)
            * db.more_c(&["BlockChance"], GLOBAL))
        .round();
        let mut bd: Vec<Contribution> = hands
            .iter()
            .filter_map(|h| {
                Some(Contribution {
                    source: h.1.clone(),
                    mod_type: "BASE".into(),
                    value: h.3.get("BlockChance")?.as_f64()?,
                })
            })
            .collect();
        bd.extend(db.breakdown(&["BlockChance"]));
        // `output.BlockChance` do PoB, pros PerStat ("1% increased Damage per
        // 1% Chance to Block").
        db.set_stat("BlockChance", total.min(block_max));
        stats.insert(
            "Block".into(),
            Stat {
                value: total.min(block_max),
                breakdown: bd,
            },
        );
        stats.insert(
            "BlockTotal".into(),
            Stat {
                value: total,
                breakdown: vec![],
            },
        );
        stats.insert(
            "BlockMax".into(),
            Stat {
                value: block_max,
                breakdown: db.breakdown(&["BlockChanceMax"]),
            },
        );
    }

    // ---- Defesas extra / recuperação / charges (CalcDefence.lua,
    // CalcPerform.lua). O que depende do inimigo (redução de dano em %,
    // chance de deflect) fica pra Configuração do inimigo. ----
    let poe2 = game == "poe2";
    let put_val = |stats: &mut HashMap<String, Stat>, key: &str, value: f64, bd: Vec<Contribution>| {
        stats.insert(key.into(), Stat { value, breakdown: bd });
    };
    let base_line = |source: &str, value: f64| Contribution {
        source: source.into(),
        mod_type: "BASE".into(),
        value,
    };
    // Stun threshold = vida + BASE, × INC × MORE.
    {
        let names = ["StunThreshold"];
        let v = (life + db.sum("BASE", &names)) * (1. + db.sum("INC", &names) / 100.) * db.more_c(&names, GLOBAL);
        let mut bd = vec![base_line("Maximum life", life)];
        bd.extend(db.breakdown(&names));
        put_val(&mut stats, "StunThreshold", v.round(), bd);
    }
    // PoE2: ailment threshold = 50% da vida (CalcSetup.lua) + BASE.
    if poe2 {
        let names = ["AilmentThreshold"];
        let v = (life * 0.5 + db.sum("BASE", &names)) * (1. + db.sum("INC", &names) / 100.) * db.more_c(&names, GLOBAL);
        let mut bd = vec![base_line("50% of maximum life", life * 0.5)];
        bd.extend(db.breakdown(&names));
        put_val(&mut stats, "AilmentThreshold", v.round(), bd);
    }
    // Recoup: % do dano recebido recuperado em 8s, × velocidade de recuperação.
    for res in ["Life", "Mana", "EnergyShield"] {
        let n = format!("{res}Recoup");
        let base = db.sum("BASE", &[&n]);
        if base > 0. {
            let rate = format!("{res}RecoveryRate");
            let m = (1. + db.sum("INC", &[&rate]) / 100.) * db.more_c(&[&rate], GLOBAL);
            let mut bd = db.breakdown(&[&n]);
            bd.extend(db.breakdown(&[&rate]));
            put_val(&mut stats, &n, round1(base * m), bd);
        }
    }
    // PoE2 Deflection: BASE + (Evasion × EvasionGainAsDeflection + Armour ×
    // ArmourGainAsDeflection) / 100, × INC/MORE. Efeito base 40%.
    if poe2 {
        let gain_e = db.sum("BASE", &["EvasionGainAsDeflection"]);
        let gain_a = db.sum("BASE", &["ArmourGainAsDeflection"]);
        let flat = db.sum("BASE", &["DeflectionRating"]);
        if gain_e > 0. || gain_a > 0. || flat > 0. {
            let n = ["DeflectionRating"];
            let rating = flat + (evasion * gain_e / 100. + armour * gain_a / 100.) * (1. + db.sum("INC", &n) / 100.) * db.more_c(&n, GLOBAL);
            let mut bd = vec![];
            if gain_e > 0. {
                bd.push(base_line(&format!("{}% of evasion", round1(gain_e)), evasion * gain_e / 100.));
            }
            if gain_a > 0. {
                bd.push(base_line(&format!("{}% of armour", round1(gain_a)), armour * gain_a / 100.));
            }
            bd.extend(db.breakdown(&n));
            put_val(&mut stats, "DeflectionRating", rating.round(), bd);
            let eff = (40. + db.sum("BASE", &["DeflectEffect"])).clamp(0., 100.);
            let mut bd = vec![base_line("Base", 40.)];
            bd.extend(db.breakdown(&["DeflectEffect"]));
            put_val(&mut stats, "DeflectEffect", eff, bd);
        }
    }
    // % da armour que também conta contra cada tipo (o físico é 100%).
    for t in ["Fire", "Cold", "Lightning", "Chaos"] {
        let n = format!("ArmourAppliesTo{t}DamageTaken");
        let mut names = vec![n.as_str()];
        if t != "Chaos" {
            names.push("ArmourAppliesToElementalDamageTaken");
        }
        let v = db.sum("BASE", &names);
        if v > 0. {
            put_val(&mut stats, &format!("ArmourAppliesTo{t}"), v, db.breakdown(&names));
        }
    }
    // Charges (máx/mín) e Rage máxima.
    for ch in ["Power", "Frenzy", "Endurance"] {
        let max_n = format!("{ch}ChargesMax");
        let max = db
            .override_c(&max_n, GLOBAL)
            .unwrap_or(c.k("characterConstants", &format!("max_{}_charges", ch.to_lowercase())) + db.sum("BASE", &[&max_n]))
            .max(0.);
        let mut bd = vec![base_line("Base", c.k("characterConstants", &format!("max_{}_charges", ch.to_lowercase())))];
        bd.extend(db.breakdown(&[&max_n]));
        put_val(&mut stats, &max_n, max, bd);
        let min_n = format!("{ch}ChargesMin");
        let min = db.sum("BASE", &[&min_n]).min(max);
        if min > 0. {
            put_val(&mut stats, &min_n, min, db.breakdown(&[&min_n]));
        }
    }
    {
        let n = ["MaximumRage"];
        let rage_mods = db.sum("BASE", &n) != 0. || db.sum("BASE", &["RageRegen"]) > 0. || db.flag("Condition:CanGainRage", GLOBAL);
        if rage_mods || poe2 {
            let max = (30. + db.sum("BASE", &n)) * (1. + db.sum("INC", &n) / 100.) * db.more_c(&n, GLOBAL);
            let mut bd = vec![base_line("Base", 30.)];
            bd.extend(db.breakdown(&n));
            put_val(&mut stats, "MaximumRage", max.floor(), bd);
        }
    }
    // PoE1: spell suppression.
    if !poe2 {
        let n = ["SpellSuppressionChance"];
        let v = db.sum("BASE", &n);
        if v > 0. {
            put_val(&mut stats, "SpellSuppressionChance", v.min(100.), db.breakdown(&n));
            let e = db.sum("BASE", &["SpellSuppressionEffect"]);
            put_val(&mut stats, "SpellSuppressionEffect", 50. + e, db.breakdown(&["SpellSuppressionEffect"]));
        }
    }
    // PoE2 Thorns: dano físico de thorns (mods com ModFlag Thorns).
    if poe2 {
        const THORNS: i64 = 0x20;
        let cfg = Cfg { flags: THORNS, ..GLOBAL };
        let only = |kind: &str, n: &str| -> f64 {
            db.mods
                .iter()
                .filter(|m| m.kind == kind && m.name == n && m.flags & THORNS != 0)
                .filter_map(|m| {
                    let v = db.value(m, cfg)?;
                    m.used.set(true);
                    Some(v)
                })
                .sum()
        };
        let (min, max) = (only("BASE", "PhysicalMin"), only("BASE", "PhysicalMax"));
        if max > 0. {
            let inc = only("INC", "Damage") + only("INC", "PhysicalDamage");
            let k = 1. + inc / 100.;
            let bd = db
                .mods
                .iter()
                .filter(|m| m.flags & THORNS != 0 && m.kind == "INC" && db.value(m, cfg).is_some())
                .map(|m| Contribution { source: m.source.clone(), mod_type: "INC".into(), value: m.value })
                .chain(std::iter::once(base_line("Base damage (average)", (min + max) / 2.)))
                .collect();
            put_val(&mut stats, "ThornsMin", (min * k).round(), vec![]);
            put_val(&mut stats, "ThornsMax", (max * k).round(), bd);
        }
    }
    // Frascos e charms (CalcPerform.lua `calcFlaskRecovery`): valores do item
    // (já locais) × modificadores globais.
    let mut flasks: Vec<FlaskOut> = vec![];
    {
        let mut st = conn
            .prepare_cached("SELECT COALESCE(name, ''), COALESCE(base_type, ''), flask, x FROM character_items WHERE game = ?1 AND character = ?2 AND slot = 'Flask' AND container = 'equipment' AND parent_item_id IS NULL ORDER BY x")
            .map_err(|e| e.to_string())?;
        let rows = st
            .query_map((game, name), |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, Option<String>>(2)?)))
            .map_err(|e| e.to_string())?;
        let s = |k: &str, kind: &str| db.sum(kind, &[k]);
        let dur_inc = s("FlaskDuration", "INC");
        let rate_inc = s("FlaskRecoveryRate", "INC");
        for (iname, base, data) in rows.flatten() {
            let label = if iname.is_empty() { base.clone() } else { format!("{iname}, {base}") };
            let Some(f) = data.and_then(|d| serde_json::from_str::<JsonValue>(&d).ok()) else {
                stale_weapons = true;
                continue;
            };
            let g = |k: &str| f.get(k).and_then(|v| v.as_f64());
            let charm = f["kind"] == "charm";
            let mut out = FlaskOut {
                label,
                kind: if charm { "charm" } else { "flask" }.into(),
                ..Default::default()
            };
            if charm {
                let dur = g("Duration").map(|d| d * (1. + s("CharmDuration", "INC") / 100.));
                out.duration = dur.map(round2);
                out.charges_used = g("ChargesUsed").map(|c| (c * (1. + s("CharmChargesUsed", "INC") / 100.)).round());
            } else {
                for (res, key) in [("Life", "life"), ("Mana", "mana")] {
                    let (Some(amount), Some(dur)) = (g(res), g("Duration")) else {
                        continue;
                    };
                    let rec = format!("Flask{res}Recovery");
                    let rate = format!("Flask{res}RecoveryRate");
                    let total = amount * (1. + s(&rec, "INC") / 100.) * db.more_c(&[&rec], GLOBAL) * (1. + dur_inc / 100.);
                    let d = dur * (1. + dur_inc / 100.) / (1. + rate_inc / 100.) / (1. + s(&rate, "INC") / 100.);
                    let r = (total.round(), round2(d));
                    if key == "life" {
                        out.life = Some(r.0);
                    } else {
                        out.mana = Some(r.0);
                    }
                    out.duration = Some(r.1);
                }
                // Frascos de utilidade: "Lasts X Seconds" × FlaskDuration.
                if out.life.is_none() && out.mana.is_none() {
                    out.duration = g("Duration").map(|d| round2(d * (1. + dur_inc / 100.)));
                }
                out.charges_used = g("ChargesUsed").map(|c| (c * (1. + s("FlaskChargesUsed", "INC") / 100.)).round());
            }
            out.charges_max = g("ChargesMax");
            flasks.push(out);
        }
    }

    // ---- Ataque base por arma (CalcOffence.lua, sem skill: 100% do dano
    // da arma, sem conversões nem "gain as extra") ----
    let mut weapons: Vec<WeaponOut> = vec![];
    let main = hands
        .iter()
        .find(|h| h.0 == 1 && h.3.get("AttackRate").is_some());
    let off = hands
        .iter()
        .find(|h| h.0 == 2 && h.3.get("AttackRate").is_some());
    let unarmed = serde_json::json!({
        "Physical": [c.unarmed.2, c.unarmed.3], "CritChance": c.unarmed.1, "AttackRate": c.unarmed.0
    });
    // Hollow Palm Technique (CalcSetup.lua): sem nada nas mãos, ataca como
    // se tivesse uma Quarterstaff (`asThoughUsing Staff`).
    let hollow_palm = hands.is_empty() && db.flag("Condition:HaveHollowPalmTechnique", GLOBAL);
    if hollow_palm {
        db.conditions.insert("HollowPalm".into(), true);
    }
    // Facebreaker (CalcSetup.lua): sem nada nas mãos ataca como se tivesse
    // uma maça de uma mão; com `UseFacebreakerItemDamage` as skills de maça
    // usam o dano das luvas (Facebreaker{Tipo}Min/Max) em vez do desarmado.
    let as_mace = hands.is_empty() && db.flag("CanAttackAsOneHandMaceUnarmed", GLOBAL);
    let mace_weapon = (as_mace && db.flag("UseFacebreakerItemDamage", GLOBAL)).then(|| {
        let mut w = serde_json::json!({ "CritChance": c.unarmed.1, "AttackRate": c.unarmed.0 });
        for t in ["Physical", "Fire", "Cold", "Lightning", "Chaos"] {
            let lo = db.sum_c("BASE", &[&format!("Facebreaker{t}Min")], GLOBAL);
            let hi = db.sum_c("BASE", &[&format!("Facebreaker{t}Max")], GLOBAL);
            if hi > 0. {
                w[t] = serde_json::json!([lo, hi]);
            }
        }
        w
    });
    // Evasion/ES base dos items de armadura (CalcDefence.lua), pros PerStat
    // do Hollow Palm ("1% more Attack Speed per 75 Item Evasion...").
    if let Ok((ev, es)) = conn.query_row_c(
        "SELECT COALESCE(SUM(evasion), 0), COALESCE(SUM(energy_shield), 0) FROM character_items
         WHERE game = ?1 AND character = ?2 AND container = 'equipment' AND parent_item_id IS NULL
           AND slot IN ('Helm', 'BodyArmour', 'Gloves', 'Boots', 'Offhand', 'Offhand2')",
        (game, name),
        |r| Ok((r.get::<_, f64>(0)?, r.get::<_, f64>(1)?)),
    ) {
        db.set_stat("EvasionOnAllArmourItems", ev);
        db.set_stat("EnergyShieldOnAllArmourItems", es);
    }
    // Defesas por slot de arma (CalcDefence `ArmourOn<slot>`): "Weapon 1" = arma
    // principal do set ativo, "Weapon 2" = off-hand (escudo). Pros skills que
    // usam a armadura/evasão do escudo (ex. Raise Shield: dano por 15 de
    // shield armour/evasion).
    {
        let slots: [(&str, i64); 2] = if weapon_set == 2 {
            [("Weapon2", 1), ("Offhand2", 2)]
        } else {
            [("Weapon", 1), ("Offhand", 2)]
        };
        for (slot, i) in slots {
            if let Ok((ar, ev, wd, q)) = conn.query_row_c(
                "SELECT COALESCE(armour, 0), COALESCE(evasion, 0), COALESCE(ward, 0), COALESCE(quality, 0) FROM character_items
                 WHERE game = ?1 AND character = ?2 AND slot = ?3",
                (game, name, slot),
                |r| Ok((r.get::<_, f64>(0)?, r.get::<_, f64>(1)?, r.get::<_, f64>(2)?, r.get::<_, f64>(3)?)),
            ) {
                // CalcSetup: `QualityOn{slot}` / `QualityOnWeapon {i}` (ex. Shield
                // Shatter: dano por ponto de qualidade do escudo).
                if q > 0. {
                    db.multipliers.insert(format!("QualityOnWeapon {i}"), q);
                }
                if ar > 0. {
                    db.set_stat(&format!("ArmourOnWeapon {i}"), ar);
                }
                if ev > 0. {
                    db.set_stat(&format!("EvasionOnWeapon {i}"), ev);
                }
                if wd > 0. {
                    db.set_stat(&format!("WardOnWeapon {i}"), wd);
                }
                db.set_stat(&format!("LowestOfArmourAndEvasionOnWeapon {i}"), ar.min(ev));
            }
        }
    }
    let mut attack_hands: Vec<(u8, String, String, &JsonValue)> = vec![];
    match main {
        Some(h) => attack_hands.push((1, h.1.clone(), h.2.clone(), &h.3)),
        None => attack_hands.push((1, "Unarmed".into(), String::new(), &unarmed)),
    }
    if let Some(h) = off {
        attack_hands.push((2, h.1.clone(), h.2.clone(), &h.3));
    }
    let dual_wield = attack_hands.len() == 2;
    let mut hand_ctx: Vec<skills::HandCtx> = vec![];
    const TYPES: [(&str, i64); 5] = [
        ("Physical", kf::PHYSICAL),
        ("Fire", kf::FIRE),
        ("Cold", kf::COLD),
        ("Lightning", kf::LIGHTNING),
        ("Chaos", kf::CHAOS),
    ];
    for (hand, label, base, w) in &attack_hands {
        let prefix = if *hand == 1 { "MainHand" } else { "OffHand" };
        let kind = base_kind(game_db, game, base);
        let mut flags = mf::ATTACK | mf::HIT;
        match kind.as_deref().and_then(|k| weapon_type(game, k)) {
            Some((bit, one_hand, melee)) => {
                flags |= mf::WEAPON
                    | bit
                    | if one_hand {
                        c.flags.weapon_1h
                    } else {
                        c.flags.weapon_2h
                    };
                flags |= if melee {
                    mf::MELEE | c.flags.weapon_melee
                } else {
                    c.flags.weapon_ranged
                };
            }
            None if base.is_empty() => flags |= mf::UNARMED | mf::MELEE,
            None => flags |= mf::WEAPON,
        }
        let cfg = Cfg {
            flags,
            keyword_flags: kf::ATTACK | kf::HIT,
            hand: *hand,
            skill: false,
            crit: false,
        };
        let range = |t: &str| -> (f64, f64) {
            let r = w.get(t);
            (
                r.and_then(|r| r.get(0)?.as_f64()).unwrap_or(0.),
                r.and_then(|r| r.get(1)?.as_f64()).unwrap_or(0.),
            )
        };
        let mut damage: Vec<DamageRange> = vec![];
        let mut avg_hit = 0.;
        for (t, kw) in TYPES {
            let tcfg = Cfg {
                keyword_flags: cfg.keyword_flags | kw,
                ..cfg
            };
            let (wmin, wmax) = range(t);
            let (amin, amax) = (
                db.sum_c("BASE", &[&format!("{t}Min")], tcfg),
                db.sum_c("BASE", &[&format!("{t}Max")], tcfg),
            );
            let (min, max) = (wmin + amin, wmax + amax);
            if max <= 0. {
                continue;
            }
            let dmg = format!("{t}Damage");
            let mut names = vec!["Damage", dmg.as_str()];
            if matches!(t, "Fire" | "Cold" | "Lightning") {
                names.push("ElementalDamage");
            }
            let mult = (1. + db.sum_c("INC", &names, tcfg) / 100.) * db.more_c(&names, tcfg);
            let (min, max) = ((min * mult).round(), (max * mult).round());
            avg_hit += (min + max) / 2.;
            let mut bd = vec![];
            if wmax > 0. {
                bd.push(Contribution {
                    source: format!("{label} (average)"),
                    mod_type: "BASE".into(),
                    value: (wmin + wmax) / 2.,
                });
            }
            // Dano adicionado de fora da arma, como média por origem.
            for (m, v) in db
                .mods
                .iter()
                .filter(|m| m.kind == "BASE" && (m.name == format!("{t}Min") || m.name == format!("{t}Max")))
                .filter_map(|m| Some((m, db.value(m, tcfg)?)))
            {
                match bd
                    .iter_mut()
                    .find(|c: &&mut Contribution| c.source == m.source && c.mod_type == "BASE")
                {
                    Some(c) => c.value += v / 2.,
                    None => bd.push(Contribution {
                        source: m.source.clone(),
                        mod_type: "BASE".into(),
                        value: v / 2.,
                    }),
                }
            }
            bd.extend(db.breakdown_c(&names, tcfg));
            stats.insert(
                format!("{prefix}{t}"),
                Stat {
                    value: (min + max) / 2.,
                    breakdown: bd,
                },
            );
            damage.push(DamageRange {
                damage_type: t.into(),
                min,
                max,
            });
        }

        let base_crit = w.get("CritChance").and_then(|v| v.as_f64()).unwrap_or(0.);
        let (_, _, crit) = db.calc_c(&["CritChance"], &["CritChance"], base_crit, cfg);
        let crit = (crit * 100.).round().min(10000.) / 100.;
        let mut bd = vec![Contribution {
            source: label.clone(),
            mod_type: "BASE".into(),
            value: base_crit,
        }];
        bd.extend(db.breakdown_c(&["CritChance"], cfg));
        stats.insert(
            format!("{prefix}CritChance"),
            Stat {
                value: crit,
                breakdown: bd,
            },
        );

        let (_, _, crit_bonus) = db.calc_c(&["CritMultiplier"], &["CritMultiplier"], 0., cfg);
        stats.insert(
            format!("{prefix}CritMultiplier"),
            Stat {
                value: crit_bonus.round(),
                breakdown: db.breakdown_c(&["CritMultiplier"], cfg),
            },
        );

        let base_rate = w.get("AttackRate").and_then(|v| v.as_f64()).unwrap_or(0.);
        let dw_more = if dual_wield && game == "poe1" {
            1.1
        } else {
            1.
        };
        let rate = base_rate
            * (1. + db.sum_c("INC", &["Speed"], cfg) / 100.)
            * db.more_c(&["Speed"], cfg)
            * dw_more;
        let mut bd = vec![Contribution {
            source: label.clone(),
            mod_type: "BASE".into(),
            value: base_rate,
        }];
        bd.extend(db.breakdown_c(&["Speed"], cfg));
        if dw_more != 1. {
            bd.push(Contribution {
                source: "Dual wield".into(),
                mod_type: "MORE".into(),
                value: 10.,
            });
        }
        stats.insert(
            format!("{prefix}Speed"),
            Stat {
                value: (rate * 100.).round() / 100.,
                breakdown: bd,
            },
        );

        let (_, _, acc) = db.calc_c(&["Accuracy"], &["Accuracy"], 0., cfg);
        stats.insert(
            format!("{prefix}Accuracy"),
            Stat {
                value: acc.round(),
                breakdown: db.breakdown_c(&["Accuracy"], cfg),
            },
        );

        let crit_effect = 1. + crit / 100. * crit_bonus / 100.;
        let dps = avg_hit * crit_effect * rate;
        stats.insert(
            format!("{prefix}DPS"),
            Stat {
                value: dps,
                breakdown: vec![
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
                    Contribution {
                        source: format!("Attacks per second ×{:.2}", rate),
                        mod_type: "MORE".into(),
                        value: (rate - 1.) * 100.,
                    },
                ],
            },
        );
        hand_ctx.push(skills::HandCtx {
            hand: *hand,
            label: label.clone(),
            kind: kind.clone(),
            flags: flags & !(mf::ATTACK | mf::HIT),
            weapon: (*w).clone(),
            dual_wield,
            as_staff: hollow_palm && *hand == 1,
            as_mace: as_mace && *hand == 1,
            mace_weapon: if *hand == 1 { mace_weapon.clone() } else { None },
            shield: false,
        });
        weapons.push(WeaponOut {
            hand: prefix.into(),
            label: label.clone(),
            kind: kind.unwrap_or_else(|| {
                if base.is_empty() {
                    "Unarmed".into()
                } else {
                    base.clone()
                }
            }),
            damage,
        });
    }

    // Escudo no off-hand ativo: hand sintética (hand 2, desarmada) pras skills
    // `shieldAttack` (Raise Shield). CalcActiveSkill.lua: `shieldAttack` →
    // `weapon2Attack`, weapon2Flags = 0 (desarmado). O dano vem dos stats
    // "per 5 shield armour/evasion" (Condition OffHandAttack, PerStat
    // ArmourOnWeapon 2) e a velocidade do `attackTime` da skill.
    if let Some(h) = hands
        .iter()
        .find(|h| h.0 == 2 && h.3.get("AttackRate").is_none())
        .filter(|h| base_kind(game_db, game, &h.2).as_deref() == Some("Shield"))
    {
        hand_ctx.push(skills::HandCtx {
            hand: 2,
            label: h.1.clone(),
            kind: None,
            flags: mf::UNARMED | mf::MELEE,
            weapon: serde_json::json!({}),
            dual_wield: false,
            as_staff: false,
            as_mace: false,
            mace_weapon: None,
            shield: true,
        });
    }

    // ---- Feitiços (resumo: o dano/crit base vem da skill) ----
    let spell = Cfg {
        flags: mf::SPELL | mf::HIT | mf::CAST,
        keyword_flags: kf::SPELL | kf::HIT,
        hand: 0,
        skill: false,
        crit: false,
    };
    for (key, names) in [
        ("SpellDamageInc", &["Damage"][..]),
        ("ElementalSpellDamageInc", &["ElementalDamage"][..]),
        ("CastSpeedInc", &["Speed"][..]),
        ("SpellCritChanceInc", &["CritChance"][..]),
    ] {
        stats.insert(
            key.into(),
            Stat {
                value: db.sum_c("INC", names, spell),
                breakdown: db
                    .breakdown_c(names, spell)
                    .into_iter()
                    .filter(|c| c.mod_type == "INC")
                    .collect(),
            },
        );
    }
    let (_, _, spell_crit_bonus) = db.calc_c(&["CritMultiplier"], &["CritMultiplier"], 0., spell);
    stats.insert(
        "SpellCritMultiplier".into(),
        Stat {
            value: spell_crit_bonus.round(),
            breakdown: db.breakdown_c(&["CritMultiplier"], spell),
        },
    );
    let ms = db.sum("INC", &["MovementSpeed"]);
    stats.insert(
        "MovementSpeedInc".into(),
        Stat {
            value: ms,
            breakdown: db.breakdown(&["MovementSpeed"]),
        },
    );

    // ---- Skills (gems da personagem, calc_skills.rs) ----
    let _t_sk = std::time::Instant::now();
    let (skill_list, skill_notes, skill_buffs) = skills::compute(
        conn, game_db, game, name, weapon_set, &c, &mut db, &hand_ctx, &gem_props, &item_supports, &item_skills, &explodes, fixed, exclude,
    );
    if std::env::var("TIME").is_ok() {
        eprintln!("[TIME] skills::compute = {} ms", _t_sk.elapsed().as_millis());
    }
    // Explosões de inimigos mortos: componente à parte (dano médio por kill,
    // somado sobre as fontes), pra aparecer nas diferenças dos upgrades.
    {
        let per_kill: Vec<(String, f64)> = skill_list
            .iter()
            .filter(|s| s.source.as_deref() == Some("Explode"))
            .filter_map(|s| {
                let v = ["AverageDamage", "CombinedDPS"].iter().find_map(|k| s.stats.get(*k))?.value;
                (v > 0.).then(|| (s.name.clone(), v))
            })
            .collect();
        if !per_kill.is_empty() {
            stats.insert(
                "EnemyExplosionDamage".into(),
                Stat {
                    value: per_kill.iter().map(|(_, v)| v).sum(),
                    breakdown: per_kill.into_iter().map(|(n, v)| Contribution { source: n, mod_type: "BASE".into(), value: v }).collect(),
                },
            );
        }
    }
    // Rage final (a de `combat_buffs`, já com os buffs das skills — que também
    // podem dar o Condition:CanGainRage).
    {
        if let Some((stacks, max, effect)) = rage(&mut db) {
            stats.insert("Rage".into(), Stat { value: stacks, breakdown: vec![Contribution { source: format!("Configuration (max. {max})"), mod_type: "BASE".into(), value: stacks }] });
            let mut bd = vec![Contribution { source: "Rage".into(), mod_type: "BASE".into(), value: stacks }];
            bd.extend(db.breakdown(&["RageEffect"]));
            stats.insert("RageEffect".into(), Stat { value: effect, breakdown: bd });
            if let Some(m) = stats.get_mut("MaximumRage") {
                if m.value != max {
                    m.value = max;
                    m.breakdown = vec![base_line("Base", db.stat("BaseMaximumRage"))];
                    m.breakdown.extend(db.breakdown(&["MaximumRage"]));
                }
            }
        }
    }

    // ---- Reservas (CalcDefence `doActorLifeManaSpiritReservation`): soma
    // das skills (uma vez por skill, não por parte); Low{pool} automático
    // com a reserva (ex. Atziri's Communion → Low Life).
    let mut low_life = None;
    {
        let mut seen: HashSet<(i64, String)> = HashSet::new();
        let mut flat = [0.; 3];
        let mut pct = [0.; 3];
        let mut by: [Vec<Contribution>; 3] = Default::default();
        for s in &skill_list {
            if !seen.insert((s.group, s.name.clone())) {
                continue;
            }
            for (i, p) in ["Life", "Mana", "Spirit"].iter().enumerate() {
                let f = s.stats.get(&format!("Reservation{p}")).map_or(0., |x| x.value);
                let q = s.stats.get(&format!("Reservation{p}Percent")).map_or(0., |x| x.value);
                flat[i] += f;
                pct[i] += q;
                let max = stats.get(*p).map_or(0., |x| x.value);
                let v = f + (max * q / 100.).ceil();
                if v > 0. {
                    by[i].push(Contribution { source: s.name.clone(), mod_type: "BASE".into(), value: v });
                }
            }
        }
        for (i, p) in ["Life", "Mana", "Spirit"].iter().enumerate() {
            let max = stats.get(*p).map_or(0., |x| x.value);
            let reserved = flat[i] + (max * pct[i] / 100.).ceil();
            if reserved <= 0. || max <= 0. {
                continue;
            }
            stats.insert(format!("{p}Reserved"), Stat { value: reserved.min(max), breakdown: std::mem::take(&mut by[i]) });
            stats.insert(format!("{p}Unreserved"), Stat { value: max - reserved, breakdown: vec![] });
            let low = db.sum("BASE", &[&format!("Low{p}Percentage")]);
            let low = if low > 0. { low } else { c.k("misc", "LowPoolThreshold") };
            if *p == "Life" && (max - reserved) / max <= low {
                low_life = Some(format!("reserved life {}% (≥ {}%)", round1(reserved / max * 100.), round1((1. - low) * 100.)));
            }
        }
    }

    // ---- Effective Hit Pool e Max Hit (CalcDefence `buildDefenceEstimations`),
    // depois das reservas (vida/mana não reservadas) e das defesas. ----
    ehp::compute(&db, &mut stats, ehp::Inputs { poe2: game == "poe2", c: &c, input: &cfg.input, placeholder: &cfg.placeholder });

    let (config_view, auto_found) = {
        let mut used = db.used.take().map(|b| *b).unwrap_or_default();
        used.scan(&db.mods, false);
        used.flags.extend(db.mods.iter().filter(|m| m.kind == "FLAG").map(|m| m.name.clone()));
        if let Some(e) = db.enemy.as_deref() {
            used.scan(&e.mods, true);
        }
        let skill_types: Vec<(String, Vec<String>)> = skill_list.iter().map(|s| (s.name.clone(), s.types.clone())).collect();
        let auto_found = config::detect_auto(&db.mods, &skill_types, &used, stats.get("MaximumRage").map(|s| s.value), low_life);
        (config::view(&cfg_opts, &cfg, &used, &Default::default()), auto_found)
    };

    // Linhas só com mods de skill que nenhum contexto usou.
    for (range, ign) in pending {
        if db.mods[range].iter().any(|m| m.used.get()) {
            lines_used += 1;
        } else {
            ignored.push(ign);
        }
    }

    Ok(CalcResult {
        game: game.to_string(),
        character: name.to_string(),
        class,
        base_class,
        ascendancy,
        level,
        league,
        weapon_set,
        linked_at,
        stats,
        weapons,
        skills: skill_list,
        config: config_view,
        notes: {
            let mut n = skill_notes;
            n.extend(cfg_applied.notes);
            if cfg_opts.list.is_empty() {
                n.push("The game DB doesn't have the Configuration options yet — in the Admin, import the Gems levels and skills again.".into());
            }
            if !c.from_admin {
                n.push("The game DB doesn't have the game constants yet (monster evasion, etc.) — in the Admin, import the Gems levels and skills again.".into());
            }
            n.extend(c.missing_note());
            if stale_weapons {
                n.insert(0, "Weapon/shield/flask data missing (old link) — click \"Religar\" in the Characters tab.".into());
            }
            n
        },
        flasks,
        charm_slots: charm_slots_out,
        ignored,
        inactive_bonded,
        lines_used,
        auto_found,
        buffs: skill_buffs,
        gem_bonuses: gem_props
            .iter()
            .map(|p| GemBonus {
                key: p.key.clone(),
                keywords: p.keywords.clone(),
                socketed: p.item.is_some(),
                value: p.value,
            })
            .collect(),
    })
}

// Rage (CalcPerform.lua `doActorMisc`): stacks da Configuração
// (Multiplier:RageStack) limitados ao máximo → RageEffect = floor(Rage ×
// mod(RageEffect)) = 1% more dano de ataque (ou feitiço) por ponto +
// Multiplier:RageEffect/Rage pros "Every Rage also grants...". Pode correr
// mais de uma vez (antes e depois dos buffs das skills): a cada vez
// substitui o MORE "Rage" e os multiplicadores. → (stacks, máximo, efeito).
pub(crate) fn rage(db: &mut ModDb) -> Option<(f64, f64, f64)> {
    if !(db.flag("Condition:CanGainRage", GLOBAL) || db.sum("BASE", &["RageRegen"]) > 0.) {
        return None;
    }
    let n = ["MaximumRage"];
    let base = db.stat("BaseMaximumRage");
    let max = ((base + db.sum_c("BASE", &n, GLOBAL)) * (1. + db.sum("INC", &n) / 100.) * db.more_c(&n, GLOBAL)).floor();
    let min = db.sum("BASE", &["MinimumRage"]).min(max);
    let cfg_stacks = db.sum_c("BASE", &["Multiplier:RageStack"], GLOBAL);
    let stacks = cfg_stacks.min(max).max(if min > 0. { min } else { 0. });
    let e = ["RageEffect"];
    let effect = db
        .override_c("RageEffect", GLOBAL)
        .unwrap_or_else(|| (stacks * (1. + db.sum("INC", &e) / 100.) * db.more_c(&e, GLOBAL)).floor());
    // Os mods da Configuração não contam como "Multiplier:" depois disto.
    db.multipliers.insert("RageEffect".into(), effect);
    db.multipliers.insert("Rage".into(), stacks);
    db.set_stat("Rage", stacks);
    db.set_stat("RageEffect", effect);
    let flag = if db.flag("Condition:RageSpellDamage", GLOBAL) { mf::SPELL } else { mf::ATTACK };
    // Segunda passagem: o MORE da primeira é atualizado no lugar (tirá-lo
    // mudaria as posições dos mods de cada linha).
    let prev = db.mods.iter_mut().find(|m| m.source == "Rage" && m.name == "Damage" && m.kind == "MORE" && m.tags.is_empty());
    if let Some(m) = prev {
        m.value = effect;
        m.flags = flag;
    } else if effect != 0. {
        db.add_full("Damage", "MORE", effect, "Rage", flag, 0, 0);
    }
    if stacks > 0. && stacks >= max {
        db.conditions.insert("HaveMaximumRage".into(), true);
    }
    Some((stacks, max, effect))
}

// Buffs de combate (CalcPerform.lua `doActorMisc`; Arcane Surge no PoE2 em
// CalcDefence): a Configuração / mods ligam Condition:X e aqui entra o efeito.
// Corre depois dos buffs das skills (calc_skills::compute).
pub(crate) fn combat_buffs(db: &mut ModDb, game: &str, c: &Constants) {
    let poe1 = game == "poe1";
    // Efeitos base dos buffs: valores de jogo (game DB, exilepanelConstants).
    let k = |key: &str| c.k("exilepanelConstants", key);
    let self_inc = |db: &ModDb, extra: &[&str]| {
        let mut n = vec!["BuffEffectOnSelf"];
        n.extend_from_slice(extra);
        db.sum("INC", &n) / 100.
    };
    if db.condition("Onslaught", GLOBAL) {
        let base = k("onslaught_effect");
        let effect = (base * (1. + self_inc(db, &["OnslaughtEffect"]))).floor();
        let speed = k("onslaught_speed_per_effect") * effect;
        db.add_full("Speed", "INC", speed, "Onslaught", mf::ATTACK, 0, 0);
        db.add_full("Speed", "INC", speed, "Onslaught", mf::CAST, 0, 0);
        if !poe1 {
            db.add("WarcrySpeed", "INC", speed, "Onslaught");
        }
        db.add("MovementSpeed", "INC", effect, "Onslaught");
    }
    if db.conditions.get("AffectedByArcaneSurge").copied().unwrap_or(false) || db.flag("Condition:ArcaneSurge", GLOBAL) {
        db.conditions.insert("AffectedByArcaneSurge".into(), true);
        let effect = 1. + self_inc(db, &["ArcaneSurgeEffect"]);
        let regen = db.max_c("ArcaneSurgeManaRegen", GLOBAL);
        let cast = db.max_c("ArcaneSurgeCastSpeed", GLOBAL).unwrap_or_else(|| k("arcane_surge_cast_speed")) * effect;
        let regen = regen.unwrap_or_else(|| k("arcane_surge_regen"));
        if poe1 {
            db.add("ManaRegen", "INC", regen * effect, "Arcane Surge");
        } else if db.flag("ArcaneSurgeLifeRegen", GLOBAL) {
            db.add("LifeRegen", "MORE", regen * effect, "Arcane Surge");
        } else {
            db.add("ManaRegen", "MORE", regen * effect, "Arcane Surge");
        }
        db.add_full("Speed", "INC", cast, "Arcane Surge", mf::CAST, 0, 0);
        if poe1 && db.flag("ArcaneSurgeCastSpeedToMovementSpeed", GLOBAL) {
            db.add("MovementSpeed", "INC", cast, "Arcane Surge");
        }
        if let Some(d) = db.max_c("ArcaneSurgeDamage", GLOBAL).filter(|d| *d != 0.) {
            db.add_full("Damage", "MORE", d * effect, "Arcane Surge", mf::SPELL, 0, 0);
        }
        if poe1 {
            for (m, kind) in [("LifeRegen", "INC"), ("ManaRecoup", "BASE"), ("ManaCostEfficiency", "INC")] {
                let v = db.sum(kind, &[&format!("ArcaneSurgeAlso{m}")]);
                if v != 0. {
                    db.add(m, kind, v * effect, "Arcane Surge");
                }
            }
        }
    }
    if db.condition("UnholyMight", GLOBAL) {
        let effect = 1. + self_inc(db, &[]);
        if poe1 {
            db.add("PhysicalDamageConvertToChaos", "BASE", (k("unholy_might_conversion") * effect).floor(), "Unholy Might");
            db.add("Condition:CanWither", "FLAG", 1., "Unholy Might");
            let pen = db.sum("BASE", &["UnholyMightAlsoChaosPenetration"]);
            if pen != 0. {
                db.add("ChaosPenetration", "BASE", pen * effect, "Unholy Might");
            }
        } else {
            db.add("Multiplier:UnholyMightMagnitude", "BASE", k("unholy_might_magnitude"), "Unholy Might");
            db.add_tagged("DamageGainAsChaos", "BASE", k("unholy_might_chaos_gain_per_magnitude") * effect, "Unholy Might", 0, 0, 0, vec![serde_json::json!({"type": "Multiplier", "var": "UnholyMightMagnitude"})]);
        }
    }
    if db.condition("ChaoticMight", GLOBAL) {
        let effect = (k("chaotic_might_gain_as_chaos") * (1. + self_inc(db, &[]))).floor();
        db.add("PhysicalDamageGainAsChaos", "BASE", effect, "Chaotic Might");
    }
    if db.condition("Adrenaline", GLOBAL) {
        let (dmg, speed, ms, dr) = (
            k("adrenaline_damage_inc"),
            k("adrenaline_speed_inc"),
            k("adrenaline_movement_speed_inc"),
            k("adrenaline_physical_damage_reduction"),
        );
        let k = 1. + self_inc(db, &[]);
        db.add("Damage", "INC", (dmg * k).floor(), "Adrenaline");
        db.add_full("Speed", "INC", (speed * k).floor(), "Adrenaline", mf::ATTACK, 0, 0);
        db.add_full("Speed", "INC", (speed * k).floor(), "Adrenaline", mf::CAST, 0, 0);
        db.add("MovementSpeed", "INC", (ms * k).floor(), "Adrenaline");
        db.add("PhysicalDamageReduction", "BASE", (dr * k).floor(), "Adrenaline");
    }
    if db.condition("Convergence", GLOBAL) {
        let effect = (k("convergence_elemental_damage_more") * (1. + self_inc(db, &[]))).floor();
        db.add("ElementalDamage", "MORE", effect, "Convergence");
    }
    // CalcPerform: quem aplica Withered (`WitherEffectStack`, MAX) — o
    // inimigo leva +X% de dano chaos por stack (nº de stacks na
    // Configuração, máx. 10).
    if let Some(effect) = db.max_c("WitherEffectStack", GLOBAL) {
        let limit = k("withered_max_stacks");
        db.add("Condition:CanWither", "FLAG", 1., "Config");
        if let Some(e) = db.enemy.as_deref_mut() {
            e.add_tagged(
                "ChaosDamageTaken",
                "INC",
                effect,
                "Withered",
                0,
                0,
                0,
                vec![serde_json::json!({"type": "Multiplier", "var": "WitheredStack", "limit": limit})],
            );
        }
    }
    // Rage outra vez, agora com os buffs das skills (Berserk: RageEffect INC).
    rage(db);
}

// Bónus duma forma animal (CalcPerform.lua, `mainSkill.skillTypes`).
pub(crate) fn add_form_mods(db: &mut ModDb, form: &str, c: &Constants) {
    let src = format!("{form} Form");
    db.conditions.insert(format!("{form}Form"), true);
    // Mods de cada forma: valores de jogo (game DB, `exilepanelConstants.animalForms`:
    // {forma: [{name, type, value, tags}]}).
    let mods = c.ep_json("animalForms").and_then(|f| f.get(form)).and_then(|m| m.as_array()).cloned().unwrap_or_default();
    for m in mods {
        let (Some(n), Some(kind), Some(v)) = (m["name"].as_str(), m["type"].as_str(), m["value"].as_f64()) else { continue };
        let tags = m["tags"].as_array().cloned().unwrap_or_default();
        db.add_tagged(n, kind, v, &src, 0, 0, 0, tags);
    }
}

fn round2(v: f64) -> f64 {
    (v * 100.).round() / 100.
}

fn round1(v: f64) -> f64 {
    (v * 10.).round() / 10.
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn eval_values() {
        assert_eq!(eval(&json!({"$slot": 0, "$scale": 1.0}), &[25.]), Some(25.));
        assert_eq!(
            eval(&json!({"$slot": 1, "$scale": -1.0}), &[1., 10.]),
            Some(-10.)
        );
        assert_eq!(eval(&json!({"$ratio": [0, 1]}), &[10., 5.]), Some(2.));
        assert_eq!(eval(&json!(5), &[]), Some(5.));
        assert_eq!(eval(&json!({"mod": "x"}), &[]), None);
    }

    #[test]
    fn moddb_formula() {
        let mut db = ModDb::default();
        db.add("Life", "BASE", 100., "a");
        db.add("Life", "INC", 50., "b");
        db.add("Life", "MORE", 10., "c");
        assert!((db.calc(&["Life"], &["Life"], 0.).2 - 165.).abs() < 1e-9);
        assert_eq!(db.breakdown(&["Life"]).len(), 3);
    }

    // Liga + calcula as personagens reais. Mesmas variáveis que o teste de
    // character_link: `cargo test --release calc_real -- --ignored --nocapture`.
    // Linhas Bonded de runas só contam com o nó que dá `CanUseBonded` (ligação
    // vem da BD do jogo: stat line → efeito). Sem ele não entram nas stats e
    // vêm em `inactive_bonded`; com ele contam como as outras.
    #[test]
    fn bonded_rune_lines_need_unlock_node() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../src-tauri/resources/gamedata.db");
        if !std::path::Path::new(path).exists() {
            eprintln!("sem gamedata.db — teste saltado");
            return;
        }
        let game_db = Connection::open_with_flags(
            format!("file:{path}?immutable=1"),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_URI,
        )
        .unwrap();
        // O nó vem da BD: o texto de uma stat line com o efeito CanUseBonded.
        let unlock: Option<String> = game_db
            .query_row(
                "SELECT s.template FROM stat_lines s JOIN stat_line_effects e ON e.stat_line_id = s.id
                 WHERE s.game = 'poe2' AND e.name = 'CanUseBonded' LIMIT 1",
                [],
                |r| r.get(0),
            )
            .ok();
        let Some(unlock) = unlock else {
            eprintln!("BD do jogo sem stat line CanUseBonded — teste saltado");
            return;
        };
        let run = |with_node: bool, with_bonded: bool| {
            let conn = Connection::open_in_memory().unwrap();
            crate::db::migrate(&conn).unwrap();
            conn.execute("INSERT INTO characters (game, name, class, level, data) VALUES ('poe2', 'T', 'Druid', 90, '{}')", []).unwrap();
            conn.execute("INSERT INTO character_link_status (game, character, linked_at, source, tree_version, report) VALUES ('poe2', 'T', 'now', 'test', '0_5', '{}')", []).unwrap();
            conn.execute(
                "INSERT INTO character_items (game, character, item_id, container, slot, name, base_type, data) VALUES ('poe2', 'T', 'h', 'equipment', 'Helm', '', 'Test', '{}')",
                [],
            )
            .unwrap();
            let lines = [("rune", "+10 to maximum Life", "+# to maximum Life", "[10]"), ("bonded", "+20 to maximum Life", "+# to maximum Life", "[20]")];
            for (i, (kind, text, tpl, vals)) in lines.iter().enumerate() {
                if *kind == "bonded" && !with_bonded {
                    continue;
                }
                conn.execute(
                    r#"INSERT INTO character_mod_lines (game, character, owner_type, owner_id, line_index, kind, text, template, "values") VALUES ('poe2', 'T', 'item', 'h', ?1, ?2, ?3, ?4, ?5)"#,
                    (i as i64, kind, text, tpl, vals),
                )
                .unwrap();
            }
            if with_node {
                conn.execute(
                    r#"INSERT INTO character_mod_lines (game, character, owner_type, owner_id, line_index, kind, text, template, "values") VALUES ('poe2', 'T', 'node', '1', 0, 'passive', ?1, ?1, '[]')"#,
                    [&unlock],
                )
                .unwrap();
            }
            calculate(&conn, &game_db, "poe2", "T", 1).unwrap()
        };
        let off = run(false, true);
        let on = run(true, true);
        let node_only = run(true, false);
        let life = |r: &CalcResult| r.stats.get("Life").map(|s| s.value).unwrap();
        assert_eq!(off.inactive_bonded, vec![("h".to_string(), "+20 to maximum Life".to_string())]);
        assert!(off.ignored.iter().any(|i| i.text == "+20 to maximum Life"));
        assert!(on.inactive_bonded.is_empty());
        assert!(!on.ignored.iter().any(|i| i.text == "+20 to maximum Life"));
        // Sem o nó, a linha Bonded não soma nada (= nó sem a linha); com o
        // nó soma.
        assert!((life(&off) - life(&node_only)).abs() < 1e-6, "off {} node_only {}", life(&off), life(&node_only));
        assert!(life(&on) > life(&off) + 19.0, "on {} off {}", life(&on), life(&off));
    }

    // "Curse Enemies with X on Hit" (ExtraSkill) aplica a curse no inimigo,
    // conta pro limite, e "You can apply an additional Curse" sobe o limite.
    // Sem rede: personagem sintética em memória + a BD do jogo local (o teste
    // não corre se ela não existir).
    #[test]
    fn curse_on_hit_items() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../src-tauri/resources/gamedata.db");
        if !std::path::Path::new(path).exists() {
            eprintln!("sem gamedata.db — teste saltado");
            return;
        }
        // immutable: não cria -wal/-shm ao lado do ficheiro.
        let game_db = Connection::open_with_flags(
            format!("file:{path}?immutable=1"),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_URI,
        )
        .unwrap();
        let run = |items: &[(&str, &str, &str)]| {
            let conn = Connection::open_in_memory().unwrap();
            crate::db::migrate(&conn).unwrap();
            conn.execute("INSERT INTO characters (game, name, class, level, data) VALUES ('poe1', 'T', 'Witch', 90, '{}')", []).unwrap();
            conn.execute("INSERT INTO character_link_status (game, character, linked_at, source, tree_version, report) VALUES ('poe1', 'T', 'now', 'test', '3_30', '{}')", []).unwrap();
            // Uma curse por gem (Enfeeble).
            conn.execute(
                "INSERT INTO character_skills (game, character, group_index, position, name, granted_effect_id, support, level, quality) VALUES ('poe1', 'T', 0, 0, 'Enfeeble', 'Enfeeble', 0, 20, 0)",
                [],
            )
            .unwrap();
            for (i, (id, slot, line)) in items.iter().enumerate() {
                conn.execute(
                    "INSERT INTO character_items (game, character, item_id, container, slot, name, base_type, data) VALUES ('poe1', 'T', ?1, 'equipment', ?2, '', 'Test', '{}')",
                    (id, slot),
                )
                .unwrap();
                conn.execute(
                    r#"INSERT INTO character_mod_lines (game, character, owner_type, owner_id, line_index, kind, text, template, "values") VALUES ('poe1', 'T', 'item', ?1, ?2, 'explicit', ?3, ?3, '[]')"#,
                    (id, i as i64, line),
                )
                .unwrap();
            }
            let r = calculate(&conn, &game_db, "poe1", "T", 1).unwrap();
            let curses = r.notes.iter().find_map(|n| n.strip_prefix("Curses on the enemy: ")).unwrap_or("").to_string();
            let on_enemy = r.stats.get("EnemyCurses").map(|s| s.value);
            (curses, on_enemy, r)
        };
        // Só a gem: Enfeeble.
        let (c, _, _) = run(&[]);
        assert_eq!(c, "Enfeeble.");
        // Luvas com curse on hit: limite 1 → fica a de maior prioridade (a do
        // item, como no `determineCursePriority`).
        let (c, _, r) = run(&[("g", "Gloves", "Curse Enemies with Vulnerability on Hit")]);
        assert_eq!(c, "Vulnerability.", "{:?}", r.notes);
        assert!(r.skills.iter().any(|s| s.name == "Vulnerability" && s.source.as_deref() == Some("Gloves")));
        // +1 ao limite (anel): as duas.
        let (c, _, _) = run(&[
            ("g", "Gloves", "Curse Enemies with Vulnerability on Hit"),
            ("r", "Ring", "You can apply an additional Curse"),
        ]);
        assert!(c.contains("Vulnerability") && c.contains("Enfeeble"), "{c}");
        // Sem as luvas: a curse do item desaparece.
        let (c, _, _) = run(&[("r", "Ring", "You can apply an additional Curse")]);
        assert_eq!(c, "Enfeeble.");
        // PoE2: o mesmo mod, sem gems de curse.
        let conn = Connection::open_in_memory().unwrap();
        crate::db::migrate(&conn).unwrap();
        conn.execute("INSERT INTO characters (game, name, class, level, data) VALUES ('poe2', 'T', 'Witch', 80, '{}')", []).unwrap();
        conn.execute("INSERT INTO character_link_status (game, character, linked_at, source, report) VALUES ('poe2', 'T', 'now', 'test', '{}')", []).unwrap();
        conn.execute("INSERT INTO character_items (game, character, item_id, container, slot, name, base_type, data) VALUES ('poe2', 'T', 'g', 'equipment', 'Gloves', '', 'Test', '{}')", []).unwrap();
        conn.execute(
            r#"INSERT INTO character_mod_lines (game, character, owner_type, owner_id, line_index, kind, text, template, "values") VALUES ('poe2', 'T', 'item', 'g', 0, 'explicit', ?1, ?1, '[]')"#,
            ["Curse Enemies with Vulnerability on Hit"],
        )
        .unwrap();
        let r = calculate(&conn, &game_db, "poe2", "T", 1).unwrap();
        assert!(r.notes.iter().any(|n| n.starts_with("Curses on the enemy: ") && n.contains("Vulnerability")), "{:?}", r.notes);

        // Caminho dos upgrades (`item_delta_from_parsed`, o mesmo da stash):
        // Fireball + luvas com Flammability on Hit. Trocar por luvas sem a
        // curse baixa o DPS; com a mesma curse fica igual.
        let conn = Connection::open_in_memory().unwrap();
        crate::db::migrate(&conn).unwrap();
        conn.execute("INSERT INTO characters (game, name, class, level, data) VALUES ('poe1', 'T', 'Witch', 90, '{}')", []).unwrap();
        conn.execute("INSERT INTO character_link_status (game, character, linked_at, source, tree_version, report) VALUES ('poe1', 'T', 'now', 'test', '3_30', '{}')", []).unwrap();
        conn.execute("INSERT INTO character_skills (game, character, group_index, position, name, granted_effect_id, support, level, quality) VALUES ('poe1', 'T', 0, 0, 'Fireball', 'Fireball', 0, 20, 0)", []).unwrap();
        conn.execute("INSERT INTO character_items (game, character, item_id, container, slot, name, base_type, data) VALUES ('poe1', 'T', 'g', 'equipment', 'Gloves', '', 'Silk Gloves', '{}')", []).unwrap();
        conn.execute(
            r#"INSERT INTO character_mod_lines (game, character, owner_type, owner_id, line_index, kind, text, template, "values") VALUES ('poe1', 'T', 'item', 'g', 0, 'explicit', ?1, ?1, '[]')"#,
            ["Curse Enemies with Flammability on Hit"],
        )
        .unwrap();
        let cand = |mods: &[&str]| crate::price_check::parser::ParsedItem {
            rarity: "Rare".into(),
            name: "Cand".into(),
            base_type: Some("Silk Gloves".into()),
            item_level: Some(80),
            mods: mods
                .iter()
                .map(|t| crate::price_check::parser::ModLine { text: t.to_string(), stat_id: None, value: None, group: None, is_implicit: false })
                .collect(),
            ..Default::default()
        };
        let dps = |mods: &[&str]| {
            let r = crate::gamedata::item_delta_from_parsed(&conn, &game_db, "poe1", &cand(mods), "T", 1, Some("g"), None, None, None).unwrap();
            r.deltas.iter().find(|d| d.stat == "CombinedDPS").map_or(0., |d| d.delta)
        };
        let without = dps(&["+10 to maximum Life"]);
        assert!(without < 0., "trocar as luvas da curse devia baixar o DPS: {without}");
        let same = dps(&["Curse Enemies with Flammability on Hit"]);
        assert!(same.abs() < 1e-6, "mesma curse: {same}");
    }

    // "Enemies you Kill Explode..." (ExplodeMod): skill de explosão à parte,
    // dano = % × vida do monstro × chance, com as condições da linha.
    #[test]
    fn enemy_explosions() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../src-tauri/resources/gamedata.db");
        if !std::path::Path::new(path).exists() {
            return;
        }
        let game_db = Connection::open_with_flags(
            format!("file:{path}?immutable=1"),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_URI,
        )
        .unwrap();
        let run = |curse: bool, lines: &[(&str, &str, &str)]| {
            let conn = Connection::open_in_memory().unwrap();
            crate::db::migrate(&conn).unwrap();
            conn.execute("INSERT INTO characters (game, name, class, level, data) VALUES ('poe1', 'T', 'Witch', 90, '{}')", []).unwrap();
            conn.execute("INSERT INTO character_link_status (game, character, linked_at, source, tree_version, report) VALUES ('poe1', 'T', 'now', 'test', '3_30', '{}')", []).unwrap();
            conn.execute("INSERT INTO character_skills (game, character, group_index, position, name, granted_effect_id, support, level, quality) VALUES ('poe1', 'T', 0, 0, 'Fireball', 'Fireball', 0, 20, 0)", []).unwrap();
            if curse {
                conn.execute("INSERT INTO character_skills (game, character, group_index, position, name, granted_effect_id, support, level, quality) VALUES ('poe1', 'T', 1, 0, 'Enfeeble', 'Enfeeble', 0, 20, 0)", []).unwrap();
            }
            conn.execute("INSERT INTO character_items (game, character, item_id, container, slot, name, base_type, data) VALUES ('poe1', 'T', 'r', 'equipment', 'Ring', '', 'Iron Ring', '{}')", []).unwrap();
            for (i, (text, tpl, vals)) in lines.iter().enumerate() {
                conn.execute(
                    r#"INSERT INTO character_mod_lines (game, character, owner_type, owner_id, line_index, kind, text, template, "values") VALUES ('poe1', 'T', 'item', 'r', ?1, 'explicit', ?2, ?3, ?4)"#,
                    (i as i64, text, tpl, vals),
                )
                .unwrap();
            }
            let r = calculate(&conn, &game_db, "poe1", "T", 1).unwrap();
            assert_eq!(top_skill(&r).map(|t| t.1), Some("Fireball".to_string()));
            assert!(!r.ignored.iter().any(|i| i.text.contains("Explode")), "{:?}", r.ignored.iter().map(|i| (&i.text, &i.reason)).collect::<Vec<_>>());
            r.stats.get("EnemyExplosionDamage").map_or(0., |s| s.value)
        };
        let phys = |n: &str| (format!("Enemies you Kill Explode, dealing {n}% of their Life as Physical Damage"), format!("[{n}]"));
        let (t5, v5) = phys("5");
        let (t10, v10) = phys("10");
        let tpl = "Enemies you Kill Explode, dealing #% of their Life as Physical Damage";
        assert_eq!(run(false, &[]), 0.);
        let d5 = run(false, &[(&t5, tpl, &v5)]);
        let d10 = run(false, &[(&t10, tpl, &v10)]);
        assert!(d5 > 0., "{d5}");
        assert!((d10 / d5 - 2.).abs() < 0.01, "{d5} {d10}");
        // Condição da linha: só com o inimigo amaldiçoado; chance 50% de 25%.
        let cursed = "Cursed Enemies you or your Minions Kill have a #% chance to Explode, dealing a quarter of their maximum Life as Chaos Damage";
        let ct = cursed.replace('#', "50");
        assert_eq!(run(false, &[(&ct, cursed, "[50]")]), 0.);
        let dc = run(true, &[(&ct, cursed, "[50]")]);
        assert!(dc > 0., "{dc}");
        // Mesmo nível, mesma vida: 25% × 0.5 = 12.5% (vs 5% físico, sem mods
        // de dano: só a mitigação/efetividade pode diferir — ordem de grandeza).
        assert!(dc / d5 > 1.5 && dc / d5 < 3.5, "{dc} {d5}");
    }

    // Devotion ("+# to Devotion") e "X per # Devotion" (PerStat do parent =
    // jogador); Mana Cost Efficiency divide o custo.
    #[test]
    fn devotion_and_cost_efficiency() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../src-tauri/resources/gamedata.db");
        if !std::path::Path::new(path).exists() {
            return;
        }
        let game_db = Connection::open_with_flags(
            format!("file:{path}?immutable=1"),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_URI,
        )
        .unwrap();
        let run = |lines: &[(&str, &str, &str)]| {
            let conn = Connection::open_in_memory().unwrap();
            crate::db::migrate(&conn).unwrap();
            conn.execute("INSERT INTO characters (game, name, class, level, data) VALUES ('poe1', 'T', 'Witch', 90, '{}')", []).unwrap();
            conn.execute("INSERT INTO character_link_status (game, character, linked_at, source, tree_version, report) VALUES ('poe1', 'T', 'now', 'test', '3_30', '{}')", []).unwrap();
            conn.execute("INSERT INTO character_skills (game, character, group_index, position, name, granted_effect_id, support, level, quality) VALUES ('poe1', 'T', 0, 0, 'Fireball', 'Fireball', 0, 20, 0)", []).unwrap();
            conn.execute("INSERT INTO character_items (game, character, item_id, container, slot, name, base_type, data) VALUES ('poe1', 'T', 'j', 'equipment', 'Ring', '', 'Iron Ring', '{}')", []).unwrap();
            for (i, (text, tpl, vals)) in lines.iter().enumerate() {
                conn.execute(
                    r#"INSERT INTO character_mod_lines (game, character, owner_type, owner_id, line_index, kind, text, template, "values") VALUES ('poe1', 'T', 'item', 'j', ?1, 'explicit', ?2, ?3, ?4)"#,
                    (i as i64, text, tpl, vals),
                )
                .unwrap();
            }
            let r = calculate(&conn, &game_db, "poe1", "T", 1).unwrap();
            let cost = r.skills.iter().find(|s| s.name == "Fireball").and_then(|s| s.stats.get("CostMana")).map(|s| s.value).unwrap();
            (cost, r.stats.get("Devotion").map(|s| s.value), r.ignored.iter().map(|i| i.text.clone()).collect::<Vec<_>>())
        };
        let (c0, d0, _) = run(&[]);
        assert_eq!(d0, None);
        // +100% de eficiência = metade do custo.
        let (c1, _, ig) = run(&[("100% increased Mana Cost Efficiency", "#% increased Mana Cost Efficiency", "[100]")]);
        assert!((c1 - c0 / 2.).abs() < 0.11, "{c0} {c1} {ig:?}");
        // 50 Devotion × 2 jewels → 100; 10% per 10 → +100% de eficiência.
        let (c2, d2, ig) = run(&[
            ("+50 to Devotion", "+# to Devotion", "[50]"),
            ("+50 to Devotion", "+# to Devotion", "[50]"),
            ("10% increased Mana Cost Efficiency per 10 Devotion", "#% increased Mana Cost Efficiency per # Devotion", "[10, 10]"),
        ]);
        assert_eq!(d2, Some(100.));
        assert!(ig.is_empty(), "{ig:?}");
        assert!((c2 - c1).abs() < 1e-9, "{c1} {c2}");
    }

    #[test]
    #[ignore]
    fn calc_real_characters() {
        use crate::account::character_link::{link_character, GameIndex};
        let game_db = Connection::open(std::env::var("LINK_TEST_DB").unwrap()).unwrap();
        let chars = Connection::open(std::env::var("LINK_TEST_CHARS").unwrap()).unwrap();
        let out = Connection::open_in_memory().unwrap();
        crate::db::migrate(&out).unwrap();
        let mut stmt = chars
            .prepare_cached(
                "SELECT game, name, class, level, league, data FROM characters ORDER BY game, name",
            )
            .unwrap();
        let rows: Vec<(String, String, String, i64, Option<String>, String)> = stmt
            .query_map([], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                ))
            })
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        let mut indexes: HashMap<String, GameIndex> = HashMap::new();
        for (game, name, class, level, league, data) in rows {
            let ix = indexes.entry(game.clone()).or_insert_with(|| {
                let v = crate::gamedata::pick_version(&game_db, &game, false)
                    .ok()
                    .map(|v| v.0);
                GameIndex::load(&game_db, &game, v).unwrap()
            });
            out.execute("INSERT INTO characters (game, name, class, level, league, data) VALUES (?1,?2,?3,?4,?5,?6)", rusqlite::params![game, name, class, level, league, data]).unwrap();
            let data: JsonValue = serde_json::from_str(&data).unwrap();
            link_character(&out, ix, &game, &data, None, "test").unwrap();
            let r = calculate(&out, &game_db, &game, &name, 1).unwrap();
            if let Ok(dir) = std::env::var("CALC_DUMP") {
                std::fs::write(
                    format!("{dir}/{name}.json"),
                    serde_json::to_string(&r).unwrap(),
                )
                .unwrap();
            }
            let s = |k: &str| r.stats.get(k).map(|s| s.value).unwrap_or(f64::NAN);
            println!(
                "{game} {name} ({} lvl {}): Str {} Dex {} Int {} | Life {} Mana {} ES {} Spirit {} | Arm {} Eva {} | Res {}/{}/{}/{} | linhas {} ignoradas {}",
                r.base_class.as_deref().unwrap_or("?"),
                r.level,
                s("Str"), s("Dex"), s("Int"), s("Life"), s("Mana"), s("EnergyShield"), s("Spirit"), s("Armour"), s("Evasion"),
                s("FireResist"), s("ColdResist"), s("LightningResist"), s("ChaosResist"),
                r.lines_used,
                r.ignored.len()
            );
        }
    }

    // Regressão dos valores de jogo: calcula um conjunto fixo de personagens
    // sintéticas (BD em memória) contra uma game DB só de leitura e grava o
    // resultado completo em JSON, para comparar antes/depois de mexer nas
    // constantes. `SNAP_GAME_DB=<pack> SNAP_OUT=<ficheiro> cargo test
    // calc_snapshot -- --ignored`.
    #[test]
    #[ignore = "precisa de SNAP_GAME_DB e SNAP_OUT"]
    fn calc_snapshot() {
        let (Ok(path), Ok(out)) = (std::env::var("SNAP_GAME_DB"), std::env::var("SNAP_OUT")) else {
            panic!("SNAP_GAME_DB e SNAP_OUT");
        };
        let game_db = Connection::open_with_flags(
            format!("file:{path}?immutable=1"),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_URI,
        )
        .unwrap();
        type Item<'a> = (&'a str, &'a str, &'a [(&'a str, &'a str)]);
        struct Case<'a> {
            game: &'a str,
            class: &'a str,
            level: i64,
            skills: &'a [(&'a str, &'a str)],
            items: &'a [Item<'a>],
            config: &'a [(&'a str, JsonValue)],
        }
        let t = || JsonValue::Bool(true);
        let cases = [
            Case { game: "poe1", class: "Witch", level: 90, skills: &[("Fireball", "Fireball")],
                items: &[("r", "Ring", &[("+# to maximum Energy Shield", "[60]"), ("#% increased Cast Speed", "[12]")])],
                config: &[("buffArcaneSurge", t()), ("usePowerCharges", t()), ("conditionEnemyFireExposure", t()), ("conditionLowLife", t())] },
            Case { game: "poe1", class: "Duelist", level: 85, skills: &[("Puncture", "Puncture"), ("Cleave", "Cleave")],
                items: &[("w", "Weapon", &[("Adds # to # Physical Damage", "[10,20]"), ("#% chance to cause Bleeding on Hit", "[25]")]),
                         ("s", "Offhand", &[("+#% Chance to Block", "[5]"), ("+# to maximum Life", "[80]")])],
                config: &[("buffOnslaught", t()), ("useFrenzyCharges", t()), ("useEnduranceCharges", t()), ("conditionEnemyMoving", t()), ("multiplierImpalesOnEnemy", JsonValue::from(5))] },
            Case { game: "poe1", class: "Shadow", level: 80, skills: &[("Viper Strike", "ViperStrike")],
                items: &[("w", "Weapon", &[("#% chance to Poison on Hit", "[40]")]), ("o", "Offhand", &[])],
                config: &[("multiplierPoisonOnEnemy", JsonValue::from(5)), ("enemyIsBoss", JsonValue::from("Pinnacle"))] },
            Case { game: "poe1", class: "Marauder", level: 70, skills: &[("Frenzy", "Frenzy"), ("Searing Bond", "SearingBond")],
                items: &[("b", "Body Armour", &[("+# to maximum Life", "[100]"), ("+#% to Fire Resistance", "[40]")])],
                config: &[("buffOnslaught", t())] },
            Case { game: "poe1", class: "Witch", level: 60, skills: &[("Raise Zombie", "RaiseZombie"), ("Molten Strike", "MoltenStrike")], items: &[], config: &[] },
            Case { game: "poe2", class: "Sorceress", level: 80, skills: &[("Spark", "SparkPlayer"), ("Fireball", "FireballPlayer"), ("Flame Wall", "FlameWallPlayer")],
                items: &[("r", "Ring", &[("+# to maximum Energy Shield", "[60]"), ("#% increased Cast Speed", "[12]")])],
                config: &[("buffArcaneSurge", t()), ("conditionEnemyColdExposure", t()), ("conditionEnemyFireExposure", t()), ("usePowerCharges", t())] },
            Case { game: "poe2", class: "Warrior", level: 75, skills: &[("Boneshatter", "BoneshatterPlayer"), ("Rolling Slam", "RollingSlamPlayer"), ("Infernal Cry", "InfernalCryPlayer")],
                items: &[("w", "Weapon", &[("Adds # to # Physical Damage", "[10,20]"), ("#% chance to cause Bleeding on Hit", "[25]")]),
                         ("s", "Offhand", &[("+#% to Block chance", "[5]")])],
                config: &[("buffOnslaught", t()), ("useEnduranceCharges", t()), ("conditionEnemyMoving", t())] },
            Case { game: "poe2", class: "Ranger", level: 70, skills: &[("Poisonburst Arrow", "PoisonBurstArrowPlayer"), ("Lightning Arrow", "LightningArrowPlayer")],
                items: &[("w", "Weapon", &[("#% chance to Poison on Hit", "[40]")])],
                config: &[("multiplierPoisonOnEnemy", JsonValue::from(5)), ("enemyIsBoss", JsonValue::from("Pinnacle")), ("useFrenzyCharges", t())] },
            Case { game: "poe2", class: "Monk", level: 65, skills: &[("Tempest Flurry", "TempestFlurryPlayer"), ("Killing Palm", "KillingPalmPlayer")],
                items: &[("w", "Weapon", &[])], config: &[("buffOnslaught", t())] },
            Case { game: "poe2", class: "Witch", level: 60, skills: &[("Raging Spirits", "RagingSpiritsPlayer"), ("Bonestorm", "BonestormPlayer")], items: &[], config: &[("conditionLowLife", t())] },
            Case { game: "poe2", class: "Huntress", level: 72, skills: &[("Spear Throw", "SpearThrowPlayer"), ("Leap Slam", "LeapSlamPlayer")],
                items: &[("w", "Weapon", &[("+# to maximum Life", "[50]")])],
                config: &[("multiplierImpalesOnEnemy", JsonValue::from(5))] },
        ];
        let bases: HashMap<(&str, &str), &str> = [
            (("poe1", "Duelist:Weapon"), "Corsair Sword"), (("poe1", "Duelist:Offhand"), "Splintered Tower Shield"),
            (("poe1", "Shadow:Weapon"), "Rusted Spike"), (("poe1", "Shadow:Offhand"), "Rusted Spike"),
            (("poe2", "Warrior:Weapon"), "Wooden Club"), (("poe2", "Warrior:Offhand"), "Leather Buckler"),
            (("poe2", "Ranger:Weapon"), "Crude Bow"), (("poe2", "Huntress:Weapon"), "Hardwood Spear"), (("poe2", "Monk:Weapon"), "Wrapped Quarterstaff"),
        ]
        .into_iter()
        .collect();
        let mut all = serde_json::Map::new();
        for (ci, k) in cases.iter().enumerate() {
            let conn = Connection::open_in_memory().unwrap();
            crate::db::migrate(&conn).unwrap();
            let g = k.game;
            conn.execute("INSERT INTO characters (game, name, class, level, data) VALUES (?1, 'T', ?2, ?3, '{}')", (g, k.class, k.level)).unwrap();
            conn.execute("INSERT INTO character_link_status (game, character, linked_at, source, report) VALUES (?1, 'T', 'now', 'test', '{}')", [g]).unwrap();
            for (i, (name, id)) in k.skills.iter().enumerate() {
                conn.execute(
                    "INSERT INTO character_skills (game, character, group_index, position, name, granted_effect_id, support, level, quality) VALUES (?1, 'T', ?2, 0, ?3, ?4, 0, 20, 0)",
                    (g, i as i64, name, id),
                )
                .unwrap();
            }
            for (id, slot, lines) in k.items {
                let key = format!("{}:{slot}", k.class);
                let base = bases.get(&(g, key.as_str())).copied().unwrap_or("Test");
                let weapon = match base {
                    "Splintered Tower Shield" | "Leather Buckler" => Some(r#"{"BlockChance":26}"#),
                    "Test" => None,
                    "Crude Bow" => Some(r#"{"Physical":[7,13],"CritChance":5,"AttackRate":1.2,"Range":120}"#),
                    _ => Some(r#"{"Physical":[18,42],"CritChance":5,"AttackRate":1.45,"Range":11}"#),
                };
                conn.execute(
                    "INSERT INTO character_items (game, character, item_id, container, slot, name, base_type, data, weapon) VALUES (?1, 'T', ?2, 'equipment', ?3, '', ?4, '{}', ?5)",
                    (g, id, slot, base, weapon),
                )
                .unwrap();
                for (li, (tpl, vals)) in lines.iter().enumerate() {
                    let text = vals
                        .trim_matches(|c| c == '[' || c == ']')
                        .split(',')
                        .filter(|v| !v.is_empty())
                        .fold(tpl.to_string(), |acc, v| acc.replacen('#', v, 1));
                    conn.execute(
                        r#"INSERT INTO character_mod_lines (game, character, owner_type, owner_id, line_index, kind, text, template, "values") VALUES (?1, 'T', 'item', ?2, ?3, 'explicit', ?4, ?5, ?6)"#,
                        (g, id, li as i64, text, tpl, vals),
                    )
                    .unwrap();
                }
            }
            for (var, v) in k.config {
                config::save_input(&conn, g, "T", var, Some(v.clone())).unwrap();
            }
            let v = match calculate(&conn, &game_db, g, "T", 1) {
                Ok(r) => serde_json::to_value(&r).unwrap(),
                Err(e) => JsonValue::String(format!("ERR {e}")),
            };
            all.insert(format!("{ci:02} {g} {}", k.class), v);
        }
        std::fs::write(&out, serde_json::to_string_pretty(&JsonValue::Object(all)).unwrap()).unwrap();
    }
}
