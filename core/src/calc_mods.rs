// ModDb do Calculator (2026-10-21): os mods da personagem e a avaliação das
// condições de cada um, como o Classes/ModStore.lua do PoB (`EvalMod`,
// `GetCondition`, `GetMultiplier`, `GetStat`).
//
// Um mod conta numa consulta se as flags/keywords batem com o contexto
// (`Cfg`, o `cfg` do PoB) e todas as tags passam. As tags chegam já com os
// números da linha (`resolve_tags`: `$slot` → número, `{SlotName}` → id do
// item, `{Hand}` → MainHand/OffHand). Tags que ainda não sabemos avaliar são
// recusadas logo na entrada (`unsupported_tag`) — a linha fica nas ignoradas
// com a razão, nunca conta em silêncio.
//
// Condições/multiplicadores vêm de três sítios, como no PoB: automáticos
// (armas, atributos, nível — `conditions`/`multipliers`), mods FLAG
// "Condition:X" / BASE "Multiplier:X" (itens, passivas, configuração) e, no
// cálculo de cada skill, as condições do "main skill" (`SkillCtx.conds`, ex.
// AttackedRecently, Shapeshifted).
use super::Contribution;
use serde_json::Value as JsonValue;
use std::cell::Cell;
use std::collections::{HashMap, HashSet};

// Contexto duma consulta. `skill` = está a calcular-se uma skill (usa
// `ModDb.skill` pras tags SkillName/SkillType/SocketedIn...).
#[derive(Clone, Copy, Default)]
pub struct Cfg {
    pub flags: i64,
    pub keyword_flags: i64,
    pub hand: u8,
    pub skill: bool,
    // `skillCond.CriticalStrike` do PoB: o dotCfg dos ailments conta como
    // crítico ("Magnitude of Ailments you inflict with Critical Hits").
    pub crit: bool,
}

pub const GLOBAL: Cfg = Cfg {
    flags: 0,
    keyword_flags: 0,
    hand: 0,
    skill: false,
    crit: false,
};

const MATCH_ALL: i64 = 0x4000_0000;

// A skill em cálculo (o `skillCfg` do PoB).
#[derive(Default)]
pub struct SkillCtx {
    pub name: String,
    pub id: String,
    pub types: HashSet<String>,
    pub base_flags: HashSet<String>,
    pub gem: Option<GemInfo>,
    // Item onde a gem está (SocketedIn).
    pub host: Option<String>,
    // Condições do "main skill" (CalcPerform.lua `doActorAttribsConditions`).
    pub conds: HashSet<String>,
    // Parte em cálculo (1 = primeira), pras tags SkillPart.
    pub part: i64,
    // `skillDist` (CalcActiveSkill): distância ao inimigo da Configuração —
    // meleeDistance (melee) ou projectileDistance; p/ DistanceRamp.
    pub dist: f64,
}

// Dados da gem pra `gemIsType`: nome (minúsculas), tags e requisitos.
#[derive(Clone, Default)]
pub struct GemInfo {
    pub name: String,
    pub tags: HashSet<String>,
    pub reqs: HashMap<String, f64>,
}

// CalcTools.lua `calcLib.gemIsType` (com includeTransfigured). Fica de fora
// "corrupted" (a API não diz se a gem está corrompida).
pub fn gem_is_type(g: &GemInfo, kw: &str) -> bool {
    let t = |x: &str| g.tags.contains(x);
    match kw {
        "all" => true,
        "elemental" => t("fire") || t("cold") || t("lightning"),
        "aoe" => t("area"),
        "trap or mine" => t("trap") || t("mine"),
        "active skill" | "grants_active_skill" | "skill" => t("grants_active_skill") && !t("support"),
        "non-vaal" => !t("vaal"),
        "non-exceptional" => !t("exceptional"),
        _ => {
            g.name == kw
                || g.name.strip_prefix("vaal ") == Some(kw)
                // Transfiguradas: "Frostblink of Wintry Blast" conta como "frostblink".
                || g.name.strip_prefix(kw).is_some_and(|r| r.starts_with(" of "))
                || t(kw)
        }
    }
}

// Nome base duma skill transfigurada ("Hexblast of Contradiction" → "hexblast").
fn base_skill_name(n: &str) -> String {
    let n = n.to_lowercase();
    match n.find(" of ") {
        Some(i) => n[..i].to_string(),
        None => n,
    }
}

