// CLI (pedido do user 2026-10-27): o que os botões "Importar do PoB" e
// "Religar" da tab Personagens fazem, sem abrir a app — pra correr depois de
// mudar o Admin ou o conversor. BDs: APP_DB / ADMIN_DB (por omissão as da
// app e do Admin em ~/.local/share).
//
//   exilepanel-cli religar [nome...]          (sem nomes = todas)
//   exilepanel-cli importar-pob <ficheiro> <nome>
//   exilepanel-cli reimportar-pob [nome...]   (builds do PoB com o código guardado)
//   exilepanel-cli sync                       (reimportar-pob + religar tudo)
use core::account::{character, character_link, pob_import};
use rusqlite::Connection;
use std::path::PathBuf;

fn path(var: &str, default: &str) -> PathBuf {
    std::env::var(var).map(PathBuf::from).unwrap_or_else(|_| {
        PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".local/share").join(default)
    })
}

fn open_dbs() -> Result<(Connection, Connection), String> {
    let app_path = path("APP_DB", "com.exilepanel.app/exilepanel.db");
    let admin_path = path("ADMIN_DB", "com.exilepanel.admin/exilepanel-admin.db");
    let app = Connection::open(&app_path).map_err(|e| format!("{}: {e}", app_path.display()))?;
    app.busy_timeout(std::time::Duration::from_secs(30)).map_err(|e| e.to_string())?;
    core::db::migrate(&app)?;
    let admin = Connection::open_with_flags(&admin_path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|e| format!("{}: {e}", admin_path.display()))?;
    admin.busy_timeout(std::time::Duration::from_secs(30)).map_err(|e| e.to_string())?;
    Ok((app, admin))
}

fn link(app: &mut Connection, admin: &Connection, cache: &core::timeless::LutCache, game: &str, name: &str) -> Result<String, String> {
    let saved = character::load_character(app, game, name)?.ok_or_else(|| format!("'{name}' não importada"))?;
    let ruthless = saved.data["ruthless"].as_bool().unwrap_or(false);
    let version = core::gamedata::pick_version(admin, game, ruthless).ok().map(|v| v.0);
    let ix = character_link::GameIndex::load(admin, game, version.clone())?;
    let timeless = version.and_then(|v| core::timeless::compute(admin, cache, game, &v, &saved.data).ok());
    let tx = app.transaction().map_err(|e| e.to_string())?;
    let r = character_link::link_character(&tx, &ix, game, &saved.data, timeless.as_ref(), "admin")?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok(format!(
        "{}/{} linhas, {}/{} gems, {}/{} passives",
        r.lines_with_stat, r.lines, r.skills - r.skills_unknown, r.skills, r.passives - r.passives_unknown, r.passives
    ))
}

// Igual ao comando `import_pob_build` (guarda também o código, pra
// `reimportar-pob`).
fn import(app: &mut Connection, admin: &Connection, cache: &core::timeless::LutCache, code: &str, name: &str) -> Result<(), String> {
    let xml = pob_import::decode(code)?;
    let mut b = pob_import::convert(&xml, admin, name)?;
    pob_import::fill_icons(app, &b.game, &mut b.data);
    b.data["pobCode"] = serde_json::Value::String(code.to_string());
    character::save_character(app, &b.game, &b.data)?;
    app.execute(
        "INSERT INTO character_config (game, character, input) VALUES (?1, ?2, ?3)
         ON CONFLICT(game, character) DO UPDATE SET input = excluded.input",
        (&b.game, name, serde_json::Value::Object(b.config.clone()).to_string()),
    )
    .map_err(|e| e.to_string())?;
    for n in &b.notes {
        println!("  nota: {n}");
    }
    println!("{name} ({}): importada; {}", b.game, link(app, admin, cache, &b.game, name)?);
    Ok(())
}

fn all_characters(app: &Connection) -> Result<Vec<(String, String, Option<String>)>, String> {
    app.prepare("SELECT game, name, json_extract(data, '$.pobCode') FROM characters ORDER BY game, name")
        .and_then(|mut s| s.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect())
        .map_err(|e| e.to_string())
}

