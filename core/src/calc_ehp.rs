// Effective Hit Pool e Max Hit por tipo (CalcDefence.lua
// `buildDefenceEstimations`): quanto dano de entrada se aguenta, contando
// pools (vida, mana via MoM, ES, ward), mitigação (resistências, armour,
// redução de dano, dano recebido) e as hipóteses de não ser atingido (evasão,
// block, suppression, deflect).
//
// Usa a configuração do inimigo que o cálculo já tem: dano por tipo
// (`enemy{Tipo}Damage`, input ou placeholder do tipo de boss), penetração,
// overwhelm, crit, nível (accuracy) e o "Enemy Damage Type".
//
// Fica de fora (o PoB tem, aqui não): aegis, guard, aliados que levam dano
// antes, petrified blood (life loss prevention), recoup, ganhos ao levar hit
// (life on block…), Vaal Arctic Armour, conversões de dano do inimigo,
// evitar dano por tipo e block/evasão com sorte/azar.
use std::collections::HashMap;

use serde_json::Value as JsonValue;

use super::mods::{ModDb, GLOBAL};
use super::{Constants, Contribution, Stat};

const TYPES: [&str; 5] = ["Physical", "Lightning", "Cold", "Fire", "Chaos"];

fn elemental(i: usize) -> bool {
    (1..=3).contains(&i)
}

// `calcLib.mod`: (1 + INC/100) × MORE.
fn modv(db: &ModDb, names: &[&str]) -> f64 {
    (1. + db.sum("INC", names) / 100.) * db.more_c(names, GLOBAL)
}

fn round(v: f64) -> f64 {
    v.round()
}

// CalcPerform `calcs.actionSpeedMod` (do inimigo): 1 + (max(−cap,
// TemporalChainsActionSpeed) + ActionSpeed) / 100, com o mínimo
// (`MinimumActionSpeed`) e a redução máxima (`MaximumActionSpeedReduction`).
pub(crate) fn action_speed_mod(enemy: &ModDb, tc_cap: f64) -> (f64, Vec<Contribution>) {
    let tc = enemy.sum("INC", &["TemporalChainsActionSpeed"]);
    let other = enemy.sum("INC", &["ActionSpeed"]);
    let mut m = 1. + (tc.max(-tc_cap) + other) / 100.;
    m = m.max(enemy.max_c("MinimumActionSpeed", GLOBAL).unwrap_or(0.) / 100.);
    if let Some(r) = enemy.max_c("MaximumActionSpeedReduction", GLOBAL) {
        m = m.min((100. - r) / 100.);
    }
    let mut bd = vec![];
    if tc != 0. {
        bd.push(row(&format!("Temporal Chains action speed (%, cap -{tc_cap})"), tc.max(-tc_cap)));
    }
    bd.extend(enemy.breakdown(&["ActionSpeed"]));
    if m != 1. {
        bd.push(row("Enemy action speed (multiplier)", m));
    }
    (m, bd)
}

fn row(source: &str, value: f64) -> Contribution {
    Contribution { source: source.into(), mod_type: "VAL".into(), value }
}

#[derive(Clone, Copy)]
struct Pools {
    ward: f64,
    es: f64,
    mana: f64,
    life: f64,
}

struct Reduced {
    pools: Pools,
    overkill: f64,
    hit_pool_remaining: f64,
}

struct Ehp {
    poe2: bool,
    dr_max: f64,
    armour_ratio: f64,
    max_damage: f64,
    max_iterations: u32,
    speed_up: f64,
    // Por tipo de dano (índice em TYPES).
    shift: [[f64; 5]; 5],
    resist_mult: [f64; 5],
    eff_armour: [f64; 5],
    base_dr: [f64; 5],
    overwhelm: [f64; 5],
    taken_flat: [f64; 5],
    after_mult: [f64; 5],
    damage_reduction: [f64; 5],
    es_bypass: [f64; 5],
    mom: [f64; 5],
    es_protects_mana: bool,
    ward_bypass: f64,
    ward_avoid_break: f64,
    start: Pools,
}

impl Ehp {
    // `calcs.armourReductionF`.
    fn armour_dr(&self, armour: f64, raw: f64) -> f64 {
        if armour == 0. && raw == 0. {
            return 0.;
        }
        armour / (armour + raw * self.armour_ratio) * 100.
    }

    // Multiplicador de resistência × redução para `damage` do tipo `d` já
    // convertido (`damageMitigationMultiplierForType`).
    fn mitigation(&self, damage: f64, d: usize) -> f64 {
        let res = self.resist_mult[d];
        // PoE1: armour contra o dano depois da resistência; PoE2: contra o bruto.
        let raw = if self.poe2 { damage } else { damage * res };
        let armour = self.armour_dr(self.eff_armour[d], raw);
        let total = (armour + self.base_dr[d]).min(self.dr_max);
        res * (1. - (total - self.overwhelm[d]).clamp(0., self.dr_max) / 100.)
    }

    // `calcs.takenHitFromDamage`: dano recebido por tipo de um hit bruto.
    fn taken_from(&self, raw: f64, t: usize) -> [f64; 5] {
        let mut out = [0.; 5];
        for d in 0..5 {
            let pct = self.shift[t][d];
            if pct > 0. || self.taken_flat[d] != 0. {
                let conv = raw * pct / 100.;
                out[d] = round((conv * self.mitigation(conv, d) + self.taken_flat[d]).max(0.) * self.after_mult[d]);
            }
        }
        out
    }

