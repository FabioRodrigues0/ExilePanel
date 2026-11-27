use std::sync::Mutex;
use pob_engine::{EngineHandle, EnginePool};
use serde_json::{json, Value};

#[derive(Default)]
pub struct PobEngine {
    pub engine: Mutex<Option<EngineHandle>>,
    pub pool: Mutex<Option<EnginePool>>,
    pub loaded: Mutex<Option<(String, String)>>,
}

pub const MOD_FIELDS: &[&str] = &[
    "enchantMods",
    "runeMods",
    "implicitMods",
    "explicitMods",
    "craftedMods",
    "fracturedMods",
    "scourgeMods",
];

pub fn flatten_mods(data: &mut Value) {
    let Some(items) = data.get_mut("equipment").and_then(Value::as_array_mut) else {
        return;
    };
    for item in items {
        for field in MOD_FIELDS {
            let Some(arr) = item.get_mut(*field).and_then(Value::as_array_mut) else {
                continue;
            };
            for m in arr.iter_mut() {
                if m.is_object() {
                    let s = m
                        .get("description")
                        .or_else(|| m.get("name"))
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    *m = Value::String(s);
                }
            }
        }
    }
}

pub const POWER_STATS: &[(&str, &str)] = &[
    ("CombinedDPS", "CombinedDPS"),
    ("TotalDPS", "TotalDPS"),
    ("AverageDamage", "AverageDamage"),
    ("TotalDotDPS", "TotalDot"),
    ("PoisonDPS", "PoisonDPS"),
    ("BleedDPS", "BleedDPS"),
    ("IgniteDPS", "IgniteDPS"),
    ("Life", "Life"),
    ("EnergyShield", "EnergyShield"),
    ("Mana", "Mana"),
    ("Spirit", "Spirit"),
    ("Ward", "Ward"),
    ("Armour", "Armour"),
    ("Evasion", "Evasion"),
    ("BlockChance", "Block"),
    ("Str", "Str"),
    ("Dex", "Dex"),
    ("Int", "Int"),
    ("Accuracy", "Accuracy"),
    ("FireResist", "FireResistTotal"),
    ("ColdResist", "ColdResistTotal"),
    ("LightningResist", "LightningResistTotal"),
    ("ChaosResist", "ChaosResistTotal"),
    ("LifeRegenRecovery", "LifeRegen"),
    ("ManaRegenRecovery", "ManaRegen"),
    ("MovementSpeedMod", "MovementSpeedInc"),
    ("CritChance", "CritChance"),
    ("TotalEHP", "TotalEHP"),
];

pub fn round1(x: f64) -> f64 {
    (x * 10.0).round() / 10.0
}

pub fn node_power_lua(add: &[i64], remove: &[i64]) -> String {
    let ids = |v: &[i64]| v.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(",");
    let keys = POWER_STATS.iter().map(|(p, _)| format!("{p:?}")).collect::<Vec<_>>().join(",");
    format!(
        r#"
local build = main.modes["BUILD"]
local calcsTab = build.calcsTab
local mode = build.viewMode; build.viewMode = "CALCS"
local calcFunc, calcBase = calcsTab:GetMiscCalculator()
build.viewMode = mode
local function set(ids)
  local s = {{}}
  for _, id in ipairs(ids) do local n = build.spec.nodes[id]; if n then s[n] = true end end
  return s
end
local withOut = calcFunc({{ addNodes = set({{{add}}}), removeNodes = set({{{rem}}}) }})
local keys = {{{keys}}}
local base, wth = {{}}, {{}}
for _, k in ipairs(keys) do base[k] = calcBase[k]; wth[k] = withOut[k] end
return {{ base = base, with = wth }}
"#,
        add = ids(add),
        rem = ids(remove),
        keys = keys,
    )
}

pub fn deltas_from(out: &Value) -> Vec<crate::calc::StatDelta> {
    deltas_between(&out["base"], &out["with"])
}

pub fn deltas_between(base: &Value, with: &Value) -> Vec<crate::calc::StatDelta> {
    let mut deltas: Vec<crate::calc::StatDelta> = POWER_STATS
        .iter()
        .filter_map(|(pob, ours)| {
            let b = base.get(*pob).and_then(Value::as_f64).unwrap_or(0.0);
            let w = with.get(*pob).and_then(Value::as_f64).unwrap_or(0.0);
            let delta = w - b;
            if delta.abs() < 1e-6 {
                return None;
            }
            Some(crate::calc::StatDelta {
                stat: (*ours).to_string(),
                base: round1(b),
                delta: round1(delta),
                pct: if b.abs() > 1e-9 { round1(delta / b * 100.0) } else { 0.0 },
            })
        })
        .collect();
    deltas.sort_by(|a, b| {
        let rank = |d: &crate::calc::StatDelta| {
            if d.stat == "CombinedDPS" {
                f64::INFINITY
            } else if d.base.abs() > 1e-9 {
                d.pct.abs()
            } else {
                d.delta.abs()
            }
        };
        rank(b).total_cmp(&rank(a))
    });
    deltas
}

pub fn pob_slot(inventory_id: &str, x: Option<i64>) -> Option<String> {
    let n = x.unwrap_or(0) + 1;
    Some(match inventory_id {
        "Weapon" => "Weapon 1".into(),
        "Offhand" => "Weapon 2".into(),
        "Weapon2" => "Weapon 1 Swap".into(),
        "Offhand2" => "Weapon 2 Swap".into(),
        "Helm" => "Helmet".into(),
        "BodyArmour" => "Body Armour".into(),
        "Gloves" => "Gloves".into(),
        "Boots" => "Boots".into(),
        "Amulet" => "Amulet".into(),
        "Ring" => "Ring 1".into(),
        "Ring2" => "Ring 2".into(),
        "Belt" => "Belt".into(),
        "Flask" => format!("Flask {n}"),
        "Charm" => format!("Charm {n}"),
        _ => return None,
    })
}