#[derive(Debug, Clone)]
pub struct Mod {
    pub name: String,
    pub kind: String,
    pub value: f64,
    pub source: String,
    pub flags: i64,
    pub keyword_flags: i64,
    // 1/2 = só pra ataques com a arma dessa mão (accuracy / crit multi
    // locais, como o PoB converte em Item.lua); 0 = global.
    pub hand: u8,
    pub tags: Vec<JsonValue>,
    pub used: Cell<bool>,
}

impl Mod {
    fn flags_match(&self, cfg: Cfg) -> bool {
        let kw = self.keyword_flags & !MATCH_ALL;
        let kw_ok = kw == 0
            || if self.keyword_flags & MATCH_ALL != 0 {
                cfg.keyword_flags & kw == kw
            } else {
                cfg.keyword_flags & kw != 0
            };
        self.flags & !cfg.flags == 0 && kw_ok && (self.hand == 0 || self.hand == cfg.hand)
    }
}

#[derive(Default)]
pub struct ModDb {
    pub mods: Vec<Mod>,
    pub conditions: HashMap<String, bool>,
    pub multipliers: HashMap<String, f64>,
    // Stats já calculadas (o `output` do PoB) pras tags PerStat/StatThreshold.
    pub stats: HashMap<String, f64>,
    pub enemy: Option<Box<ModDb>>,
    // SkillType numérico (como vem nas tags) → nome (como nas skills).
    pub skill_types: HashMap<i64, String>,
    pub skill: Option<SkillCtx>,
    // O que o build usa, pra visibilidade da Configuração (calc_config.rs);
    // cada skill junta os seus mods antes de os tirar.
    pub used: Option<Box<super::config::Used>>,
    // Início dos mods da skill em cálculo (`mods[skill_start..]` = o
    // `skillModList` do PoB; os anteriores = o `modDB` pai). 0 = sem skill.
    pub skill_start: usize,
    // `slotCfg.slotName` do CalcDefence (defesas por item): com ele as tags
    // SlotName ("X% increased Armour from Equipped Body Armour") contam; sem
    // ele (o resto do cálculo) não, como o PoB sem `cfg.slotName`.
    pub slot_name: Option<String>,
    depth: Cell<u8>,
    // Índice nome → posições em `mods` (o PoB guarda os mods por nome numa
    // tabela). Antes cada pergunta (`of`/`sum_c`/…) percorria TODOS os mods —
    // o maior custo do calc depois da F0 (perf/2026-11-10). Mantido
    // preguiçosamente: `mods` só cresce (push/extend) exceto em
    // `truncate_mods`/`retain_mods`, que o acertam; um encolhimento por fora
    // é detetado (len menor) e reconstrói tudo.
    index: std::cell::RefCell<ModIndex>,
}

#[derive(Default)]
struct ModIndex {
    len: usize,
    by_name: HashMap<String, Vec<u32>>,
}

// Tags que sabemos avaliar (ModStore.lua `EvalMod`). GlobalEffect/Global
// passam (o PoB também não as avalia ali).
const SUPPORTED: &[&str] = &[
    "Global", "GlobalEffect", "IgnoreCond", "Condition", "ActorCondition", "Multiplier", "MultiplierThreshold",
    "PerStat", "PercentStat", "StatThreshold", "Limit", "SkillName", "SkillId", "SkillPart",
    "SkillType", "GemTag", "BaseFlag", "SocketedIn", "ModFlagOr", "KeywordFlagAnd", "DistanceRamp",
    "SlotName",
];

// `ModStore:ScaleAddMod`: valor escalado como o PoB arredonda — mods de
// alta precisão (data.highPrecisionMods: 2 casas) ou com decimais (1 casa)
// arredondam pra baixo; os outros truncam (m_modf) depois de round(…, 2).
pub fn scale_mod_value(name: &str, kind: &str, v: f64, scale: f64) -> f64 {
    const HIGH: &[&str] = &[
        "CritChance", "SelfCritChance", "LifeRegenPercent", "ManaRegenPercent", "EnergyShieldRegenPercent",
        "WardRegenPercent", "LifeRegen", "ManaRegen", "EnergyShieldRegen", "WardRegen", "RageRegen",
        "LifeDegenPercent", "ManaDegenPercent", "EnergyShieldDegenPercent", "LifeDegen", "ManaDegen",
    ];
    let precision = if kind == "BASE" && HIGH.contains(&name) {
        Some(2)
    } else if v.fract() != 0. {
        Some(1)
    } else {
        None
    };
    match precision {
        Some(p) => {
            let pw = 10f64.powi(p);
            (v * scale * pw).floor() / pw
        }
        None => ((v * scale * 100.).round() / 100.).trunc(),
    }
}