fn reimport(app: &mut Connection, admin: &Connection, cache: &core::timeless::LutCache, only: &[String]) -> Result<usize, String> {
    let mut n = 0;
    for (_, name, code) in all_characters(app)? {
        if !only.is_empty() && !only.contains(&name) {
            continue;
        }
        let Some(code) = code else {
            if !only.is_empty() {
                println!("{name}: sem código do PoB guardado — usa importar-pob <ficheiro> \"{name}\"");
            }
            continue;
        };
        match import(app, admin, cache, &code, &name) {
            Ok(()) => n += 1,
            Err(e) => println!("{name}: ERRO {e}"),
        }
    }
    Ok(n)
}

fn relink(app: &mut Connection, admin: &Connection, cache: &core::timeless::LutCache, only: &[String]) -> Result<(), String> {
    for (game, name, _) in all_characters(app)? {
        if !only.is_empty() && !only.contains(&name) {
            continue;
        }
        match link(app, admin, cache, &game, &name) {
            Ok(r) => println!("{name} ({game}): religada; {r}"),
            Err(e) => println!("{name} ({game}): ERRO {e}"),
        }
    }
    Ok(())
}

pub fn run(args: &[String]) -> Result<(), String> {
    let (mut app, admin) = open_dbs()?;
    let cache = core::timeless::LutCache::default();
    let rest = args.get(1..).unwrap_or_default();
    match args.first().map(String::as_str) {
        Some("religar") => relink(&mut app, &admin, &cache, rest),
        Some("importar-pob") => {
            let [file, name] = rest else {
                return Err("uso: importar-pob <ficheiro com código/XML> <nome>".into());
            };
            let code = std::fs::read_to_string(file).map_err(|e| format!("{file}: {e}"))?;
            import(&mut app, &admin, &cache, code.trim(), name)
        }
        Some("reimportar-pob") => reimport(&mut app, &admin, &cache, rest).map(|n| println!("{n} build(s) reimportada(s)")),
        Some("calc") => {
            let [name] = rest else {
                return Err("uso: calc <nome> (opcional: STAT=<padrão> pra filtrar os stats impressos)".into());
            };
            let game: String = app
                .query_row("SELECT game FROM characters WHERE name = ?1", [name], |r| r.get(0))
                .map_err(|_| format!("'{name}' não encontrada"))?;
            let filter = std::env::var("STAT").ok();
            let r = core::calc::calculate(&app, &admin, &game, name, 1)?;
            for sk in &r.skills {
                let get = |k: &str| sk.stats.get(k).map(|s| s.value);
                let g = |k: &str| get(k).map(|v| format!("{k}={v:.2}")).unwrap_or_default();
                println!(
                    "SKILL\t{}\t{}\tCombinedDPS={}\tTotalDPS={}\t{} {} {} {}",
                    sk.group, sk.name,
                    get("CombinedDPS").map(|v| format!("{v:.1}")).unwrap_or_else(|| "-".into()),
                    get("EffectiveDPS").or_else(|| get("DPS")).map(|v| format!("{v:.1}")).unwrap_or_else(|| "-".into()),
                    g("ImpaleDPS"), g("ImpaleModifier"), g("ImpaleStacks"), g("ImpaleStoredDamage"),
                );
                for x in &sk.supports {
                    println!("  SUP\t{}\tid={:?}\tapplies={}\tminion={}", x.name, x.id, x.applies, x.minion);
                }
                if let Some(pat) = &filter {
                    let mut keys: Vec<&String> = sk.stats.keys().filter(|k| k.contains(pat.as_str())).collect();
                    keys.sort();
                    for k in keys {
                        println!("    {k} = {:.4}", sk.stats[k].value);
                    }
                }
            }
            Ok(())
        }
        Some("contrib") => {
            // Testa a contribuição % (item 4): p/ a skill de maior DPS, corre o
            // cálculo sem cada fonte (item/nó) e mostra o delta — como o hover
            // verde/vermelho do PoB. uso: contrib <nome> [N=top N fontes]
            let [name] = rest else {
                return Err("uso: contrib <nome> (opcional: N=<quantas fontes mostrar>)".into());
            };
            let topn: usize = std::env::var("N").ok().and_then(|s| s.parse().ok()).unwrap_or(20);
            let game: String = app
                .query_row("SELECT game FROM characters WHERE name = ?1", [name], |r| r.get(0))
                .map_err(|_| format!("'{name}' não encontrada"))?;
            let base = core::calc::calculate(&app, &admin, &game, name, 1)?;
            // Skill de referência = maior headline.
            let head = |sk: &core::calc::skills::SkillOut| {
                for k in ["CombinedDPS", "EffectiveDPS", "DPS", "AverageDamage"] {
                    if let Some(s) = sk.stats.get(k) {
                        return s.value;
                    }
                }
                0.
            };
            let Some(refsk) = base.skills.iter().max_by(|a, b| head(a).total_cmp(&head(b))) else {
                return Err("sem skills".into());
            };
            let (g, sn, part) = (refsk.group, refsk.name.clone(), refsk.part.clone());
            println!("Skill de referência: [{g}] {sn}{}  headline={:.1}", part.as_deref().map(|p| format!(" ({p})")).unwrap_or_default(), head(refsk));
            // Fontes distintas.
            let mut st = app
                .prepare("SELECT DISTINCT owner_type, owner_id FROM character_mod_lines WHERE game = ?1 AND character = ?2")
                .map_err(|e| e.to_string())?;
            let mut sources: Vec<(String, String)> = st
                .query_map((&game, name), |r| Ok((r.get(0)?, r.get(1)?)))
                .map_err(|e| e.to_string())?
                .flatten()
                .collect();
            // Supports (não são linhas de character_mod_lines): owner "support".
            let mut ss = app
                .prepare("SELECT item_id FROM character_skills WHERE game = ?1 AND character = ?2 AND support = 1 AND item_id IS NOT NULL")
                .map_err(|e| e.to_string())?;
            for id in ss.query_map((&game, name), |r| r.get::<_, String>(0)).map_err(|e| e.to_string())?.flatten() {
                sources.push(("support".into(), id));
            }
            drop(ss);
            let mut rows: Vec<(String, core::calc::StatDelta)> = vec![];
            for (ot, oid) in &sources {
                let ex = (ot.clone(), oid.clone());
                let without = core::calc::calculate_ex(&app, &admin, &game, name, 1, std::slice::from_ref(&ex))?;
                let d = core::calc::contribution_deltas(&base, &without, Some(g), Some(&sn), part.as_deref());
                if let Some(first) = d.into_iter().next() {
                    rows.push((format!("{ot}:{oid}"), first));
                }
            }
            rows.sort_by(|a, b| b.1.delta.abs().total_cmp(&a.1.delta.abs()));
            for (src, d) in rows.into_iter().take(topn) {
                println!("{src}\t{}\tΔ={:+.1}\t{:+.1}%", d.stat, d.delta, d.pct);
            }
            Ok(())
        }
        Some("nodepower") => {
            // Testa o "node power" (add/remove) + mede o tempo dum calc.
            // uso: nodepower <nome> <add_csv|-> <remove_csv|->
            use core::account::character_link::{clean, numbers, template};
            use std::time::Instant;
            let (name, add_s, rem_s) = match rest {
                [name, a, r] => (name, a.as_str(), r.as_str()),
                [name, a] => (name, a.as_str(), "-"),
                _ => return Err("uso: nodepower <nome> <add_csv|-> [remove_csv|-]".into()),
            };
            let parse = |s: &str| -> Vec<i64> { if s == "-" { vec![] } else { s.split(',').filter_map(|x| x.trim().parse().ok()).collect() } };
            let add = parse(add_s);
            let remove = parse(rem_s);
            let game: String = app
                .query_row("SELECT game FROM characters WHERE name = ?1", [name], |r| r.get(0))
                .map_err(|_| format!("'{name}' não encontrada"))?;
            let t0 = Instant::now();
            let base = core::calc::calculate(&app, &admin, &game, name, 1)?;
            println!("1 calc (base) = {} ms", t0.elapsed().as_millis());
            let tv: Option<String> = app
                .query_row("SELECT tree_version FROM character_link_status WHERE game = ?1 AND character = ?2", (&game, name), |r| r.get(0))
                .ok();
            let exclude: Vec<(String, String)> = remove.iter().map(|id| ("node".to_string(), id.to_string())).collect();
            app.execute("SAVEPOINT np", []).map_err(|e| e.to_string())?;
            for &node_id in &add {
                let stats: Vec<String> = admin
                    .prepare("SELECT s.text FROM passive_nodes n JOIN passive_node_stats s ON s.node_ref = n.id WHERE n.game = ?1 AND n.node_id = ?2 AND n.tree_version = COALESCE(?3, n.tree_version) ORDER BY s.line_index")
                    .and_then(|mut st| st.query_map((&game, node_id, tv.as_deref()), |r| r.get::<_, String>(0)).map(|rs| rs.flatten().collect()))
                    .unwrap_or_default();
                app.execute("INSERT OR IGNORE INTO character_passives (game,character,node_id,kind) VALUES (?1,?2,?3,'test')", rusqlite::params![game, name, node_id]).map_err(|e| e.to_string())?;
                for (i, raw) in stats.iter().enumerate() {
                    let text = clean(raw);
                    if text.trim().is_empty() { continue; }
                    let tpl = template(&text);
                    let vals = serde_json::to_string(&numbers(&text)).unwrap_or_else(|_| "[]".into());
                    app.execute(r#"INSERT INTO character_mod_lines (game,character,owner_type,owner_id,line_index,kind,text,template,"values",stat_status,active) VALUES (?1,?2,'node',?3,?4,'passive',?5,?6,?7,'ok',1)"#,
                        rusqlite::params![game, name, node_id.to_string(), i as i64, text, tpl, vals]).map_err(|e| e.to_string())?;
                }
            }
            let with = core::calc::calculate_ex(&app, &admin, &game, name, 1, &exclude)?;
            app.execute("ROLLBACK TO np", []).ok();
            app.execute("RELEASE np", []).ok();
            println!("add={add:?} remove={remove:?}");
            let ts = core::calc::top_skill(&base);
            let (g, n, p) = ts.as_ref().map_or((None, None, None), |(g, n, p)| (Some(*g), Some(n.as_str()), p.as_deref()));
            for d in core::calc::contribution_deltas(&with, &base, g, n, p) {
                println!("  {}\t{:+.1}\t{:+.1}%", d.stat, d.delta, d.pct);
            }
            Ok(())
        }
        Some("itemdelta") => {
            // Ponto 2: price check vs item equipado. Lê o texto do item (como
            // viria do clipboard) de <ficheiro>, mapeia os mods via stat_lines,
            // troca-o pelo item <id> do slot e mostra o delta na skill de topo.
            // uso: itemdelta <nome> <ficheiro-do-item> [id-do-item-atual]
            let (name, file, replace) = match rest {
                [name, file, rep] => (name, file.as_str(), Some(rep.clone())),
                [name, file] => (name, file.as_str(), None),
                _ => return Err("uso: itemdelta <nome> <ficheiro-do-item> [id-do-item-atual-no-slot]".into()),
            };
            let game: String = app
                .query_row("SELECT game FROM characters WHERE name = ?1", [name], |r| r.get(0))
                .map_err(|_| format!("'{name}' não encontrada"))?;
            let text = std::fs::read_to_string(file).map_err(|e| format!("ler {file}: {e}"))?;
            let parsed = core::price_check::parser::parse_item_text(&text, &game)?;
            println!("Item: [{}] {} ({})  base={:?}  mods={}", parsed.item_class, parsed.name, parsed.rarity, parsed.base_type, parsed.mods.len());
            let item = serde_json::json!({
                "rarity": parsed.rarity.clone(),
                "name": parsed.name.clone(),
                "baseType": parsed.base_type.clone(),
                "typeLine": parsed.base_type.clone().unwrap_or_else(|| parsed.name.clone()),
                "ilvl": parsed.item_level.unwrap_or(0),
                "explicitMods": parsed.mods.iter().map(|m| serde_json::json!({ "description": m.text })).collect::<Vec<_>>(),
            });
            let tv: Option<String> = app
                .query_row("SELECT tree_version FROM character_link_status WHERE game = ?1 AND character = ?2", (&game, name), |r| r.get::<_, Option<String>>(0))
                .ok()
                .flatten();
            let ix = core::account::character_link::GameIndex::load(&admin, &game, tv)?;
            let lines = core::account::character_link::link_item(&ix, &item);
            println!("Linhas do item (mapeadas vs stat_lines):");
            for l in &lines {
                println!("  [{}] {}  {:?}  status={:?}", l.kind, l.text, l.values, l.stat_status);
            }
            let mut added = core::calc::Extra::default();
            for l in &lines {
                let vals = serde_json::to_string(&l.values).unwrap_or_else(|_| "[]".into());
                added.rows.push(("item".into(), "pricecheck".into(), l.kind.clone(), l.text.clone(), l.template.clone(), vals));
            }
            let base = core::calc::calculate(&app, &admin, &game, name, 1)?;
            // Sem id explícito → infere o slot do base (como o comando da app).
            let replace = replace.or_else(|| {
                let it: Option<String> = parsed.base_type.as_ref().and_then(|b| {
                    admin.query_row("SELECT item_type FROM base_items WHERE game = ?1 AND name = ?2", (&game, b), |r| r.get::<_, Option<String>>(0)).ok().flatten()
                });
                let slots = core::gamedata::candidate_slots(it.as_deref().unwrap_or(""));
                let eq = core::gamedata::equipped_in_slots(&app, &game, name, &slots);
                println!("Slot inferido: item_type={:?} slots={:?} equipados={:?}", it, slots, eq);
                eq.into_iter().next().map(|(id, _, _)| id)
            });
            println!("A substituir item: {:?}", replace);
            let exclude: Vec<(String, String)> = replace.iter().map(|id| ("item".to_string(), id.clone())).collect();
            // slot do item substituído → bónus de anéis/amuleto e espelho
            // (Kalandra's Touch) tratam o item novo igual ao que remove.
            added.item_slot = replace.as_ref().and_then(|id| {
                app.query_row("SELECT slot FROM character_items WHERE game = ?1 AND character = ?2 AND item_id = ?3", (&game, name, id), |r| r.get::<_, Option<String>>(0)).ok().flatten()
            });
            let with = core::calc::calculate_ex_added(&app, &admin, &game, name, 1, &exclude, &added)?;
            // SKILL=<grupo> força a skill de referência (senão = maior DPS).
            let (g, n, p) = match std::env::var("SKILL").ok().and_then(|s| s.parse::<i64>().ok()) {
                Some(gr) => base.skills.iter().find(|s| s.group == gr).map_or((None, None, None), |s| (Some(s.group), Some(s.name.clone()), s.part.clone())),
                None => core::calc::top_skill(&base).map_or((None, None, None), |(g, n, p)| (Some(g), Some(n), p)),
            };
            println!("Skill de referência: {:?}", n);
            println!("Delta (item novo − atual) na skill de referência + stats globais:");
            for d in core::calc::contribution_deltas(&with, &base, g, n.as_deref(), p.as_deref()) {
                println!("  {:<28} {:+.1}  ({:+.2}%)   base {:.1}", d.stat, d.delta, d.pct, d.base);
            }
            Ok(())
        }
        Some("sync") => {
            let n = reimport(&mut app, &admin, &cache, &[])?;
            println!("{n} build(s) do PoB reimportada(s)");
            // As do PoB já ficaram ligadas na importação.
            let pob: Vec<String> = all_characters(&app)?.into_iter().filter(|c| c.2.is_some()).map(|c| c.1).collect();
            for (game, name, _) in all_characters(&app)? {
                if pob.contains(&name) {
                    continue;
                }
                match link(&mut app, &admin, &cache, &game, &name) {
                    Ok(r) => println!("{name} ({game}): religada; {r}"),
                    Err(e) => println!("{name} ({game}): ERRO {e}"),
                }
            }
            Ok(())
        }
        _ => Err("comandos: religar [nome...] | importar-pob <ficheiro> <nome> | reimportar-pob [nome...] | calc <nome> | itemdelta <nome> <ficheiro> [id] | sync".into()),
    }
}