pub fn item_contrib_lua(slot: &str) -> String {
    let keys = POWER_STATS.iter().map(|(p, _)| format!("{p:?}")).collect::<Vec<_>>().join(",");
    format!(
        r#"
local build = main.modes["BUILD"]
local calcsTab = build.calcsTab
local mode = build.viewMode; build.viewMode = "CALCS"
local calcFunc, calcBase = calcsTab:GetMiscCalculator()
build.viewMode = mode
local withOut = calcFunc({{ repSlotName = {slot:?} }})
local keys = {{{keys}}}
local base, wth = {{}}, {{}}
for _, k in ipairs(keys) do base[k] = calcBase[k]; wth[k] = withOut[k] end
return {{ base = base, with = wth }}
"#
    )
}

pub fn support_contrib_lua(group: Option<i64>, name: &str) -> String {
    let keys = POWER_STATS.iter().map(|(p, _)| format!("{p:?}")).collect::<Vec<_>>().join(",");
    let group_expr = match group {
        Some(g) => format!("{g}"),
        None => "nil".into(),
    };
    format!(
        r#"
local build = main.modes["BUILD"]
local sgl = build.skillsTab.socketGroupList
local name = {name:?}
local needle = name:lower()
local function norm(s) return (tostring(s or "")):lower() end
local function gemName(gem)
  return gem.nameSpec or (gem.gemData and gem.gemData.grantedEffect and gem.gemData.grantedEffect.name)
end
local function findIn(group, partial)
  if not group then return nil end
  for _, gem in ipairs(group.gemList or {{}}) do
    if gem.gemData then
      local gn = norm(gemName(gem))
      if gn ~= "" then
        if not partial and gn == needle then return gem end
        if partial and (gn:find(needle, 1, true) or needle:find(gn, 1, true)) then return gem end
      end
    end
  end
end
local groups = {{}}
if sgl[{group_expr}] then groups[1] = {{ sgl[{group_expr}], {group_expr} }} end
for i, g in ipairs(sgl) do groups[#groups + 1] = {{ g, i }} end
local target, targetGroupIdx
for _, partial in ipairs({{ false, true }}) do
  for _, pair in ipairs(groups) do
    target = findIn(pair[1], partial)
    if target then targetGroupIdx = pair[2]; break end
  end
  if target then break end
end
if not target then return {{ err = "support não encontrado: " .. name }} end
local prevMain = build.mainSocketGroup
if targetGroupIdx then build.mainSocketGroup = targetGroupIdx end
local calcFunc, calcBase = build.calcsTab:GetMiscCalculator(build)
local enabled = target.enabled
target.enabled = (enabled == false)
local ok, out = pcall(calcFunc, nil)
target.enabled = enabled
build.mainSocketGroup = prevMain
if not ok or not out then return {{ err = "recalc falhou" }} end
local keys = {{{keys}}}
local onT, offT = {{}}, {{}}
for _, k in ipairs(keys) do onT[k] = calcBase[k]; offT[k] = out[k] end
return {{ on = onT, off = offT }}
"#
    )
}

pub fn deltas_support(on: &Value, off: &Value, gain: bool) -> Vec<crate::calc::StatDelta> {
    let mut deltas: Vec<crate::calc::StatDelta> = POWER_STATS
        .iter()
        .filter_map(|(pob, ours)| {
            let b = on.get(*pob).and_then(Value::as_f64).unwrap_or(0.0);
            let o = off.get(*pob).and_then(Value::as_f64).unwrap_or(0.0);
            let delta = if gain { b - o } else { o - b };
            if delta.abs() < 1e-6 {
                return None;
            }
            Some(crate::calc::StatDelta {
                stat: (*ours).to_string(),
                base: round1(b),
                delta: round1(delta),
                pct: if b.abs() > 1e-9 { round1(delta / b * 100.0) } else { 0.0 },
            })
        })
        .collect();
    deltas.sort_by(|a, b| {
        let rank = |d: &crate::calc::StatDelta| {
            if d.stat == "CombinedDPS" {
                f64::INFINITY
            } else if d.base.abs() > 1e-9 {
                d.pct.abs()
            } else {
                d.delta.abs()
            }
        };
        rank(b).total_cmp(&rank(a))
    });
    deltas
}

pub fn scatter_nodes(
    pool: &EnginePool,
    nodes: &[i64],
    remove: bool,
) -> Result<Vec<(i64, Vec<crate::calc::StatDelta>)>, String> {
    if nodes.is_empty() {
        return Ok(vec![]);
    }
    let stats: Vec<&str> = POWER_STATS.iter().map(|(p, _)| *p).collect();
    let per = nodes.len().div_ceil(pool.size().max(1)).max(1);
    let chunks: Vec<Value> = nodes
        .chunks(per)
        .map(|c| json!({ "nodes": c, "stats": stats, "remove": remove }))
        .collect();
    let results = pool
        .scatter("node_power_batch", chunks)
        .map_err(|e| format!("pool scatter: {e}"))?;
    let mut out = Vec::with_capacity(nodes.len());
    for r in &results {
        let base = &r["base"];
        for row in r["nodes"].as_array().into_iter().flatten() {
            let id = row["id"].as_i64().unwrap_or(0);
            if row["with"].is_null() {
                continue;
            }
            out.push((id, deltas_between(base, &row["with"])));
        }
    }
    Ok(out)
}

pub fn call(engine: &EngineHandle, method: &str, params: Value) -> Result<Value, String> {
    engine
        .call(method, params)
        .map(|o| o.result)
        .map_err(|e| format!("pob-engine {method}: {e}"))
}