    // `calcs.reducePoolsByDamage` (sem aliados, aegis, guard nem life loss
    // prevention).
    fn reduce(&self, p: Pools, damage: [f64; 5]) -> Reduced {
        let dmg: [f64; 5] = damage.map(|d| if d > 0. { d.ceil() } else { 0. });
        let (mut ward, mut es, mut mana, mut life) = (p.ward.max(0.), p.es.max(0.), p.mana.max(0.), p.life.max(0.));
        let ward_before = ward;
        let mut mom_rem = [f64::INFINITY; 5];
        let mut es_rem = [f64::INFINITY; 5];
        for t in 0..5 {
            if dmg[t] <= 0. {
                continue;
            }
            let m = self.mom[t];
            let max_mom = if m < 1. { life / (1. - m) - life } else { f64::INFINITY };
            let mom_pool = if m < 1. { max_mom.min(mana) } else { mana };
            let life_plus = life + mom_pool;
            let bypass = self.es_bypass[t];
            let es_pool = if bypass > 0. { (life_plus / bypass - life_plus).min(es) } else { es };
            if self.es_protects_mana && bypass < 1. {
                let e = (max_mom * (1. - bypass)).min(es).min(life_plus / (1. - (1. - bypass) * m) - life_plus).floor();
                es_rem[t] = e;
                mom_rem[t] = (max_mom - e).min(mom_pool).floor();
            } else {
                es_rem[t] = es_pool.floor();
                mom_rem[t] = mom_pool.floor();
            }
        }
        let mut overkill = 0.;
        for t in 0..5 {
            let mut rem = dmg[t];
            if rem <= 0. {
                continue;
            }
            if ward > 0. {
                let tmp = (rem * (1. - self.ward_bypass / 100.)).min(ward);
                ward -= tmp;
                rem -= tmp;
            }
            let m = self.mom[t];
            let bypass = self.es_bypass[t];
            if es > 0. && !self.es_protects_mana && bypass < 1. {
                let tmp = (rem * (1. - bypass)).min(es_rem[t]);
                for x in es_rem.iter_mut().filter(|x| x.is_finite()) {
                    *x = (*x - tmp).max(0.);
                }
                es -= tmp;
                rem -= tmp;
            }
            if m > 0. {
                let mut mom_dmg = (rem * m).ceil();
                if self.es_protects_mana && es > 0. && bypass < 1. {
                    let tmp = (mom_dmg * (1. - bypass)).min(es_rem[t]).ceil();
                    for x in es_rem.iter_mut().filter(|x| x.is_finite()) {
                        *x = (*x - tmp).max(0.).floor();
                    }
                    es -= tmp;
                    rem -= tmp;
                    mom_dmg -= tmp;
                }
                let tmp = mom_dmg.min(mom_rem[t]).ceil();
                for x in mom_rem.iter_mut().filter(|x| x.is_finite()) {
                    *x = (*x - tmp).max(0.).floor();
                }
                mana -= tmp;
                rem -= tmp;
            }
            if life > 0. {
                let tmp = rem.min(life);
                life -= tmp;
                rem -= tmp;
            }
            overkill += rem;
        }
        let min_fin = |a: &[f64; 5]| a.iter().copied().filter(|x| x.is_finite()).fold(f64::INFINITY, f64::min);
        let (mr, er) = (min_fin(&mom_rem), min_fin(&es_rem));
        let hit_pool_remaining = (if life >= 1. { life } else { 0. })
            + if mr.is_finite() { mr } else { 0. }
            + if er.is_finite() { er } else { 0. };
        let ward = if ward < ward_before { if self.ward_avoid_break > 0. { ward_before } else { 0. } } else { ward };
        Reduced {
            pools: Pools { ward: ward.floor(), es: es.floor(), mana: mana.floor(), life: life.floor() },
            overkill: overkill.ceil(),
            hit_pool_remaining: hit_pool_remaining.floor(),
        }
    }

    // `numberOfHitsToDie`: tira pools hit a hit (acelerado) até a vida chegar
    // a 0. `cycles` > 1 nas chamadas aceleradas.
    fn hits_to_die(&self, damage_in: [f64; 5], cycles: f64, iterations: &mut u32) -> f64 {
        let per_hit: f64 = damage_in.iter().sum();
        if per_hit == 0. {
            return f64::INFINITY;
        }
        if self.ward_avoid_break >= 1. && self.start.ward > 0. && per_hit < self.start.ward {
            return f64::INFINITY;
        }
        let mut pools = self.start;
        if self.ward_avoid_break < 1. && cycles > 1. {
            pools.ward = 0.;
        }
        let mut num_hits = 0.;
        let mut mult = 1.;
        let mut cycles_ran = false;
        let mut last = None;
        while pools.life > 0. && *iterations < self.max_iterations {
            *iterations += 1;
            let dmg = damage_in.map(|d| if d > 0. { d * mult } else { 0. });
            let r = self.reduce(pools, dmg);
            pools = r.pools;
            if pools.life > 0. && per_hit >= self.max_damage {
                return f64::INFINITY;
            }
            last = Some(r.overkill);
            mult = 1.;
            if !cycles_ran && pools.life > 0. && *iterations < self.max_iterations {
                let faster = damage_in.map(|d| d * self.speed_up);
                let n = self.hits_to_die(faster, cycles * self.speed_up, iterations);
                mult = ((n - 1.) * self.speed_up - 1.).max(1.);
                if mult.is_infinite() {
                    return f64::INFINITY;
                }
                cycles_ran = true;
            }
            num_hits += mult;
        }
        if pools.life == 0. && cycles == 1. {
            if let Some(o) = last {
                num_hits -= o / per_hit;
            }
        }
        if pools.life >= 0. && per_hit * num_hits >= self.max_damage {
            return f64::INFINITY;
        }
        if num_hits.is_nan() {
            return 0.;
        }
        num_hits.max(0.)
    }
}