pub fn unsupported_tag(tags: &[JsonValue]) -> Option<String> {
    for t in tags {
        let ty = t["type"].as_str().unwrap_or("?");
        if !SUPPORTED.contains(&ty) {
            return Some(ty.to_string());
        }
        // Atores além do inimigo (minions, aliados, "parent") ainda não.
        // PerStat do "parent" sem actor pai (mods do jogador, ex. "per 10
        // Devotion"): ModStore usa o próprio — é o que o PerStat aqui faz.
        if let Some(a) = t["actor"].as_str().filter(|a| !(*a == "parent" && ty == "PerStat")) {
            if a != "enemy" && a != "player" {
                return Some(format!("{ty} ({a})"));
            }
        }
        // Cor/nº de sockets e distância: sem dados ainda.
        if ty == "SocketedIn" && (t.get("socketColor").is_some() || t.get("sockets").is_some() || t.get("slotType").is_some()) {
            return Some("SocketedIn (socket colour)".into());
        }
        if ty == "SkillName" && t.get("summonSkill").is_some() {
            return Some("SkillName (minion)".into());
        }
    }
    None
}

// Valores das tags: `$slot`/`$ratio`/`$product` → números da linha,
// `{SlotName}` → id do item, `{Hand}` → MainHand/OffHand.
pub fn resolve_tags(
    tags: &JsonValue,
    values: &[f64],
    item: Option<&str>,
    hand: u8,
) -> Option<Vec<JsonValue>> {
    fn walk(v: &JsonValue, values: &[f64], item: Option<&str>, hand: u8) -> Option<JsonValue> {
        Some(match v {
            JsonValue::Object(o) if o.keys().any(|k| k.starts_with('$')) => {
                JsonValue::from(super::eval(v, values)?)
            }
            JsonValue::Object(o) => JsonValue::Object(
                o.iter()
                    .map(|(k, x)| Some((k.clone(), walk(x, values, item, hand)?)))
                    .collect::<Option<_>>()?,
            ),
            JsonValue::Array(a) => JsonValue::Array(
                a.iter()
                    .map(|x| walk(x, values, item, hand))
                    .collect::<Option<_>>()?,
            ),
            JsonValue::String(s) if s.contains("{SlotName}") => {
                JsonValue::from(s.replace("{SlotName}", item?))
            }
            JsonValue::String(s) if s.contains("{Hand}") => JsonValue::from(s.replace(
                "{Hand}",
                if hand == 2 { "OffHand" } else { "MainHand" },
            )),
            _ => v.clone(),
        })
    }
    match tags {
        JsonValue::Array(a) => a.iter().map(|t| walk(t, values, item, hand)).collect(),
        _ => Some(vec![]),
    }
}

// Lista de `var`/`varList` duma tag.
fn vars(t: &JsonValue, one: &str, list: &str) -> Vec<String> {
    match t.get(list).and_then(|l| l.as_array()) {
        Some(a) => a.iter().filter_map(|v| v.as_str().map(String::from)).collect(),
        None => t[one].as_str().map(|s| vec![s.to_string()]).unwrap_or_default(),
    }
}

// Texto curto das condições dum mod, pra lista de linhas não contabilizadas.
pub fn describe_tags(tags: &[JsonValue]) -> String {
    let mut out: Vec<String> = vec![];
    for t in tags {
        let ty = t["type"].as_str().unwrap_or("");
        let neg = if t["neg"].as_bool() == Some(true) { "not " } else { "" };
        let v = vars(t, "var", "varList").join("/");
        let s = match ty {
            "Condition" => format!("{neg}{v}"),
            "ActorCondition" => format!("enemy {neg}{v}"),
            "Multiplier" | "MultiplierThreshold" => format!("per {v}"),
            "PerStat" | "PercentStat" | "StatThreshold" => {
                format!("{} {}", ty, vars(t, "stat", "statList").join("/"))
            }
            "SkillName" => format!("skill {}", vars(t, "skillName", "skillNameList").join("/")),
            "SkillType" | "SkillId" | "GemTag" | "BaseFlag" | "SocketedIn" => "only certain skills".into(),
            "SlotName" => format!("{neg}from equipped {}", vars(t, "slotName", "slotNameList").join("/")),
            _ => continue,
        };
        out.push(s);
    }
    out.dedup();
    out.join(", ")
}

