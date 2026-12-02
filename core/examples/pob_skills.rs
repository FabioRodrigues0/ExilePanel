// F1: comparação SKILL A SKILL EP × PoB (todas as skills, não só a main).
//
//   POB_ROOT=<pasta src do PoB1/PoB2 com lua/> \
//   cargo run --example pob_skills -- <poe1|poe2> <personagem> <build.xml> [filtro]
//
// Corre o próprio PoB (motor embutido `pob-engine`, LuaJIT headless): carrega
// o XML, e para cada socket group / skill ativa põe-na como main skill e lê
// os stats ofensivos. Do lado do EP usa `calc::calculate` e a skill com o
// mesmo nome (e parte). `TOL` (%) = tolerância (2).
use core::calc;
use pob_engine::{Engine, EngineConfig};
use serde_json::{json, Value};

const FIELDS: &[&str] = &[
    "AverageHit", "AverageDamage", "Speed", "CritChance", "CritMultiplier", "HitChance", "TotalDPS",
    "CombinedDPS", "CombinedAvg", "IgniteDPS", "PoisonDPS", "TotalPoisonDPS", "BleedDPS", "ImpaleDPS", "TotalDot", "CorruptingBloodDPS", "ManaCost",
];

// Mesma grandeza com outro nome/unidade no EP (ver calc_vs_pob).
fn ep_value(s: &calc::skills::SkillOut, k: &str) -> Option<f64> {
    let get = |n: &str| s.stats.get(n).map(|x| x.value);
    match k {
        "AverageHit" => get("EffectiveAverageDamage").or_else(|| get("AverageHit")),
        "TotalDPS" => get("EffectiveDPS").or_else(|| get("DPS")),
        "CritMultiplier" => get("CritMultiplier").map(|v| 1. + v / 100.),
        "ManaCost" => get("CostMana"),
        // PoB: PoisonDPS = um stack; TotalPoisonDPS = × stacks (= PoisonDPS do EP).
        "PoisonDPS" => get("SinglePoisonDPS"),
        "TotalPoisonDPS" => get("PoisonDPS"),
        k => get(k),
    }
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (game, name, xml_path) = (&a[0], &a[1], &a[2]);
    let filter = a.get(3).map(|s| s.to_lowercase());
    let tol: f64 = std::env::var("TOL").ok().and_then(|t| t.parse().ok()).unwrap_or(2.);
    let home = std::env::var("HOME").unwrap();
    let root = std::env::var("POB_ROOT").expect("POB_ROOT = pasta src do PoB (com Launch.lua e lua/)");
    let user_dir = std::path::PathBuf::from(format!("{home}/.cache/ep-pob-engine"));
    std::fs::create_dir_all(&user_dir).ok();
    let eng = Engine::boot(EngineConfig {
        pob_root: root.into(),
        user_dir: user_dir.clone(),
        cache_dir: Some(user_dir.join("luacache")),
    })
    .expect("boot PoB");
    let xml = std::fs::read_to_string(xml_path).expect("xml");
    eng.call("load_build_xml", &json!({ "xml": xml, "name": name })).expect("load xml");

    // DB_USER sobrepõe a BD do utilizador (ex. uma cópia com outra Configuração).
    let u = core::db::open_file(std::env::var("DB_USER").unwrap_or(format!("{home}/.local/share/com.exilepanel.app/exilepanel.db"))).unwrap();
    let g = core::db::open_file(format!("{home}/.local/share/com.exilepanel.admin/exilepanel-admin.db")).unwrap();
    let r = calc::calculate(&u, &g, game, name, 0).expect("calc EP");

    let st = eng.call("calc_skill", &Value::Null).expect("calc_skill");
    let groups = st["groups"].as_array().cloned().unwrap_or_default();
    let (mut ok, mut bad) = (0, 0);
    for gr in groups {
        let gi = gr["index"].as_i64().unwrap_or(0);
        let gs = eng.call("calc_skill", &json!({ "group": gi })).expect("group");
        for sk in gs["activeSkills"].as_array().cloned().unwrap_or_default() {
            let si = sk["index"].as_i64().unwrap_or(1);
            let label = sk["label"].as_str().unwrap_or("").to_string();
            if filter.as_ref().is_some_and(|f| !label.to_lowercase().contains(f)) {
                continue;
            }
            if eng.call("set_main_skill", &json!({ "index": gi })).is_err() {
                continue;
            }
            let _ = eng.call("set_socket_group", &json!({ "index": gi, "mainActiveSkill": si }));
            let out = eng.call("get_stats", &json!({ "fields": FIELDS })).unwrap_or(Value::Null);
            let pob = &out["stats"];
            let total = pob["TotalDPS"].as_f64().unwrap_or(0.) + pob["CombinedDPS"].as_f64().unwrap_or(0.) + pob["AverageHit"].as_f64().unwrap_or(0.);
            // EP: skill pelo nome (o label do PoB pode trazer a parte entre parênteses).
            let base = label.split(" (").next().unwrap_or(&label).trim().to_string();
            let part = label.split(" (").nth(1).map(|p| p.trim_end_matches(')').to_string());
            let ep = r
                .skills
                .iter()
                .filter(|s| s.name.eq_ignore_ascii_case(&base))
                .find(|s| part.is_none() || s.part.as_deref() == part.as_deref())
                .or_else(|| r.skills.iter().find(|s| s.name.eq_ignore_ascii_case(&base)));
            println!("## g{gi}.{si} {label}  {}", if total <= 0. { "(sem dano no PoB)" } else { "" });
            let Some(ep) = ep else {
                println!("   EP: skill não encontrada");
                continue;
            };
            // CELL="Subsecção:Linha": breakdown de uma célula do ecrã Calcs.
            if let Ok(cell) = std::env::var("CELL") {
                let mut it = cell.splitn(3, ':');
                let (sub_l, row_l) = (it.next().unwrap_or(""), it.next().unwrap_or(""));
                let nth: usize = it.next().and_then(|n| n.parse().ok()).unwrap_or(0);
                let _ = eng.call("calc_skill", &json!({ "group": gi, "activeSkill": si }));
                let secs = eng.call("calc_sections", &Value::Null).unwrap_or(Value::Null);
                for sec in secs["sections"].as_array().into_iter().flatten() {
                    for sub in sec["subSections"].as_array().into_iter().flatten() {
                        if !sub["label"].as_str().unwrap_or("").eq_ignore_ascii_case(sub_l) {
                            continue;
                        }
                        for row in sub["rows"].as_array().into_iter().flatten() {
                            if !row["label"].as_str().unwrap_or("").contains(row_l) {
                                continue;
                            }
                            for c in row["cells"].as_array().into_iter().flatten().filter(|c| c["hasBreakdown"] == true).skip(nth).take(1) {
                                let bd = eng.call("calc_cell_breakdown", &json!({ "section": sec["index"], "sub": sub["index"], "row": row["index"], "col": c["index"] }));
                                println!("   [Cell {cell}] {}", serde_json::to_string(&bd.unwrap_or(Value::Null)).unwrap_or_default().chars().take(60000).collect::<String>());
                            }
                        }
                    }
                }
            }
            // SECTIONS=filtro: secções do ecrã Calcs do PoB (texto compacto).
            if let Ok(f) = std::env::var("SECTIONS") {
                let _ = eng.call("calc_skill", &json!({ "group": gi, "activeSkill": si }));
                let secs = eng.call("calc_sections", &Value::Null).unwrap_or(Value::Null);
                for sec in secs["sections"].as_array().into_iter().flatten() {
                    for sub in sec["subSections"].as_array().into_iter().flatten() {
                        let label = sub["label"].as_str().unwrap_or("");
                        if !label.to_lowercase().contains(&f.to_lowercase()) {
                            continue;
                        }
                        println!("   [Calcs: {label}] {}", sub["extra"].as_str().unwrap_or(""));
                        for row in sub["rows"].as_array().into_iter().flatten() {
                            let cells: Vec<&str> = row["cells"].as_array().into_iter().flatten().filter_map(|c| c["text"].as_str()).collect();
                            println!("      {:<24} {}", row["label"].as_str().unwrap_or(""), cells.join(" | "));
                        }
                    }
                }
            }
            // BD=Stat1,Stat2: breakdown do PoB e do EP lado a lado.
            for k in std::env::var("BD").unwrap_or_default().split(',').filter(|k| !k.is_empty()) {
                let pbd = eng.call("stat_breakdown", &json!({ "stat": k })).unwrap_or(Value::Null);
                println!("   [PoB {k}] {}", serde_json::to_string(&pbd).unwrap_or_default().chars().take(1500).collect::<String>());
                let ek = match k { "AverageHit" => "EffectiveAverageDamage", "TotalDPS" => "EffectiveDPS", "ManaCost" => "CostMana", k => k };
                if let Some(st) = ep.stats.get(ek) {
                    let rows: Vec<String> = st.breakdown.iter().map(|c| format!("{} {:.2} {}", c.mod_type, c.value, c.source)).collect();
                    println!("   [EP {ek}={:.2}] {}", st.value, rows.join(" | "));
                }
            }
            for k in FIELDS {
                let pv = pob[*k].as_f64();
                let ev = ep_value(ep, k);
                if pv.unwrap_or(0.) == 0. && ev.unwrap_or(0.) == 0. {
                    continue;
                }
                let (pv, ev) = (pv.unwrap_or(0.), ev.unwrap_or(0.));
                let d = if pv.abs() < 1e-9 { 100. } else { (ev - pv) / pv.abs() * 100. };
                let flag = if d.abs() > tol { bad += 1; "✗" } else { ok += 1; "" };
                println!("   {k:<15} PoB {pv:>12.2}  EP {ev:>12.2}  {d:>7.1}% {flag}");
            }
        }
    }
    println!("# ok={ok} diferentes(>{tol}%)={bad}");
}
