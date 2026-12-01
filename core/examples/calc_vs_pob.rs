// F0 do plano do cálculo: base de comparação ExilePanel × PoB.
//
//   cargo run --example calc_vs_pob -- <game> <personagem> [ficheiro.xml|código]
//
// Corre o `calc::calculate` da personagem (BD do utilizador + BD do Admin) e
// compara com os `<PlayerStat>` que o PoB grava no XML quando exporta a build
// (os números que o PoB1/PoB2 mostram na sidebar). Fonte do PoB, por ordem:
// o 3º argumento (XML ou código de partilha) ou o `pobCode` que o import por
// código guardou em `characters.data`. Não muda nada em nenhuma BD.
//
// Os stats globais comparam com `CalcResult.stats`; os de ofensa (DPS, hit,
// crit, velocidade…) com a skill do ExilePanel com o mesmo nome da skill
// principal do PoB (`mainSocketGroup`), ou a `top_skill` se não houver.
// DB_USER / DB_GAME sobrepõem os caminhos por omissão. TOL (%) = tolerância.
use core::calc;
use std::collections::BTreeMap;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() < 2 {
        eprintln!("uso: calc_vs_pob <poe1|poe2> <personagem> [build.xml|código]");
        std::process::exit(2);
    }
    let (game, name) = (args[0].as_str(), args[1].as_str());
    let home = std::env::var("HOME").unwrap();
    let data = std::env::var("XDG_DATA_HOME").unwrap_or(format!("{home}/.local/share"));
    let user_path = std::env::var("DB_USER").unwrap_or(format!("{data}/com.exilepanel.app/exilepanel.db"));
    let game_path =
        std::env::var("DB_GAME").unwrap_or(format!("{data}/com.exilepanel.admin/exilepanel-admin.db"));
    let tol: f64 = std::env::var("TOL").ok().and_then(|t| t.parse().ok()).unwrap_or(2.);
    // `open_file` cria o ficheiro se não existir — não queremos BDs vazias.
    for p in [&user_path, &game_path] {
        if !std::path::Path::new(p).is_file() {
            die(&format!("{p} não existe (DB_USER / DB_GAME)"));
        }
    }
    let user = core::db::open_file(&user_path).unwrap_or_else(|e| die(&format!("{user_path}: {e}")));
    let gdb = core::db::open_file(&game_path).unwrap_or_else(|e| die(&format!("{game_path}: {e}")));

    // ---- Fonte PoB ----
    let src = match args.get(2) {
        Some(a) if std::path::Path::new(a).is_file() => std::fs::read_to_string(a).unwrap(),
        Some(a) => a.clone(),
        None => {
            let d: String = user
                .query_row(
                    "SELECT data FROM characters WHERE game = ?1 AND name = ?2",
                    (game, name),
                    |r| r.get(0),
                )
                .unwrap_or_else(|e| die(&format!("personagem {name} ({game}): {e}")));
            let v: serde_json::Value = serde_json::from_str(&d).unwrap();
            v["pobCode"]
                .as_str()
                .map(String::from)
                .unwrap_or_else(|| die("sem pobCode guardado — passa o XML/código do PoB como 3º argumento"))
        }
    };
    let xml = core::account::pob_import::decode(&src).unwrap_or_else(|e| die(&e));
    let doc = roxmltree::Document::parse(&xml).unwrap_or_else(|e| die(&format!("XML: {e}")));
    let build = doc.descendants().find(|n| n.has_tag_name("Build")).unwrap_or_else(|| die("XML sem <Build>"));
    let pob: BTreeMap<String, f64> = build
        .children()
        .filter(|n| n.has_tag_name("PlayerStat"))
        .filter_map(|n| Some((n.attribute("stat")?.to_string(), n.attribute("value")?.parse().ok()?)))
        .collect();
    if pob.is_empty() {
        die("o XML não tem <PlayerStat> (a build tem de ser exportada pelo PoB depois de calcular)");
    }
    let pob_main = main_skill_name(&doc, build.attribute("mainSocketGroup").and_then(|s| s.parse().ok()));

    // ---- ExilePanel ----
    let ws: i64 = std::env::var("WS").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
    let r = calc::calculate(&user, &gdb, game, name, ws).unwrap_or_else(|e| die(&e));
    // Várias partes da mesma skill = vários SkillOut seguidos (ordem de
    // `parts_of`): escolhe a `skillPart` (1-based) do PoB.
    let ep_skill = pob_main
        .as_ref()
        .and_then(|(m, part)| {
            let c: Vec<_> = r.skills.iter().filter(|s| s.name.eq_ignore_ascii_case(m)).collect();
            c.get(part.saturating_sub(1)).or(c.first()).copied()
        })
        .or_else(|| {
            let (g, n, p) = calc::top_skill(&r)?;
            r.skills.iter().find(|s| s.group == g && s.name == n && s.part == p)
        });
    println!("# {name} ({game}) — PoB main: {}", pob_main.as_ref().map(|(m, p)| format!("{m} (parte {p})")).unwrap_or("?".into()));
    println!(
        "# ExilePanel skill: {}",
        ep_skill.map(|s| format!("{} {}", s.name, s.part.as_deref().unwrap_or(""))).unwrap_or("—".into())
    );
    println!("{:<28} {:>14} {:>14} {:>9}  onde", "stat", "PoB", "ExilePanel", "Δ%");
    let (mut ok, mut bad, mut miss) = (0, 0, 0);
    for (k, &pv) in &pob {
        // Mesma grandeza com outro nome/unidade no EP (F1): o AverageHit do PoB
        // já inclui crit e o efeito do inimigo; o CritMultiplier do EP é o
        // bónus em % (371 = ×4.71).
        fn alias(k: &str) -> &str {
            match k {
            "AverageHit" => "EffectiveAverageDamage",
            "TotalDPS" => "EffectiveDPS",
            "TotalDotDPS" => "TotalDot",
            k => k,
            }
        }
        let get = |k: &str| {
            ep_skill
                .and_then(|s| s.stats.get(alias(k)).or_else(|| s.stats.get(k)))
                .map(|s| (s.value, "skill"))
                .or_else(|| r.stats.get(k).map(|s| (s.value, "global")))
        };
        let (ev, at) = match get(k) {
            Some((v, at)) if k == "CritMultiplier" => (Some(1. + v / 100.), at),
            Some((v, at)) => (Some(v), at),
            None => (None, "-"),
        };
        let (d, flag) = match ev {
            None => {
                miss += 1;
                ("—".to_string(), "  ?")
            }
            Some(e) => {
                let d = if pv.abs() < 1e-9 { if e.abs() < 1e-9 { 0. } else { 100. } } else { (e - pv) / pv.abs() * 100. };
                if d.abs() <= tol {
                    ok += 1;
                    (format!("{d:.1}"), "")
                } else {
                    bad += 1;
                    (format!("{d:.1}"), "  ✗")
                }
            }
        };
        let e = ev.map(|e| format!("{e:.2}")).unwrap_or("—".into());
        println!("{k:<28} {pv:>14.2} {e:>14} {d:>9}  {at}{flag}");
    }
    println!("# ok={ok} diferentes(>{tol}%)={bad} sem-equivalente={miss}  ignored={} notes={}", r.ignored.len(), r.notes.len());
    if let Some(s) = ep_skill {
        for n in &s.notes {
            println!("#   nota skill: {n}");
        }
    }
    // DUMP=1: Configuração do EP com valor ≠ null (o que entra no cálculo) e
    // todas as skills com o DPS, pra ver se a Config/skill batem com o XML.
    if std::env::var("DUMP").is_ok() {
        let xml_cfg: Vec<String> = doc
            .descendants()
            .filter(|n| n.has_tag_name("Input"))
            .filter_map(|n| {
                let v = n.attribute("number").or(n.attribute("boolean")).or(n.attribute("string"))?;
                Some(format!("{}={v}", n.attribute("name")?))
            })
            .collect();
        println!("# Config XML (Input): {}", xml_cfg.join(" "));
        for o in r.config.iter().filter(|o| matches!(o.var.as_deref(), Some("enemyLevel" | "enemyIsBoss"))) {
            println!("# Config EP: {:?} value={} placeholder={}", o.var, o.value, o.placeholder);
        }
        for o in r.config.iter().filter(|o| !o.value.is_null() && o.value != false) {
            println!(
                "# Config EP: {}={} (user={} auto={} {})",
                o.var.as_deref().unwrap_or("?"),
                o.value,
                o.user,
                o.auto,
                o.auto_reason.as_deref().unwrap_or("")
            );
        }
        for s in &r.skills {
            let v = |k: &str| s.stats.get(k).map(|x| x.value).unwrap_or(f64::NAN);
            println!(
                "# Skill EP: g{} {} [{}] {} CombinedDPS={:.0} TotalDPS={:.0} AverageHit={:.0} Speed={:.2} DotDPS={:.0} Poison={:.0} Ignite={:.0} Bleed={:.0}",
                s.group,
                s.name,
                s.part.as_deref().unwrap_or(""),
                s.kind,
                v("CombinedDPS"),
                v("TotalDPS"),
                v("AverageHit"),
                v("Speed"),
                v("TotalDotDPS"),
                v("PoisonDPS"),
                v("IgniteDPS"),
                v("BleedDPS")
            );
            if std::env::var("SKILL").ok().as_deref() == Some(s.name.as_str()) {
                let mut ks: Vec<_> = s.stats.iter().map(|(k, v)| format!("{k}={:.2}", v.value)).collect();
                ks.sort();
                println!("#     stats: {}", ks.join(" "));
                for n in &s.notes {
                    println!("#     nota: {n}");
                }
            }
            if !s.stats.contains_key("AverageHit") {
                for n in &s.notes {
                    println!("#     nota: {n}");
                }
                println!("#     hand={:?} supports={:?}", s.hand, s.supports.iter().map(|x| (&x.name, x.applies)).collect::<Vec<_>>());
            }
        }
    }
}

// Nome da 1ª gem ativa do socket group principal do PoB (1-based, só grupos
// do SkillSet ativo; aproximação — o PoB ainda escolhe `mainActiveSkill`).
fn main_skill_name(doc: &roxmltree::Document, group: Option<usize>) -> Option<(String, usize)> {
    let skills = doc.descendants().find(|n| n.has_tag_name("Skills"))?;
    let active = skills.attribute("activeSkillSet");
    let set = skills
        .children()
        .filter(|n| n.has_tag_name("SkillSet"))
        .find(|n| active.is_none() || n.attribute("id") == active)
        .unwrap_or(skills);
    let g = set.children().filter(|n| n.has_tag_name("Skill")).nth(group?.checked_sub(1)?)?;
    g.children()
        .filter(|n| n.has_tag_name("Gem"))
        .find(|n| !n.attribute("skillId").unwrap_or("").starts_with("Support"))
        .and_then(|n| {
            let part = n.attribute("skillPart").and_then(|p| p.parse().ok()).unwrap_or(1);
            Some((n.attribute("nameSpec")?.to_string(), part))
        })
}

fn die(m: &str) -> ! {
    eprintln!("{m}");
    std::process::exit(1)
}