impl ModDb {
    pub fn add(&mut self, name: &str, kind: &str, value: f64, source: &str) {
        self.add_full(name, kind, value, source, 0, 0, 0);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn add_full(
        &mut self,
        name: &str,
        kind: &str,
        value: f64,
        source: &str,
        flags: i64,
        keyword_flags: i64,
        hand: u8,
    ) {
        self.add_tagged(name, kind, value, source, flags, keyword_flags, hand, vec![]);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn add_tagged(
        &mut self,
        name: &str,
        kind: &str,
        value: f64,
        source: &str,
        flags: i64,
        keyword_flags: i64,
        hand: u8,
        tags: Vec<JsonValue>,
    ) {
        self.mods.push(Mod {
            name: name.into(),
            kind: kind.into(),
            value,
            source: source.into(),
            flags,
            keyword_flags,
            hand,
            tags,
            used: Default::default(),
        });
    }

    pub fn set_stat(&mut self, k: &str, v: f64) {
        self.stats.insert(k.to_string(), v);
    }

    // Valor do mod neste contexto, ou None se não conta (`EvalMod`).
    pub fn value(&self, m: &Mod, cfg: Cfg) -> Option<f64> {
        if !m.flags_match(cfg) {
            return None;
        }
        if m.tags.is_empty() {
            return Some(m.value);
        }
        // Condições que dependem de mods que dependem de condições...
        if self.depth.get() > 6 {
            return None;
        }
        self.depth.set(self.depth.get() + 1);
        let r = self.eval_tags(m, cfg);
        self.depth.set(self.depth.get() - 1);
        r
    }

    fn eval_tags(&self, m: &Mod, cfg: Cfg) -> Option<f64> {
        let mut value = m.value;
        let num = |t: &JsonValue, k: &str| t.get(k).and_then(|v| v.as_f64());
        let skill = if cfg.skill { self.skill.as_ref() } else { None };
        for t in &m.tags {
            let neg = t["neg"].as_bool() == Some(true);
            let target = |t: &JsonValue| -> Option<&ModDb> {
                match t["actor"].as_str() {
                    Some("enemy") => self.enemy.as_deref(),
                    _ => Some(self),
                }
            };
            match t["type"].as_str().unwrap_or("") {
                "Multiplier" => {
                    let db = target(t)?;
                    let base: f64 = vars(t, "var", "varList").iter().map(|v| db.multiplier(v, cfg)).sum();
                    let div = t["divVar"].as_str().map(|v| self.multiplier(v, cfg)).or(num(t, "div")).unwrap_or(1.);
                    let mut mult = (base / div + 0.0001).floor();
                    let limit = num(t, "limit").or_else(|| t["limitVar"].as_str().map(|v| self.multiplier(v, cfg)));
                    let (mut lim_total, mut lim_neg) = (None, None);
                    if let Some(l) = limit {
                        if t["limitTotal"].as_bool() == Some(true) {
                            lim_total = Some(l);
                        } else if t["limitNegTotal"].as_bool() == Some(true) {
                            lim_neg = Some(l);
                        } else {
                            mult = mult.min(l);
                        }
                    }
                    if t["invert"].as_bool() == Some(true) && mult != 0. {
                        mult = 1. / mult;
                    }
                    value = value * mult + num(t, "base").unwrap_or(0.);
                    if let Some(l) = lim_total {
                        value = value.min(l);
                    }
                    if let Some(l) = lim_neg {
                        value = value.max(l);
                    }
                }
                // ModStore `DistanceRamp`: valor × rampa linear na distância
                    // da skill (`ramp = {{d0,f0},{d1,f1},…}`); sem skill → não conta.
                "DistanceRamp" => {
                    let dist = self.skill.as_ref().map(|s| s.dist).filter(|d| *d > 0.)?;
                    let ramp: Vec<(f64, f64)> = t["ramp"]
                        .as_array()?
                        .iter()
                        .filter_map(|p| Some((p.get(0)?.as_f64()?, p.get(1)?.as_f64()?)))
                        .collect();
                    let (first, last) = (*ramp.first()?, *ramp.last()?);
                    let f = if dist <= first.0 {
                        first.1
                    } else if dist >= last.0 {
                        last.1
                    } else {
                        ramp.windows(2)
                            .find(|w| dist <= w[1].0)
                            .map(|w| w[0].1 + (w[1].1 - w[0].1) * (dist - w[0].0) / (w[1].0 - w[0].0))
                            .unwrap_or(last.1)
                    };
                    value *= f;
                }
                "MultiplierThreshold" => {
                    let db = target(t)?;
                    let mult: f64 = vars(t, "var", "varList").iter().map(|v| db.multiplier(v, cfg)).sum();
                    let threshold = num(t, "threshold")
                        .or_else(|| t["thresholdVar"].as_str().map(|v| db.multiplier(v, cfg)))
                        .unwrap_or(0.);
                    let upper = t["upper"].as_bool() == Some(true);
                    let equals = t["equals"].as_bool() == Some(true);
                    if (upper && mult > threshold) || (equals && mult != threshold) || (!upper && mult < threshold) {
                        return None;
                    }
                }
                "PerStat" => {
                    let base: f64 = vars(t, "stat", "statList").iter().map(|s| self.stat(s)).sum();
                    let div = t["divVar"].as_str().map(|v| self.multiplier(v, cfg)).or(num(t, "div")).unwrap_or(1.);
                    let mut mult = (base / div + 0.0001).floor();
                    let mut lim_total = None;
                    if let Some(l) = num(t, "limit").or_else(|| t["limitVar"].as_str().map(|v| self.multiplier(v, cfg))) {
                        if t["limitTotal"].as_bool() == Some(true) {
                            lim_total = Some(l);
                        } else {
                            mult = mult.min(l);
                        }
                    }
                    value = value * mult + num(t, "base").unwrap_or(0.);
                    if let Some(l) = lim_total {
                        value = value.min(l);
                    }
                }
                "PercentStat" => {
                    let base: f64 = vars(t, "stat", "statList").iter().map(|s| self.stat(s)).sum();
                    let pct = num(t, "percent").or_else(|| t["percentVar"].as_str().map(|v| self.multiplier(v, cfg)));
                    let mut mult = base * pct.map_or(1., |p| p / 100.);
                    if t["floor"].as_bool() == Some(true) {
                        mult = mult.floor();
                    }
                    let mut lim_total = None;
                    if let Some(l) = num(t, "limit").or_else(|| t["limitVar"].as_str().map(|v| self.multiplier(v, cfg))) {
                        if t["limitTotal"].as_bool() == Some(true) {
                            lim_total = Some(l);
                        } else {
                            mult = mult.min(l);
                        }
                    }
                    value = (value * mult + num(t, "base").unwrap_or(0.)).ceil();
                    if let Some(l) = lim_total {
                        value = value.min(l);
                    }
                }
                "StatThreshold" => {
                    let stat: f64 = vars(t, "stat", "statList").iter().map(|s| self.stat(s)).sum();
                    let mut threshold = num(t, "threshold")
                        .or_else(|| t["thresholdStat"].as_str().map(|s| self.stat(s)))
                        .unwrap_or(0.);
                    if let Some(p) = num(t, "thresholdPercent")
                        .or_else(|| t["thresholdPercentVar"].as_str().map(|v| self.multiplier(v, cfg)))
                    {
                        threshold *= p / 100.;
                    }
                    let upper = t["upper"].as_bool() == Some(true);
                    if (upper && stat > threshold) || (!upper && stat < threshold) {
                        return None;
                    }
                }
                "Limit" => {
                    let l = num(t, "limit")
                        .or_else(|| t["limitVar"].as_str().map(|v| self.multiplier(v, cfg)))
                        .unwrap_or(0.);
                    value = if neg { value.max(-l) } else { value.min(l) };
                }
                "Condition" => {
                    let m = vars(t, "var", "varList").iter().any(|v| self.condition(v, cfg));
                    if m == neg {
                        return None;
                    }
                }
                "ActorCondition" => {
                    let db = target(t)?;
                    let vs = vars(t, "var", "varList");
                    let m = !vs.is_empty() && vs.iter().any(|v| db.condition(v, GLOBAL));
                    if m == neg {
                        return None;
                    }
                }
                "SkillName" => {
                    let s = skill?;
                    let names = vars(t, "skillName", "skillNameList");
                    let m = if t["includeTransfigured"].as_bool() == Some(true) {
                        let me = base_skill_name(&s.name);
                        names.iter().any(|n| base_skill_name(n) == me)
                    } else if t["partialMatch"].as_bool() == Some(true) {
                        names.iter().any(|n| s.name.contains(&n.to_lowercase()))
                    } else {
                        names.iter().any(|n| n.to_lowercase() == s.name)
                    };
                    if m == neg {
                        return None;
                    }
                }
                "SkillId" => {
                    if skill?.id != t["skillId"].as_str()? {
                        return None;
                    }
                }
                "SkillPart" => {
                    let parts: Vec<f64> = match t.get("skillPartList").and_then(|l| l.as_array()) {
                        Some(a) => a.iter().filter_map(|x| x.as_f64()).collect(),
                        None => num(t, "skillPart").into_iter().collect(),
                    };
                    let me = skill?.part as f64;
                    if parts.contains(&me) == neg {
                        return None;
                    }
                }
                "SkillType" => {
                    let s = skill?;
                    let ids: Vec<i64> = match t.get("skillTypeList").and_then(|l| l.as_array()) {
                        Some(a) => a.iter().filter_map(|x| x.as_i64()).collect(),
                        None => t["skillType"].as_i64().into_iter().collect(),
                    };
                    let mut m = false;
                    for id in ids {
                        // Sem o mapa (Admin antigo) não dá pra decidir.
                        if s.types.contains(self.skill_types.get(&id)?) {
                            m = true;
                        }
                    }
                    if m == neg {
                        return None;
                    }
                }
                "GemTag" => {
                    let g = skill?.gem.as_ref();
                    let tags = vars(t, "gemTag", "gemTagList");
                    let m = g.is_some_and(|g| tags.iter().any(|x| g.tags.contains(&x.to_lowercase())));
                    if m == neg {
                        return None;
                    }
                }
                "BaseFlag" => {
                    let m = skill?.base_flags.contains(t["baseFlag"].as_str()?);
                    if m == neg {
                        return None;
                    }
                }
                "SlotName" => {
                    let slot = self.slot_name.as_deref()?;
                    let m = vars(t, "slotName", "slotNameList").iter().any(|x| *x == slot);
                    if m == neg {
                        return None;
                    }
                }
                "SocketedIn" => {
                    let s = skill?;
                    let mut ok = true;
                    if let Some(slot) = t["slotName"].as_str() {
                        ok &= s.host.as_deref() == Some(slot);
                    }
                    if let Some(kw) = t["keyword"].as_str() {
                        ok &= s.gem.as_ref().is_some_and(|g| gem_is_type(g, kw));
                    }
                    if ok == neg {
                        return None;
                    }
                }
                "ModFlagOr" => {
                    if cfg.flags & t["modFlags"].as_i64()? == 0 {
                        return None;
                    }
                }
                "KeywordFlagAnd" => {
                    let k = t["keywordFlags"].as_i64()?;
                    if cfg.keyword_flags & k != k {
                        return None;
                    }
                }
                // IgnoreCond só serve pra lista de condições usadas (Calcs.lua).
                "Global" | "GlobalEffect" | "IgnoreCond" => {}
                _ => return None,
            }
        }
        Some(value)
    }

    // `GetCondition`: automáticas, do "main skill", ou mod FLAG "Condition:X".
    pub fn condition(&self, var: &str, cfg: Cfg) -> bool {
        match var {
            "MainHandAttack" => return cfg.hand == 1,
            "OffHandAttack" => return cfg.hand == 2,
            "CriticalStrike" if cfg.crit => return true,
            _ => {}
        }
        if cfg.skill && self.skill.as_ref().is_some_and(|s| s.conds.contains(var)) {
            return true;
        }
        self.conditions.get(var).copied().unwrap_or(false)
            || self.flag(&format!("Condition:{var}"), cfg)
    }

    // `GetMultiplier`: override > automático + mods BASE "Multiplier:X".
    pub fn multiplier(&self, var: &str, cfg: Cfg) -> f64 {
        let n = format!("Multiplier:{var}");
        if let Some(o) = self.override_c(&n, cfg) {
            return o;
        }
        self.multipliers.get(var).copied().unwrap_or(0.) + self.sum_c("BASE", &[&n], cfg)
    }

    pub fn stat(&self, s: &str) -> f64 {
        self.stats.get(s).copied().unwrap_or(0.)
    }

    /// Posições (por ordem de inserção) dos mods com um destes nomes.
    fn positions(&self, names: &[&str]) -> Vec<u32> {
        let mut ix = self.index.borrow_mut();
        if ix.len > self.mods.len() {
            *ix = ModIndex::default();
        }
        for i in ix.len..self.mods.len() {
            ix.by_name.entry(self.mods[i].name.clone()).or_default().push(i as u32);
        }
        ix.len = self.mods.len();
        match names {
            [] => vec![],
            [one] => ix.by_name.get(*one).cloned().unwrap_or_default(),
            _ => {
                let mut out: Vec<u32> = names.iter().filter_map(|n| ix.by_name.get(*n)).flatten().copied().collect();
                out.sort_unstable();
                out.dedup();
                out
            }
        }
    }

    /// `mods.truncate` mantendo o índice certo.
    pub fn truncate_mods(&mut self, len: usize) {
        self.mods.truncate(len);
        if self.skill_start >= len {
            self.skill_start = 0;
        }
        let ix = self.index.get_mut();
        if ix.len > len {
            for v in ix.by_name.values_mut() {
                while v.last().is_some_and(|&i| i as usize >= len) {
                    v.pop();
                }
            }
            ix.len = len;
        }
    }

    /// `mods.retain` + índice reconstruído.
    pub fn retain_mods(&mut self, f: impl FnMut(&Mod) -> bool) {
        self.mods.retain(f);
        *self.index.get_mut() = ModIndex::default();
    }

    // Mods que contam, com o valor já avaliado.
    pub fn of<'a>(
        &'a self,
        kind: &'a str,
        names: &'a [&str],
        cfg: Cfg,
    ) -> impl Iterator<Item = (&'a Mod, f64)> + 'a {
        self.positions(names)
            .into_iter()
            .map(move |i| &self.mods[i as usize])
            .filter(move |m| m.kind == kind)
            .filter_map(move |m| Some((m, self.value(m, cfg)?)))
            .inspect(|(m, _)| m.used.set(true))
    }

    pub fn flag(&self, name: &str, cfg: Cfg) -> bool {
        self.of("FLAG", &[name], cfg).any(|(_, v)| v != 0.)
    }

    // `ModStore:Max`: maior mod MAX.
    pub fn max_c(&self, name: &str, cfg: Cfg) -> Option<f64> {
        self.of("MAX", &[name], cfg).map(|(_, v)| v).reduce(f64::max)
    }

    pub fn override_c(&self, name: &str, cfg: Cfg) -> Option<f64> {
        self.of("OVERRIDE", &[name], cfg).map(|(_, v)| v).next()
    }

    pub fn sum(&self, kind: &str, names: &[&str]) -> f64 {
        self.sum_c(kind, names, GLOBAL)
    }

    pub fn sum_c(&self, kind: &str, names: &[&str], cfg: Cfg) -> f64 {
        self.of(kind, names, cfg).map(|(_, v)| v).sum()
    }

    pub fn more_c(&self, names: &[&str], cfg: Cfg) -> f64 {
        // ModList/ModDB `MoreInternal`: por nome de stat, o produto dos MORE
        // é arredondado a 2 casas (nenhum MORE está em highPrecisionMods), e
        // cada nível arredonda à parte: o `skillModList` (mods da skill) e o
        // `modDB` pai (árvore, items, buffs) — `result * parent:More(...)`.
        let base = self.mods.as_ptr() as usize;
        let size = std::mem::size_of::<Mod>().max(1);
        let mut per: Vec<(&str, bool, f64)> = vec![];
        for (m, v) in self.of("MORE", names, cfg) {
            let idx = (m as *const Mod as usize - base) / size;
            let lvl = self.skill_start > 0 && idx >= self.skill_start;
            match per.iter_mut().find(|p| p.0 == m.name && p.1 == lvl) {
                Some(p) => p.2 *= 1. + v / 100.,
                None => per.push((m.name.as_str(), lvl, 1. + v / 100.)),
            }
        }
        per.iter().fold(1., |a, p| a * (p.2 * 100.).round() / 100.)
    }

    pub fn breakdown(&self, names: &[&str]) -> Vec<Contribution> {
        self.breakdown_c(names, GLOBAL)
    }

    pub fn breakdown_c(&self, names: &[&str], cfg: Cfg) -> Vec<Contribution> {
        let mut out: Vec<Contribution> = vec![];
        for (m, v) in self
            .positions(names)
            .into_iter()
            .map(|i| &self.mods[i as usize])
            .filter(|m| matches!(m.kind.as_str(), "BASE" | "INC" | "MORE"))
            .filter_map(|m| Some((m, self.value(m, cfg)?)))
        {
            // Junta por origem+tipo (ex. 3 linhas do mesmo item).
            match out
                .iter_mut()
                .find(|c| c.source == m.source && c.mod_type == m.kind)
            {
                Some(c) => c.value += v,
                None => out.push(Contribution {
                    source: m.source.clone(),
                    mod_type: m.kind.clone(),
                    value: v,
                }),
            }
        }
        out
    }

    // BASE × (1+INC) × MORE, sobre `names` (o primeiro é o stat; os outros
    // são nomes que também contam, ex. "Defences" pra Armour).
    pub fn calc(&self, base_names: &[&str], inc_names: &[&str], extra_base: f64) -> (f64, f64, f64) {
        self.calc_c(base_names, inc_names, extra_base, GLOBAL)
    }

    pub fn calc_c(
        &self,
        base_names: &[&str],
        inc_names: &[&str],
        extra_base: f64,
        cfg: Cfg,
    ) -> (f64, f64, f64) {
        let base = self.sum_c("BASE", base_names, cfg) + extra_base;
        let inc = self.sum_c("INC", inc_names, cfg);
        let more = self.more_c(inc_names, cfg);
        (base, inc, (base * (1. + inc / 100.) * more).max(0.))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn tagged(db: &mut ModDb, name: &str, kind: &str, v: f64, tags: JsonValue) {
        db.add_tagged(name, kind, v, "t", 0, 0, 0, tags.as_array().unwrap().clone());
    }

    #[test]
    fn conditions_and_multipliers() {
        let mut db = ModDb::default();
        tagged(&mut db, "Damage", "INC", 20., json!([{"type": "Condition", "var": "LowLife"}]));
        tagged(&mut db, "Damage", "INC", 5., json!([{"type": "Multiplier", "var": "PowerCharge"}]));
        tagged(&mut db, "Damage", "INC", 1., json!([{"type": "PerStat", "stat": "Str", "div": 10}]));
        db.set_stat("Str", 105.);
        assert_eq!(db.sum("INC", &["Damage"]), 10.);
        db.add("Condition:LowLife", "FLAG", 1., "Config");
        db.add("Multiplier:PowerCharge", "BASE", 3., "Config");
        assert_eq!(db.sum("INC", &["Damage"]), 20. + 15. + 10.);
        // Inimigo.
        tagged(&mut db, "Damage", "MORE", 100., json!([{"type": "ActorCondition", "actor": "enemy", "var": "Cursed"}]));
        assert_eq!(db.more_c(&["Damage"], GLOBAL), 1.);
        let mut enemy = ModDb::default();
        enemy.conditions.insert("Cursed".into(), true);
        db.enemy = Some(Box::new(enemy));
        assert_eq!(db.more_c(&["Damage"], GLOBAL), 2.);
    }

    #[test]
    fn tags_resolve() {
        let t = json!([{"type": "PerStat", "stat": "Str", "div": {"$slot": 1, "$scale": 1.0}},
                       {"type": "SocketedIn", "slotName": "{SlotName}"},
                       {"type": "Condition", "var": "{Hand}Attack"}]);
        let r = resolve_tags(&t, &[2., 10.], Some("item1"), 2).unwrap();
        assert_eq!(r[0]["div"], json!(10.0));
        assert_eq!(r[1]["slotName"], json!("item1"));
        assert_eq!(r[2]["var"], json!("OffHandAttack"));
        assert_eq!(unsupported_tag(&[json!({"type": "ItemCondition"})]).as_deref(), Some("ItemCondition"));
    }

    // "3% increased Mana Cost Efficiency per 10 Devotion": PerStat do
    // "parent" num mod do jogador = o próprio jogador (ModStore `getActor`).
    #[test]
    fn per_stat_parent_is_self() {
        let t = json!({"type": "PerStat", "actor": "parent", "stat": "Devotion", "div": 10});
        assert_eq!(unsupported_tag(&[t.clone()]), None);
        assert!(unsupported_tag(&[json!({"type": "Condition", "actor": "parent", "var": "X"})]).is_some());
        let mut db = ModDb::default();
        tagged(&mut db, "ManaCostEfficiency", "INC", 3., json!([t]));
        db.set_stat("Devotion", 125.);
        assert_eq!(db.sum("INC", &["ManaCostEfficiency"]), 36.);
    }
}