pub(crate) struct Inputs<'a> {
    pub poe2: bool,
    pub c: &'a Constants,
    pub input: &'a HashMap<String, JsonValue>,
    pub placeholder: &'a HashMap<String, JsonValue>,
}

pub(crate) fn compute(db: &ModDb, stats: &mut HashMap<String, Stat>, x: Inputs) {
    let Inputs { poe2, c, input, placeholder } = x;
    let num = |k: &str| -> Option<f64> {
        let p = |m: &HashMap<String, JsonValue>| m.get(k).and_then(|v| v.as_f64().or_else(|| v.as_str()?.trim().parse().ok()));
        p(input).or_else(|| p(placeholder))
    };
    let st = |k: &str| stats.get(k).map_or(0., |s| s.value);
    let misc = |k: &str| c.k("misc", k);
    let category = input.get("enemyDamageType").and_then(|v| v.as_str()).unwrap_or("Average").to_string();
    if category == "DamageOverTime" {
        return;
    }
    let empty = ModDb::default();
    let enemy = db.enemy.as_deref().unwrap_or(&empty);

    let (life, mana, es, ward) = (st("Life"), st("Mana"), st("EnergyShield"), st("Ward"));
    let (armour, evasion) = (st("Armour"), st("Evasion"));
    if life <= 0. {
        return;
    }

    // ---- Hipótese de não ser atingido ----
    let level = c.enemy_level.max(1.) as usize;
    let acc_base = c.monster_accuracy.get(level - 1).copied().unwrap_or(0.) + enemy.sum("BASE", &["Accuracy"]);
    let enemy_acc = round(acc_base * modv(enemy, &["Accuracy"]));
    let evade_cap = db.max_c("EvadeChanceMax", GLOBAL).unwrap_or(misc("EvadeChanceCap"));
    let hit_chance = |ev: f64| -> f64 {
        if enemy_acc < 0. {
            return 100. - misc("EvadeChanceCap");
        }
        // Sem evasão é sempre atingido (evita 0/0 com accuracy 0).
        if ev <= 0. {
            return 100.;
        }
        let raw = if poe2 {
            (1. - 0.95 * ev / (ev + 4. * enemy_acc)) * 100.
        } else {
            enemy_acc / (enemy_acc + (ev / 5.).powf(0.9)) * 125.
        };
        round(raw).clamp(5., 100.)
    };
    let evade = |kind: &str, extra: &[&str]| -> f64 {
        if db.flag("CannotEvade", GLOBAL) || enemy.flag("CannotBeEvaded", GLOBAL) {
            return 0.;
        }
        if db.flag("AlwaysEvade", GLOBAL) {
            return 100.;
        }
        let ev = round(evasion * modv(db, &[&format!("{kind}Evasion")])).max(0.);
        let base = db.sum("BASE", &["EvadeChance"]);
        let hm = modv(enemy, &["HitChance"]);
        let mut names = vec!["EvadeChance"];
        names.extend_from_slice(extra);
        ((100. - (hit_chance(ev) - base) * hm) * modv(db, &names)).clamp(0., evade_cap)
    };
    let melee_evade = evade("Melee", &["MeleeEvadeChance"]);
    let proj_evade = evade("Projectile", &["ProjectileEvadeChance"]);
    // PoE1: a evasão só conta contra ataques.
    let (spell_evade, spell_proj_evade) = if poe2 {
        (evade("Spell", &["SpellEvadeChance"]), evade("SpellProjectile", &["ProjectileEvadeChance", "SpellProjectileEvadeChance"]))
    } else {
        (0., 0.)
    };
    let avoid_cap = misc("AvoidChanceCap");
    let avoid_all = db.sum("BASE", &["AvoidAllDamageFromHitsChance"]).min(avoid_cap);
    let avoid_proj = db.sum("BASE", &["AvoidProjectilesChance"]).min(avoid_cap);
    let not_hit = |ev: f64, proj: bool| 100. - (1. - ev / 100.) * (1. - avoid_all / 100.) * (1. - if proj { avoid_proj } else { 0. } / 100.) * 100.;
    let (nh_melee, nh_proj, nh_spell, nh_sproj) =
        (not_hit(melee_evade, false), not_hit(proj_evade, true), not_hit(spell_evade, false), not_hit(spell_proj_evade, true));
    let not_hit_chance = match category.as_str() {
        "Melee" => nh_melee,
        "Projectile" => nh_proj,
        "Spell" => nh_spell,
        "SpellProjectile" => nh_sproj,
        "Untyped" => 100. - (1. - avoid_all / 100.) * 100.,
        _ => (nh_melee + nh_proj + nh_spell + nh_sproj) / 4.,
    };
    let configured_evade = match category.as_str() {
        "Melee" => melee_evade,
        "Projectile" => proj_evade,
        "Spell" => spell_evade,
        "SpellProjectile" => spell_proj_evade,
        "Average" => (melee_evade + proj_evade) / 4.,
        _ => 0.,
    };

    // ---- Dano do inimigo ----
    let crit_chance = if enemy.flag("NeverCrit", GLOBAL) {
        0.
    } else if enemy.flag("AlwaysCrit", GLOBAL) {
        100.
    } else {
        (db.override_c("enemyCritChance", GLOBAL).or_else(|| num("enemyCritChance")).unwrap_or(0.)
            * (1. + db.sum("INC", &["EnemyCritChance"]) / 100. + enemy.sum("INC", &["CritChance"]) / 100.)
            * (1. - configured_evade / 100.))
            .clamp(0., 100.)
    };
    let crit_damage = (num("enemyCritDamage").unwrap_or(0.) + enemy.sum("BASE", &["CritMultiplier"])).max(0.);
    let crit_reduction = db.sum("BASE", &["ReduceCritExtraDamage"]).min(100.);
    let crit_effect = 1. + crit_chance / 100. * (crit_damage / 100.) * (1. - crit_reduction / 100.);
    let mut enemy_damage = [0.; 5];
    let mut enemy_mult = [1.; 5];
    let mut pen = [0.; 5];
    let mut overwhelm = [0.; 5];
    let mut total_in = 0.;
    for (i, t) in TYPES.iter().enumerate() {
        let dn = format!("{t}Damage");
        let mut names = vec!["Damage", dn.as_str()];
        if elemental(i) {
            names.push("ElementalDamage");
        }
        enemy_mult[i] = modv(enemy, &names);
        let base = num(&format!("enemy{t}Damage")).unwrap_or(0.)
            + (enemy.sum("BASE", &[&format!("{t}Min")]) + enemy.sum("BASE", &[&format!("{t}Max")])) / 2.;
        pen[i] = num(&format!("enemy{t}Pen")).unwrap_or(0.);
        overwhelm[i] = num(&format!("enemy{t}Overwhelm")).unwrap_or(0.);
        if i == 0 {
            overwhelm[i] += enemy.sum("BASE", &["PhysicalOverwhelm"]) + db.sum("BASE", &["EnemyPhysicalOverwhelm"]);
        }
        total_in += base;
        enemy_damage[i] = base * enemy_mult[i] * crit_effect;
    }
    if total_in <= 0. {
        return;
    }

    // ---- "Damage taken as" ----
    let mut shift = [[0.; 5]; 5];
    for (i, t) in TYPES.iter().enumerate() {
        let mut dest_total = 0.;
        for (j, d) in TYPES.iter().enumerate() {
            if i == j {
                continue;
            }
            let (a, b) = (format!("{t}DamageTakenAs{d}"), format!("{t}DamageFromHitsTakenAs{d}"));
            let (ea, eb) = (format!("ElementalDamageTakenAs{d}"), format!("ElementalDamageFromHitsTakenAs{d}"));
            let mut names = vec![a.as_str(), b.as_str()];
            if elemental(i) {
                names.push(&ea);
                names.push(&eb);
            }
            shift[i][j] = db.sum("BASE", &names);
            dest_total += shift[i][j];
        }
        shift[i][i] = (100. - dest_total).max(0.);
    }
    let mut taken_damage = [0.; 5];
    for i in 0..5 {
        for j in 0..5 {
            taken_damage[j] += enemy_damage[i] * shift[i][j] / 100.;
        }
    }

    // ---- Mitigação por tipo ----
    let dr_max = db.override_c("DamageReductionMax", GLOBAL).unwrap_or(misc("DamageReductionCap"));
    let suppress_chance = if poe2 || enemy.flag("CannotBeSuppressed", GLOBAL) { 0. } else { st("SpellSuppressionChance") };
    let suppress_effect = st("SpellSuppressionEffect");
    let mut e = Ehp {
        poe2,
        dr_max,
        armour_ratio: misc("ArmourRatio"),
        max_damage: misc("ehpCalcMaxDamage"),
        max_iterations: misc("ehpCalcMaxIterationsToCalc") as u32,
        speed_up: misc("ehpCalcSpeedUp"),
        shift,
        resist_mult: [1.; 5],
        eff_armour: [0.; 5],
        base_dr: [0.; 5],
        overwhelm: [0.; 5],
        taken_flat: [0.; 5],
        after_mult: [1.; 5],
        damage_reduction: [0.; 5],
        es_bypass: [0.; 5],
        mom: [0.; 5],
        es_protects_mana: db.flag("EnergyShieldProtectsMana", GLOBAL),
        ward_bypass: db.sum("BASE", &["WardBypass"]),
        ward_avoid_break: if db.flag("Condition:WardNotBreak", GLOBAL) { 1. } else { (db.sum("BASE", &["WardAvoidBreakChance"]) / 100.).min(1.) },
        start: Pools { ward, es, mana, life },
    };
    let mut taken_hit = [0.; 5];
    for (i, t) in TYPES.iter().enumerate() {
        let resist = if db.flag(&format!("SelfIgnore{t}Resistance"), GLOBAL) { 0. } else { st(&format!("{t}Resist")) };
        let p = if db.flag(&format!("SelfIgnore{t}Resistance"), GLOBAL) || db.flag(&format!("EnemyCannotPen{t}Resistance"), GLOBAL) { 0. } else { pen[i] };
        let res_mult = 1. - (resist - p) / 100.;
        let dr_name = format!("{t}DamageReduction");
        let base_dr = if db.flag(&format!("SelfIgnoreBase{t}DamageReduction"), GLOBAL) {
            0.
        } else {
            db.override_c(&dr_name, GLOBAL).unwrap_or_else(|| {
                let mut n = vec![dr_name.as_str()];
                if elemental(i) {
                    n.push("ElementalDamageReduction");
                }
                db.sum("BASE", &n).clamp(0., dr_max)
            })
        };
        let ow = if db.flag(&format!("SelfIgnore{t}DamageReduction"), GLOBAL) { 0. } else { overwhelm[i] };
        let applies = if db.flag(&format!("ArmourDoesNotApplyTo{t}DamageTaken"), GLOBAL) {
            0.
        } else {
            let n = format!("ArmourAppliesTo{t}DamageTaken");
            let mut names = vec![n.as_str()];
            if elemental(i) {
                names.push("ArmourAppliesToElementalDamageTaken");
            }
            // Físico: a armour aplica-se a 100% por defeito.
            (db.sum("BASE", &names) + if i == 0 { 100. } else { 0. }).min(100.)
        };
        let eff_armour = armour * applies / 100.;
        e.resist_mult[i] = res_mult;
        e.eff_armour[i] = eff_armour;
        e.base_dr[i] = base_dr;
        e.overwhelm[i] = ow;
        let damage = taken_damage[i];
        let mut armour_reduct = 0.;
        if applies > 0. {
            armour_reduct = round(e.armour_dr(eff_armour, if poe2 { damage } else { damage * res_mult })).min(dr_max);
        }
        let total = (armour_reduct + base_dr).min(dr_max);
        let reduct_mult = 1. - (total - ow).clamp(0., dr_max) / 100.;
        e.damage_reduction[i] = 100. - reduct_mult * 100.;

        // Dano recebido fixo e multiplicadores ("x% increased damage taken").
        let (dt, dtw) = (format!("{t}DamageTaken"), format!("{t}DamageTakenWhenHit"));
        let flat_names = ["DamageTaken", dt.as_str(), "DamageTakenWhenHit", dtw.as_str()];
        let (dta, dts) = (format!("{t}DamageTakenFromAttacks"), format!("{t}DamageTakenFromSpells"));
        let dtpa = format!("{t}DamageTakenFromProjectileAttacks");
        let dtsp = format!("{t}DamageTakenFromSpellProjectiles");
        let attacks = db.sum("BASE", &["DamageTakenFromAttacks", &dta]);
        let spells = db.sum("BASE", &["DamageTakenFromSpells", &dts]);
        let mut flat = db.sum("BASE", &flat_names);
        flat += match category.as_str() {
            "Melee" | "Projectile" => attacks,
            "Spell" | "SpellProjectile" => spells,
            "Average" => attacks / 2. + db.sum("BASE", &[&dtpa]) / 4. + spells / 2. + db.sum("BASE", &["DamageTakenFromSpellProjectiles", &dtsp]) / 4.,
            _ => 0.,
        };
        e.taken_flat[i] = flat;
        let mut inc_names = vec!["DamageTaken", dt.as_str(), "DamageTakenWhenHit", dtw.as_str()];
        if elemental(i) {
            inc_names.push("ElementalDamageTaken");
            inc_names.push("ElementalDamageTakenWhenHit");
        }
        let inc = db.sum("INC", &inc_names);
        let more = db.more_c(&inc_names, GLOBAL);
        let typed = |src: &str| ((1. + (inc + db.sum("INC", &[src])) / 100.) * more * db.more_c(&[src], GLOBAL)).max(0.);
        let (attack_mult, spell_mult) = (typed("AttackDamageTaken"), typed("SpellDamageTaken"));
        let mut suppress_mult = 1.;
        let taken_mult = match category.as_str() {
            "Melee" | "Projectile" => attack_mult,
            "Spell" | "SpellProjectile" => {
                if suppress_chance >= 100. {
                    suppress_mult = 1. - suppress_effect / 100.;
                }
                spell_mult
            }
            "Average" => {
                if suppress_chance >= 100. {
                    suppress_mult = 1. - suppress_effect / 100. / 2.;
                }
                (attack_mult + spell_mult) / 2.
            }
            _ => ((1. + inc / 100.) * more).max(0.),
        };
        e.after_mult[i] = taken_mult * suppress_mult;
        taken_hit[i] = (damage * res_mult * reduct_mult + flat).max(0.) * taken_mult * suppress_mult;
    }

    // ---- Pools ----
    let life_rec = stats.get("LifeUnreserved").map_or(life, |s| s.value).max(1.);
    let mana_unres = stats.get("ManaUnreserved").map_or(mana, |s| s.value).max(0.);
    e.start.life = life_rec;
    e.start.mana = mana_unres;
    let any_bypass_all = db.flag("UnblockedDamageDoesBypassES", GLOBAL);
    for (i, t) in TYPES.iter().enumerate() {
        let n = format!("{t}EnergyShieldBypass");
        let mut b = if any_bypass_all { 100. } else { db.override_c(&n, GLOBAL).unwrap_or_else(|| db.sum("BASE", &[&n])) };
        // PoE1: o chaos passa por cima do ES (salvo "chaos damage does not bypass").
        if !poe2 && !any_bypass_all && i == 4 && !db.flag("ChaosNotBypassEnergyShield", GLOBAL) {
            b += 100.;
        }
        e.es_bypass[i] = b.clamp(0., 100.) / 100.;
    }
    let shared_mom = db.sum("BASE", &["DamageTakenFromManaBeforeLife"]).min(100.);
    for (i, t) in TYPES.iter().enumerate() {
        let typed = db.sum("BASE", &[&format!("{t}DamageTakenFromManaBeforeLife")]).min(100. - shared_mom);
        e.mom[i] = (shared_mom + typed).min(100.) / 100.;
    }
    // `calcMoMEBPool` + ES + ward → pool total contra hits de cada tipo.
    let mut hit_pool = [0.; 5];
    for i in 0..5 {
        let m = e.mom[i];
        let bypass = e.es_bypass[i];
        let mut pool = life_rec;
        if m > 0. {
            let max_mom = if m < 1. { life_rec / (1. - m) - life_rec } else { f64::INFINITY };
            let mana_usable = mana_unres.min(max_mom).floor();
            let es_usable = if e.es_protects_mana && bypass < 1. {
                es.min(max_mom * (1. - bypass)).min((life_rec + mana_usable) / (1. - (1. - bypass) * m) - (life_rec + mana_usable)).floor()
            } else {
                0.
            };
            let mana_used = (max_mom - es_usable).min(mana_usable).floor();
            pool = life_rec + mana_used + es_usable;
        }
        if bypass < 1. && !e.es_protects_mana {
            if bypass > 0. {
                let protected = es / (1. - bypass) * bypass;
                pool = (pool - protected).max(0.) + pool.min(protected) / bypass;
            } else {
                pool += es;
            }
        }
        if e.ward_bypass > 0. {
            let wb = e.ward_bypass / 100.;
            let protected = ward / (1. - wb) * wb;
            pool = (pool - protected).max(0.) + pool.min(protected) / wb;
        } else {
            pool += ward;
        }
        hit_pool[i] = pool;
    }

    // ---- Max hit por tipo (resolve a cadeia de mitigação ao contrário) ----
    let mut max_hit = [0.; 5];
    for t in 0..5 {
        let mut part_min = f64::INFINITY;
        let mut smoothing = false;
        for d in 0..5 {
            let pct = e.shift[t][d];
            let flat = e.taken_flat[d];
            if pct <= 0. && flat == 0. {
                continue;
            }
            let conv = pct / 100.;
            let pool = hit_pool[d];
            let tm = e.after_mult[d];
            let hit = if conv <= 0. {
                if flat.max(0.) * tm >= pool { 0. } else { f64::INFINITY }
            } else if e.eff_armour[d] == 0. && pct == 100. {
                let dr = e.resist_mult[d] * (1. - e.damage_reduction[d] / 100.);
                (pool / conv / dr - flat).max(0.) / tm
            } else {
                let rm = e.resist_mult[d];
                let fdr = e.base_dr[d] / 100.;
                let ow = e.overwhelm[d] / 100.;
                let aa = e.eff_armour[d];
                let ratio = e.armour_ratio;
                let raw = if poe2 {
                    let k = 1. - fdr + ow;
                    let hp = (pool / tm - flat) / (conv * rm);
                    let a = ratio * conv * k;
                    let b = aa * k - aa - hp * ratio * conv;
                    let c = -hp * aa;
                    if a != 0. { (((b * b - 4. * a * c).max(0.)).sqrt() - b) / (2. * a) } else { f64::INFINITY }
                } else {
                    let rc = rm * conv;
                    let a = ratio * (1. - fdr + ow) * tm * rc * rc;
                    let b = ((ow - fdr) * aa * tm - ratio * (pool - flat * tm)) * rc;
                    let c = -aa * (pool - flat * tm);
                    if a != 0. { (((b * b - 4. * a * c).max(0.)).sqrt() - b) / (2. * a) } else { f64::INFINITY }
                };
                let no_dr = pool / conv / rm / tm * (1. - flat * tm / pool);
                let max_dr = no_dr / (1. - (dr_max - e.overwhelm[d]) / 100.);
                smoothing |= pct != 100.;
                raw.min(max_dr).max(no_dr).floor()
            };
            part_min = part_min.min(hit);
        }
        let em = enemy_mult[t];
        max_hit[t] = if part_min.is_infinite() {
            f64::INFINITY
        } else if smoothing {
            // Hit parte em vários tipos: aproxima por passos até o overkill ~0.
            let mut incoming = part_min;
            let mut prev: Option<f64> = None;
            for n in 1..=misc("maxHitSmoothingPasses") as u32 {
                let dmg = e.taken_from(incoming, t);
                let full = Pools { ward, es, mana: mana_unres, life: life_rec };
                let r = e.reduce(full, dmg);
                let over = r.overkill - r.hit_pool_remaining;
                let mut ratio: f64 = 0.;
                for d in 0..5 {
                    if dmg[d] > 0. && hit_pool[d] > 0. {
                        ratio = ratio.max((over + hit_pool[d]) / hit_pool[d]);
                    }
                }
                if ratio <= 0. {
                    ratio = 1.;
                }
                let mut step = 1.;
                if n > 1 {
                    if let Some(p) = prev.filter(|p| *p != 0. && !p.is_nan()) {
                        step = ((over - p) / p).abs().min(2.);
                    }
                }
                let adjust = if step > 1. { -over / step } else if n > 1 { -over * step } else { 0. };
                prev = Some(over);
                incoming = (incoming + adjust) / ratio.sqrt();
                if over.abs() < 1. {
                    break;
                }
            }
            round(incoming / em)
        } else {
            round(part_min / em)
        };
    }

    // ---- Effective Hit Pool ----
    let mut iterations = 0;
    let damaging_hits = e.hits_to_die(taken_hit, 1., &mut iterations);
    let attack_block = st("Block");
    let block_max = st("BlockMax").max(attack_block);
    let block_mod = modv(db, &["BlockChance"]);
    let proj_block = (attack_block + db.sum("BASE", &["ProjectileBlockChance"]) * block_mod).min(block_max);
    let spell_block_max = if db.flag("SpellBlockChanceMaxIsBlockChanceMax", GLOBAL) {
        block_max
    } else {
        db.override_c("BlockChanceMax", GLOBAL)
            .unwrap_or_else(|| {
                let base = db.sum("BASE", &["BaseSpellBlockChanceMax"]);
                (if base > 0. { base } else { c.block_max }) + db.sum("BASE", &["SpellBlockChanceMax"])
            })
            .min(misc("BlockChanceCap"))
    };
    let (spell_block, spell_proj_block) = if db.flag("SpellBlockChanceIsBlockChance", GLOBAL) {
        (attack_block, proj_block)
    } else {
        let sb = round(db.sum("BASE", &["SpellBlockChance"]) * block_mod).min(spell_block_max);
        let spb = (sb + db.sum("BASE", &["ProjectileSpellBlockChance"]) * modv(db, &["SpellBlockChance"])).min(spell_block_max);
        (sb, spb.max(proj_block).max(0.))
    };
    let mut block_chance = match category.as_str() {
        "Melee" | "Untyped" => attack_block,
        "Projectile" => proj_block,
        "Spell" => spell_block,
        "SpellProjectile" => spell_proj_block,
        _ => (attack_block + proj_block + spell_block + spell_proj_block) / 4.,
    } / 100.;
    if enemy.flag("CannotBeBlocked", GLOBAL) {
        block_chance = 0.;
    }
    let block_effect = 100. - db.sum("BASE", &["BlockEffect"]);
    let block_mult = 1. - block_chance * block_effect / 100.;
    let mut suppress_mult = 1.;
    if matches!(category.as_str(), "Spell" | "SpellProjectile" | "Average") && suppress_chance < 100. {
        let mut ch = suppress_chance / 100.;
        if category == "Average" {
            ch /= 2.;
        }
        suppress_mult = 1. - ch * suppress_effect / 100.;
    }
    // PoE2 deflect: chance pela deflection rating contra a accuracy do inimigo.
    let deflect_rating = st("DeflectionRating");
    let deflect_chance = if poe2 && deflect_rating >= 1. {
        let not = enemy_acc / (enemy_acc + deflect_rating * 0.12) * 150. - 50.;
        (100. - round(not)).clamp(0., misc("DeflectionChanceCap"))
    } else {
        0.
    };
    let deflect_mult = 1. - deflect_chance * st("DeflectEffect") / 10000.;
    let chance_mult = block_mult * suppress_mult * deflect_mult;
    let mitigated_in = taken_hit.map(|d| d * chance_mult);
    let mitigated_hits = if chance_mult != 1. {
        let mut it = 0;
        e.hits_to_die(mitigated_in, 1., &mut it)
    } else {
        damaging_hits
    };
    let total_hits = mitigated_hits / (1. - not_hit_chance / 100.);
    let total_ehp = total_hits * total_in;

    // ---- Saída ----
    let mut ehp_bd = vec![
        row("Hits to die (after mitigation)", damaging_hits),
        row("Damage taken per hit (%)", chance_mult * 100.),
        row("Chance to be hit (%)", 100. - not_hit_chance),
        row("Total hits you can take", total_hits),
        row("Enemy damage per hit", total_in),
    ];
    if configured_evade > 0. {
        ehp_bd.push(row("Evade chance (%)", configured_evade));
    }
    if block_chance > 0. {
        ehp_bd.push(row("Block chance (%)", block_chance * 100.));
    }
    if deflect_chance > 0. {
        ehp_bd.push(row("Deflect chance (%)", deflect_chance));
    }
    ehp_bd.push(row("Enemy level", c.enemy_level));
    // Sem limite (sobrevive a hits sem fim / imune a um tipo): o PoB mostra
    // "inf"; aqui fica de fora, para não estragar as diferenças entre cálculos.
    if total_ehp.is_finite() {
        stats.insert("TotalEHP".into(), Stat { value: round(total_ehp), breakdown: ehp_bd });
    }

    // ---- Tempo de sobrevivência (CalcDefence "survival time") ----
    // Hits que aguentas × tempo entre ataques do inimigo. O tempo vem da
    // Configuração ("Enemy attack / cast time", 700 ms), dividido pela
    // velocidade (`Speed`) e pela velocidade de acção do inimigo
    // (`calcs.actionSpeedMod`): abrandamentos (Temporal Chains com cap,
    // Chill, Hinder...) baixam o dano do inimigo por segundo sem mexer no
    // EHP por hit.
    let (action, action_bd) = action_speed_mod(enemy, misc("TemporalChainsEffectCap"));
    // Placeholder da opção "Enemy attack / cast time" (config_options).
    let base_time = num("enemySpeed").filter(|v| *v > 0.).unwrap_or_else(|| {
        c.note_missing("config_options.enemySpeed");
        0.
    });
    let speed_inc = enemy.sum("INC", &["Speed"]);
    let skill_time = base_time / (1. + speed_inc / 100.) / 1000. / action;
    let survival = total_hits * skill_time;
    if survival.is_finite() {
        let mut bd = vec![
            row("Total hits you can take", total_hits),
            row("Enemy attack / cast time (s)", base_time / 1000.),
        ];
        if speed_inc != 0. {
            bd.push(row("Enemy increased speed (%)", speed_inc));
        }
        bd.extend(action_bd);
        bd.push(row("Seconds between enemy hits", skill_time));
        stats.insert("EHPSurvivalTime".into(), Stat { value: survival, breakdown: bd });
    }
    stats.insert(
        "EnemyActionSpeed".into(),
        Stat { value: ((action - 1.) * 1000.).round() / 10., breakdown: vec![] },
    );
    for (i, t) in TYPES.iter().enumerate() {
        if !max_hit[i].is_finite() {
            continue;
        }
        let incoming = max_hit[i] * enemy_mult[i];
        let taken: f64 = if incoming > 0. { e.taken_from(incoming, i).iter().sum() } else { 0. };
        let mut bd = vec![row("Hit pool", hit_pool[i])];
        if incoming > 0. && taken > 0. {
            bd.push(row("Damage taken multiplier", taken / incoming));
        }
        if enemy_mult[i] != 1. {
            bd.push(row("Enemy damage multiplier", enemy_mult[i]));
        }
        bd.push(row("Resistance multiplier", e.resist_mult[i]));
        if e.damage_reduction[i] > 0. {
            bd.push(row("Damage reduction (%)", e.damage_reduction[i]));
        }
        stats.insert(format!("{t}MaximumHitTaken"), Stat { value: max_hit[i], breakdown: bd });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stat(v: f64) -> Stat {
        Stat { value: v, breakdown: vec![] }
    }

    // Valores `misc` do PoB1 usados pelo EHP (fixture).
    const EHP_MISC: &[(&str, f64)] = &[
        ("ArmourRatio", 5.),
        ("AvoidChanceCap", 75.),
        ("BlockChanceCap", 90.),
        ("DamageReductionCap", 90.),
        ("DeflectionChanceCap", 95.),
        ("ehpCalcMaxDamage", 100000000.),
        ("ehpCalcMaxIterationsToCalc", 50.),
        ("ehpCalcSpeedUp", 8.),
        ("EvadeChanceCap", 95.),
        ("maxHitSmoothingPasses", 8.),
        ("TemporalChainsEffectCap", 75.),
    ];

    #[test]
    fn max_hit_and_ehp_without_armour() {
        let c = super::super::test_constants("poe1", EHP_MISC);
        let mut stats: HashMap<String, Stat> = HashMap::new();
        stats.insert("Life".into(), stat(1000.));
        stats.insert("FireResist".into(), stat(75.));
        let mut input = HashMap::new();
        input.insert("enemyPhysicalDamage".to_string(), JsonValue::from(500.));
        input.insert("enemyFireDamage".to_string(), JsonValue::from(500.));
        let db = ModDb::default();
        let placeholder = HashMap::from([("enemySpeed".to_string(), JsonValue::from(700.))]);
        compute(&db, &mut stats, Inputs { poe2: false, c: &c, input: &input, placeholder: &placeholder });
        assert!(c.missing_note().is_none(), "{:?}", c.missing_note());
        let v = |k: &str| stats.get(k).map(|s| s.value).unwrap();
        assert_eq!(v("PhysicalMaximumHitTaken"), 1000.);
        assert_eq!(v("FireMaximumHitTaken"), 4000.);
        assert_eq!(v("ColdMaximumHitTaken"), 1000.);
        // Por hit: 500 físico + 125 fogo = 625 → 1.6 hits × 1000 de dano bruto.
        assert_eq!(v("TotalEHP"), 1600.);
        // 1.6 hits × 0.7 s (placeholder da opção: 700 ms).
        assert!((v("EHPSurvivalTime") - 1.12).abs() < 1e-9, "{}", v("EHPSurvivalTime"));
    }

    // Abrandar o inimigo (Temporal Chains, ActionSpeed) aumenta o tempo de
    // sobrevivência sem mexer no EHP por hit; TC tem cap de 75%.
    #[test]
    fn enemy_slow_raises_survival_time_only() {
        let c = super::super::test_constants("poe1", EHP_MISC);
        let run = |tc: f64, other: f64| {
            let mut stats: HashMap<String, Stat> = HashMap::new();
            stats.insert("Life".into(), stat(1000.));
            let mut input = HashMap::new();
            input.insert("enemyPhysicalDamage".to_string(), JsonValue::from(500.));
            input.insert("enemySpeed".to_string(), JsonValue::from(1000.));
            let mut db = ModDb::default();
            let mut enemy = ModDb::default();
            if tc != 0. {
                enemy.add("TemporalChainsActionSpeed", "INC", tc, "Curse: Temporal Chains");
            }
            if other != 0. {
                enemy.add("ActionSpeed", "INC", other, "Chill");
            }
            db.enemy = Some(Box::new(enemy));
            compute(&db, &mut stats, Inputs { poe2: false, c: &c, input: &input, placeholder: &HashMap::new() });
            let v = |k: &str| stats.get(k).map(|s| s.value).unwrap();
            (v("TotalEHP"), v("EHPSurvivalTime"), v("EnemyActionSpeed"))
        };
        let (ehp0, t0, a0) = run(0., 0.);
        assert_eq!(a0, 0.);
        assert!((t0 - 2.).abs() < 1e-9, "{t0}"); // 2 hits × 1 s
        let (ehp1, t1, a1) = run(-40., 0.);
        assert_eq!(ehp1, ehp0);
        assert_eq!(a1, -40.);
        assert!((t1 - 2. / 0.6).abs() < 0.01, "{t1}");
        // Cap da Temporal Chains (75%), o resto (Chill) soma por fora.
        let (_, t2, a2) = run(-90., -10.);
        assert_eq!(a2, -85.);
        assert!((t2 - 2. / 0.15).abs() < 0.01, "{t2}");
    }
}
