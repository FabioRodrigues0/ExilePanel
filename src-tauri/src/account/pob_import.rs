// Import de builds do Path of Building (código de partilha ou XML) —
// pedido do user 2026-10-24: colar o código do PoB (pobb.in, poe.ninja,
// "Export" do PoB) em vez da API da GGG.
//
// O código é o XML da build comprimido (zlib) em base64 "url-safe". A build
// é convertida pra MESMA forma do JSON da character API da GGG (o que o
// import normal guarda em `characters.data`), por isso o resto (Religar,
// Calculator) não muda. O que a API dá já calculado e o PoB não guarda
// (defesas e dano das armas com os mods locais — `properties`) é calculado
// aqui a partir das bases da BD de jogo, como o `Item.lua` do PoB.
// A Configuração da build (tab Configuration do PoB) vem junto.

use std::collections::{HashMap, HashSet};
use std::io::Read;

use base64::Engine;
use regex::Regex;
use rusqlite::{Connection, OptionalExtension};
use serde_json::{json, Map, Value as JsonValue};

pub struct PobBuild {
    pub game: String,
    pub data: JsonValue,
    // Inputs da Configuração do PoB (mesmos nomes de `var`).
    pub config: Map<String, JsonValue>,
    // Avisos pro user (items sem base conhecida, jewels sem slot...).
    pub notes: Vec<String>,
}

// Código de partilha → XML. Aceita também o XML colado diretamente.
pub fn decode(code: &str) -> Result<String, String> {
    let code = code.trim();
    if code.starts_with('<') {
        return Ok(code.to_string());
    }
    let clean: String = code.chars().filter(|c| !c.is_whitespace()).collect();
    let raw = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(clean.trim_end_matches('='))
        .map_err(|e| format!("o código não é um código de build do PoB (base64: {e})"))?;
    let mut xml = String::new();
    flate2::read::ZlibDecoder::new(&raw[..])
        .read_to_string(&mut xml)
        .map_err(|e| format!("o código não é um código de build do PoB (zlib: {e})"))?;
    Ok(xml)
}

fn child<'a, 'i>(n: roxmltree::Node<'a, 'i>, tag: &str) -> Option<roxmltree::Node<'a, 'i>> {
    n.children().find(|c| c.has_tag_name(tag))
}

fn children<'a, 'i>(n: roxmltree::Node<'a, 'i>, tag: &'a str) -> impl Iterator<Item = roxmltree::Node<'a, 'i>> + 'a {
    n.children().filter(move |c| c.has_tag_name(tag))
}

fn id_list(s: Option<&str>) -> Vec<i64> {
    s.unwrap_or_default()
        .split(',')
        .filter_map(|x| x.trim().parse().ok())
        .collect()
}

pub fn convert(xml: &str, game_db: &Connection, name: &str) -> Result<PobBuild, String> {
    let doc = roxmltree::Document::parse(xml).map_err(|e| format!("XML da build inválido: {e}"))?;
    let root = doc.root_element();
    let build = child(root, "Build").ok_or("XML sem <Build>")?;
    let tree = child(root, "Tree").ok_or("XML sem <Tree>")?;
    let active_spec = tree.attribute("activeSpec").and_then(|s| s.parse::<usize>().ok()).unwrap_or(1);
    let spec = children(tree, "Spec")
        .nth(active_spec.saturating_sub(1))
        .or_else(|| child(tree, "Spec"))
        .ok_or("XML sem <Spec> na árvore")?;
    let tree_version = spec.attribute("treeVersion").unwrap_or_default();
    // PoB2 numera as árvores 0_x; o PoB1 usa a versão do jogo (3_xx).
    let game = if tree_version.starts_with("0_") { "poe2" } else { "poe1" };
    let mut notes = vec![];

    let class = match spec.attribute("ascendancyInternalId").filter(|s| !s.is_empty()) {
        Some(asc) => asc.to_string(),
        None => build
            .attribute("ascendClassName")
            .filter(|s| !s.is_empty() && *s != "None")
            .or_else(|| build.attribute("className"))
            .unwrap_or_default()
            .to_string(),
    };
    let level: i64 = build.attribute("level").and_then(|l| l.parse().ok()).unwrap_or(1);

    // ---- Árvore ----
    let set1 = id_list(child(spec, "WeaponSet1").and_then(|n| n.attribute("nodes")));
    let set2 = id_list(child(spec, "WeaponSet2").and_then(|n| n.attribute("nodes")));
    let hashes: Vec<i64> = id_list(spec.attribute("nodes"))
        .into_iter()
        .filter(|n| !set1.contains(n) && !set2.contains(n))
        .collect();
    let mut specialisations = Map::new();
    if !set1.is_empty() {
        specialisations.insert("set1".into(), json!(set1));
    }
    if !set2.is_empty() {
        specialisations.insert("set2".into(), json!(set2));
    }
    // "{node,effect},{node,effect}" (PoE1).
    let mut mastery = Map::new();
    let re_mastery = Regex::new(r"\{(\d+),(\d+)\}").unwrap();
    for c in re_mastery.captures_iter(spec.attribute("masteryEffects").unwrap_or_default()) {
        mastery.insert(c[1].to_string(), json!(c[2].parse::<i64>().unwrap_or(0)));
    }
    // Atributos escolhidos (PoE2): mesmos stats que a GGG dá em `skill_overrides`.
    let mut overrides = Map::new();
    if let Some(o) = child(spec, "Overrides").and_then(|o| child(o, "AttributeOverride")) {
        for (attr, name) in [("strNodes", "Strength"), ("dexNodes", "Dexterity"), ("intNodes", "Intelligence")] {
            for node in id_list(o.attribute(attr)) {
                let stats: Vec<String> = game_db
                    .query_row(
                        "SELECT c.stats FROM passive_node_choices c JOIN passive_nodes n ON n.id = c.node_ref
                         WHERE n.game = ?1 AND n.node_id = ?2 AND c.name = ?3 ORDER BY n.tree_version DESC LIMIT 1",
                        (game, node, name),
                        |r| r.get::<_, String>(0),
                    )
                    .optional()
                    .ok()
                    .flatten()
                    .and_then(|s| serde_json::from_str(&s).ok())
                    .unwrap_or_else(|| vec![format!("+5 to {name}")]);
                overrides.insert(node.to_string(), json!({"name": name, "stats": stats}));
            }
        }
    }

    // ---- Items ----
    let items_el = child(root, "Items").ok_or("XML sem <Items>")?;
    let mut raw_items: HashMap<String, (String, HashMap<usize, f64>)> = HashMap::new();
    for it in children(items_el, "Item") {
        let ranges = children(it, "ModRange")
            .filter_map(|m| Some((m.attribute("id")?.parse().ok()?, m.attribute("range")?.parse().ok()?)))
            .collect();
        let text: String = it.children().filter(|c| c.is_text()).filter_map(|c| c.text()).collect();
        raw_items.insert(it.attribute("id").unwrap_or_default().to_string(), (text, ranges));
    }
    let active_set = items_el.attribute("activeItemSet").unwrap_or("1");
    let item_set = children(items_el, "ItemSet")
        .find(|s| s.attribute("id") == Some(active_set))
        .or_else(|| child(items_el, "ItemSet"));
    let mut equipment = vec![];
    let mut slots: Vec<(String, String)> = vec![];
    if let Some(set) = item_set {
        for s in children(set, "Slot") {
            if let (Some(n), Some(id)) = (s.attribute("name"), s.attribute("itemId")) {
                slots.push((n.to_string(), id.to_string()));
            }
        }
    }
    // PoB antigo: slots diretamente em <Items>.
    if slots.is_empty() {
        for s in children(items_el, "Slot") {
            if let (Some(n), Some(id)) = (s.attribute("name"), s.attribute("itemId")) {
                slots.push((n.to_string(), id.to_string()));
            }
        }
    }
    // Jewels socketadas em items (ex. "Gloves Jewel Socket 1"): os mods
    // aplicam-se globalmente (sem raio), como o PoB enquanto o item está
    // equipado. Vão pra lista de jewels (não são slots de equipamento).
    let mut socket_jewels = vec![];
    for (slot, id) in &slots {
        if id == "0" {
            continue;
        }
        let Some((text, ranges)) = raw_items.get(id) else { continue };
        if slot.contains("Jewel Socket") {
            match item_json(text, ranges, game_db, game, &format!("pob-{id}")) {
                Ok(mut j) => {
                    j["inventoryId"] = json!("ItemJewel");
                    j["x"] = json!(-1);
                    j["y"] = json!(0);
                    socket_jewels.push(j);
                }
                Err(e) => notes.push(format!("{slot}: {e}")),
            }
            continue;
        }
        let Some((inv, x)) = inventory_slot(slot) else { continue };
        match item_json(text, ranges, game_db, game, &format!("pob-{id}")) {
            Ok(mut j) => {
                j["inventoryId"] = json!(inv);
                j["x"] = json!(x);
                j["y"] = json!(0);
                equipment.push(j);
            }
            Err(e) => notes.push(format!("{slot}: {e}")),
        }
    }

    // ---- Jewels da árvore ----
    let jewel_slots: Vec<i64> = game_db
        .query_row(
            "SELECT jewel_slots FROM passive_tree_versions WHERE game = ?1 ORDER BY is_latest DESC, tree_version DESC LIMIT 1",
            [game],
            |r| r.get::<_, String>(0),
        )
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    let multiplier: f64 = game_db
        .query_row("SELECT data FROM game_constants WHERE game = ?1 AND name = 'gameConstants'", [game], |r| r.get::<_, String>(0))
        .ok()
        .and_then(|s| serde_json::from_str::<JsonValue>(&s).ok())
        .and_then(|v| v["PassiveTreeJewelDistanceMultiplier"].as_f64())
        .unwrap_or(1.2);
    let mut jewels = vec![];
    let mut jewel_data = Map::new();
    // Nodes alocados por "Allocates X" dos items (anoints): o PoB conta-os como
    // alocados — inclui jewel sockets concedidos (ex. amuleto "Allocates
    // Zarokh's Gift" dá o socket onde encaixa uma jewel). Sem isto a jewel
    // desse socket ficava de fora (o node não está nos `nodes` da árvore).
    let anointed: HashSet<i64> = {
        let version: Option<String> = game_db
            .query_row(
                "SELECT tree_version FROM passive_tree_versions WHERE game = ?1 ORDER BY is_latest DESC, tree_version DESC LIMIT 1",
                [game],
                |r| r.get(0),
            )
            .ok();
        let mut set = HashSet::new();
        if let Some(version) = version {
            if let Ok(mut stmt) = game_db.prepare(
                "SELECT node_id FROM passive_nodes WHERE game = ?1 AND tree_version = ?2 AND name = ?3
                 ORDER BY CASE node_type WHEN 'notable' THEN 0 WHEN 'jewel_socket' THEN 1 ELSE 2 END LIMIT 1",
            ) {
                for j in &equipment {
                    for key in ["enchantMods", "implicitMods", "explicitMods"] {
                        for m in j[key].as_array().into_iter().flatten() {
                            let desc = m["description"].as_str().or_else(|| m.as_str()).unwrap_or_default();
                            if let Some(name) = desc.strip_prefix("Allocates ") {
                                if let Ok(id) = stmt.query_row((game, &version, name.trim()), |r| r.get::<_, i64>(0)) {
                                    set.insert(id);
                                }
                            }
                        }
                    }
                }
            }
        }
        set
    };
    let sockets: Vec<(i64, String)> = child(spec, "Sockets")
        .map(|s| {
            children(s, "Socket")
                .filter_map(|n| Some((n.attribute("nodeId")?.parse().ok()?, n.attribute("itemId")?.to_string())))
                .collect()
        })
        .unwrap_or_default();
    for (node, id) in sockets {
        if id == "0" {
            continue;
        }
        // Socket sem o node alocado: o PoB ignora a jewel.
        if !(hashes.contains(&node) || set1.contains(&node) || set2.contains(&node) || anointed.contains(&node)) {
            continue;
        }
        let Some((text, ranges)) = raw_items.get(&id) else { continue };
        let Some(x) = jewel_slots.iter().position(|n| *n == node) else {
            notes.push(format!("jewel no node {node}: socket desconhecido na árvore"));
            continue;
        };
        match item_json(text, ranges, game_db, game, &format!("pob-{id}")) {
            Ok(mut j) => {
                let base = j["baseType"].as_str().unwrap_or_default().to_string();
                let mut d = Map::new();
                d.insert("type".into(), json!(jewel_type(&base)));
                if let Some((inner, outer)) = j["_radius"].as_str().and_then(radius_of) {
                    d.insert("radius".into(), json!((outer * multiplier).round()));
                    if inner > 0. {
                        d.insert("radiusMin".into(), json!((inner * multiplier).round()));
                    }
                }
                jewel_data.insert(x.to_string(), JsonValue::Object(d));
                j["inventoryId"] = json!("PassiveJewels");
                j["x"] = json!(x);
                j["y"] = json!(0);
                jewels.push(j);
            }
            Err(e) => notes.push(format!("jewel {node}: {e}")),
        }
    }
    jewels.append(&mut socket_jewels);
    for j in equipment.iter_mut().chain(jewels.iter_mut()) {
        if let Some(o) = j.as_object_mut() {
            o.remove("_radius");
        }
    }

    // ---- Skills ----
    let mut skills = vec![];
    if let Some(sk) = child(root, "Skills") {
        let active = sk.attribute("activeSkillSet").unwrap_or("1");
        let set = children(sk, "SkillSet")
            .find(|s| s.attribute("id") == Some(active))
            .or_else(|| child(sk, "SkillSet"));
        let groups: Vec<roxmltree::Node> = match set {
            Some(s) => children(s, "Skill").collect(),
            None => children(sk, "Skill").collect(),
        };
        for (gi, g) in groups.into_iter().enumerate() {
            if g.attribute("enabled") == Some("false") {
                continue;
            }
            let gems: Vec<JsonValue> = children(g, "Gem")
                .filter(|gem| gem.attribute("enabled") != Some("false"))
                .enumerate()
                .map(|(i, gem)| gem_json(gem, gi, i))
                .collect();
            // 1ª gem que não é support = a skill; as outras vão nos sockets dela.
            let Some(main) = gems.iter().position(|g| !g["support"].as_bool().unwrap_or(false)) else {
                continue;
            };
            let mut skill = gems[main].clone();
            let rest: Vec<JsonValue> = gems.iter().enumerate().filter(|(i, _)| *i != main).map(|(_, g)| g.clone()).collect();
            skill["socketedItems"] = json!(rest);
            // Skill dada por uma arma: fica presa ao weapon set dessa arma
            // (CalcSetup: `sourceSlot.weaponSet`) — inventoryId = o slot.
            let weapon_slot = g
                .attribute("slot")
                .and_then(inventory_slot)
                .map(|(inv, _)| inv)
                .filter(|inv| inv.starts_with("Weapon") || inv.starts_with("Offhand"));
            skill["inventoryId"] = json!(weapon_slot.unwrap_or(if g.attribute("source").is_some() { "ItemSkills" } else { "Skills" }));
            skill["pobSource"] = json!(g.attribute("source").is_some());
            skills.push(skill);
        }
        // O grupo normal herda o slot do grupo do item com a mesma skill.
        let bound: HashMap<String, JsonValue> = skills
            .iter()
            .filter(|s| s["pobSource"] == json!(true))
            .filter(|s| s["inventoryId"].as_str().is_some_and(|i| i.starts_with("Weapon") || i.starts_with("Offhand")))
            .filter_map(|s| Some((s["typeLine"].as_str()?.to_string(), s["inventoryId"].clone())))
            .collect();
        for s in skills.iter_mut().filter(|s| s["pobSource"] == json!(false)) {
            if let Some(inv) = s["typeLine"].as_str().and_then(|n| bound.get(n)) {
                s["inventoryId"] = inv.clone();
            }
        }
        // Grupo da skill dada pela árvore/item (`source="Tree:N"`) + grupo
        // antigo sem source com a mesma skill: o PoB funde-os num só
        // (CalcSetup `legacyGroup`) — fica o que tem as supports.
        let plain: HashSet<String> = skills
            .iter()
            .filter(|s| s["pobSource"] == json!(false))
            .filter_map(|s| s["typeLine"].as_str().map(str::to_string))
            .collect();
        skills.retain(|s| s["pobSource"] == json!(false) || !s["typeLine"].as_str().is_some_and(|n| plain.contains(n)));
        for s in &mut skills {
            if let Some(o) = s.as_object_mut() {
                o.remove("pobSource");
            }
        }
    }

    // ---- Configuração ----
    let mut config = Map::new();
    if let Some(cfg) = child(root, "Config") {
        let active = cfg.attribute("activeConfigSet").unwrap_or("1");
        let set = children(cfg, "ConfigSet")
            .find(|s| s.attribute("id") == Some(active))
            .unwrap_or(cfg);
        for i in children(set, "Input") {
            let Some(var) = i.attribute("name") else { continue };
            let v = if let Some(b) = i.attribute("boolean") {
                json!(b == "true")
            } else if let Some(n) = i.attribute("number").and_then(|n| n.parse::<f64>().ok()) {
                json!(n)
            } else if let Some(s) = i.attribute("string") {
                json!(s)
            } else {
                continue;
            };
            config.insert(var.to_string(), v);
        }
    }

    // Recompensas de quests: o PoB2 guarda-as na Configuração (vars `quest*`)
    // e aplica-as pela secção "Quest Rewards" do ConfigOptions — ficam no
    // `config` e são aplicadas por `calc_config`, incluindo os checks default-on
    // que o PoB não grava (ex. Eye of Hinekora Silent Hall = 5% max Mana).
    // `quest_stats` (owner "quest" no link) deixa de ser usado.
    let quest_stats: Vec<String> = vec![];

    let data = json!({
        "name": name,
        "class": class,
        "level": level,
        "league": "PoB",
        "realm": game,
        "source": "pob",
        "equipment": equipment,
        "jewels": jewels,
        "skills": skills,
        "passives": {
            "hashes": hashes,
            "specialisations": specialisations,
            "mastery_effects": mastery,
            "skill_overrides": overrides,
            "jewel_data": jewel_data,
            "quest_stats": quest_stats,
        },
    });
    Ok(PobBuild { game: game.to_string(), data, config, notes })
}

// O PoB não guarda imagens: os ícones vêm das personagens importadas da
// GGG (pedido do user) — unique pelo nome, resto pela base, gems pelo nome.
pub fn fill_icons(app_db: &Connection, game: &str, data: &mut JsonValue) {
    let mut uniques: HashMap<String, String> = HashMap::new();
    let mut bases: HashMap<String, String> = HashMap::new();
    let mut gems: HashMap<String, String> = HashMap::new();
    fn walk(it: &JsonValue, u: &mut HashMap<String, String>, b: &mut HashMap<String, String>, g: &mut HashMap<String, String>) {
        if let Some(icon) = it["icon"].as_str() {
            let key = |k: &str| it[k].as_str().unwrap_or_default().to_string();
            if it["frameType"].as_i64() == Some(4) || it["frameTypeId"].as_str() == Some("Gem") {
                g.entry(key("typeLine")).or_insert_with(|| icon.to_string());
            } else if it["frameType"].as_i64() == Some(3) || it["rarity"].as_str() == Some("Unique") {
                u.entry(key("name")).or_insert_with(|| icon.to_string());
            } else {
                b.entry(key("baseType")).or_insert_with(|| icon.to_string());
            }
        }
        for s in it["socketedItems"].as_array().into_iter().flatten() {
            walk(s, u, b, g);
        }
    }
    let rows: Vec<String> = app_db
        .prepare("SELECT data FROM characters WHERE game = ?1 AND COALESCE(json_extract(data, '$.source'), '') != 'pob'")
        .and_then(|mut st| st.query_map([game], |r| r.get(0))?.collect())
        .unwrap_or_default();
    for d in rows.iter().filter_map(|r| serde_json::from_str::<JsonValue>(r).ok()) {
        for k in ["equipment", "jewels", "skills"] {
            for it in d[k].as_array().into_iter().flatten() {
                walk(it, &mut uniques, &mut bases, &mut gems);
            }
        }
    }
    let pick = |it: &JsonValue| -> Option<String> {
        if it["frameType"].as_i64() == Some(4) {
            return gems.get(it["typeLine"].as_str()?).cloned();
        }
        if it["frameType"].as_i64() == Some(3) {
            return uniques.get(it["name"].as_str()?).cloned();
        }
        bases.get(it["baseType"].as_str()?).cloned()
    };
    for k in ["equipment", "jewels", "skills"] {
        for it in data[k].as_array_mut().into_iter().flatten() {
            if let Some(icon) = pick(it) {
                it["icon"] = json!(icon);
            }
            for s in it["socketedItems"].as_array_mut().into_iter().flatten() {
                if let Some(icon) = pick(s) {
                    s["icon"] = json!(icon);
                }
            }
        }
    }
}

// Slot do PoB → (inventoryId, x) da API (inverso do `slotMap` do ImportTab).
fn inventory_slot(slot: &str) -> Option<(&'static str, i64)> {
    let fixed = match slot {
        "Weapon 1" => Some("Weapon"),
        "Weapon 2" => Some("Offhand"),
        "Weapon 1 Swap" => Some("Weapon2"),
        "Weapon 2 Swap" => Some("Offhand2"),
        "Helmet" => Some("Helm"),
        "Body Armour" => Some("BodyArmour"),
        "Gloves" => Some("Gloves"),
        "Boots" => Some("Boots"),
        "Amulet" => Some("Amulet"),
        "Ring 1" => Some("Ring"),
        "Ring 2" => Some("Ring2"),
        "Ring 3" => Some("Ring3"),
        "Belt" => Some("Belt"),
        // Membros de Incursion (PoE2): a API usa IncursionArm/Leg Left/Right;
        // o slotMap do ImportTab mapeia-os para "Arm/Leg 1/2". Os implícitos
        // deles (ex. "10% increased Cast Speed" do "Caster Arm") são mods
        // globais — sem isto eram descartados (Coiling perdia ~10% cast speed).
        "Arm 1" => Some("IncursionArmRight"),
        "Arm 2" => Some("IncursionArmLeft"),
        "Leg 1" => Some("IncursionLegRight"),
        "Leg 2" => Some("IncursionLegLeft"),
        _ => None,
    };
    if let Some(f) = fixed {
        return Some((f, 0));
    }
    // Flask 1-2 → x 0-1; Charm N → x N+1 (ImportTab: x > 1 é charm).
    if let Some(n) = slot.strip_prefix("Flask ").and_then(|n| n.parse::<i64>().ok()) {
        return Some(("Flask", n - 1));
    }
    if let Some(n) = slot.strip_prefix("Charm ").and_then(|n| n.parse::<i64>().ok()) {
        return Some(("Flask", n + 1));
    }
    None
}

fn jewel_type(base: &str) -> &'static str {
    let radius = base.starts_with("Time-Lost");
    match (radius, base) {
        (_, b) if b.contains("Diamond") => "JewelDiamond",
        (true, b) if b.contains("Ruby") => "JewelRadiusStr",
        (true, b) if b.contains("Emerald") => "JewelRadiusDex",
        (true, _) => "JewelRadiusInt",
        (false, b) if b.contains("Ruby") => "JewelStr",
        (false, b) if b.contains("Emerald") => "JewelDex",
        _ => "JewelInt",
    }
}

// "Radius: Large" → (inner, outer) do PoB (`data.jewelRadii`).
fn radius_of(label: &str) -> Option<(f64, f64)> {
    Some(match label.trim() {
        "Small" => (0., 1000.),
        "Medium" => (0., 1150.),
        "Large" => (0., 1300.),
        "Very Large" => (0., 1500.),
        _ => return None,
    })
}

fn gem_json(gem: roxmltree::Node, group: usize, i: usize) -> JsonValue {
    let name = gem.attribute("nameSpec").unwrap_or_default();
    let gem_id = gem.attribute("gemId").unwrap_or_default();
    let skill_id = gem.attribute("skillId").unwrap_or_default();
    let support = gem_id.contains("SupportGem") || skill_id.starts_with("Support");
    // CalcSetup: o nível da corrupção (Vaal: −1/+1) soma-se ao da gem.
    let corrupt: i64 = gem.attribute("corruptLevel").and_then(|c| c.parse().ok()).unwrap_or(0);
    let level = (gem.attribute("level").and_then(|l| l.parse::<i64>().ok()).unwrap_or(1) + corrupt).max(1).to_string();
    let level = level.as_str();
    let quality = gem.attribute("quality").unwrap_or("0");
    let mut props = vec![json!({"name": "Level", "type": 5, "values": [[level, 0]]})];
    if quality != "0" {
        props.push(json!({"name": "[Quality]", "type": 6, "values": [[format!("+{quality}%"), 1]]}));
    }
    json!({
        "id": format!("pob-gem-{group}-{i}"),
        "typeLine": name,
        "baseType": name,
        "frameType": 4,
        "frameTypeId": "Gem",
        "support": support,
        "corrupted": gem.attribute("corrupted") == Some("true"),
        "properties": props,
    })
}

struct BaseInfo {
    name: String,
    item_type: String,
    spirit: Option<f64>,
    armour: Option<[f64; 5]>, // armour, evasion, es, ward, block
    weapon: Option<[f64; 12]>, // phys/fire/cold/light/chaos min-max, crit, aps
    flask: Option<[f64; 5]>,  // life, mana, duration, used, max
    reload: f64,              // besta: ReloadTimeBase
}

fn base_info(game_db: &Connection, game: &str, name: &str) -> Option<BaseInfo> {
    game_db
        .query_row(
            "SELECT b.name, COALESCE(b.item_type, ''), COALESCE(b.quality, 0), b.spirit,
                    a.armour, a.evasion, a.energy_shield, a.ward, a.block_chance, a.base_item_id IS NOT NULL,
                    w.physical_min, w.physical_max, w.fire_min, w.fire_max, w.cold_min, w.cold_max, w.lightning_min, w.lightning_max,
                    w.chaos_min, w.chaos_max, w.crit_chance_base, w.attack_rate_base, w.base_item_id IS NOT NULL,
                    f.life, f.mana, f.duration, f.charges_used, f.charges_max, f.base_item_id IS NOT NULL,
                    w.reload_time_base
             FROM base_items b
             LEFT JOIN base_item_armour a ON a.base_item_id = b.id
             LEFT JOIN base_item_weapon w ON w.base_item_id = b.id
             LEFT JOIN base_item_flask f ON f.base_item_id = b.id
             WHERE b.game = ?1 AND b.name = ?2",
            (game, name),
            |r| {
                let f = |i: usize| -> rusqlite::Result<f64> { Ok(r.get::<_, Option<f64>>(i)?.unwrap_or(0.)) };
                Ok(BaseInfo {
                    name: r.get(0)?,
                    item_type: r.get(1)?,
                    spirit: r.get(3)?,
                    armour: if r.get::<_, bool>(9)? { Some([f(4)?, f(5)?, f(6)?, f(7)?, f(8)?]) } else { None },
                    weapon: if r.get::<_, bool>(22)? {
                        Some([f(10)?, f(11)?, f(12)?, f(13)?, f(14)?, f(15)?, f(16)?, f(17)?, f(18)?, f(19)?, f(20)?, f(21)?])
                    } else {
                        None
                    },
                    flask: if r.get::<_, bool>(28)? { Some([f(23)?, f(24)?, f(25)?, f(26)?, f(27)?]) } else { None },
                    reload: f(29)?,
                })
            },
        )
        .optional()
        .ok()
        .flatten()
}

// Slots de runa (augment types) do item, como `GetSocketedAugmentTypes` do
// PoB: baseType (weapon/armour/caster) + specificType (o item_type).
fn rune_slots(base: &BaseInfo) -> Vec<String> {
    let it = base.item_type.to_lowercase();
    let base_type = if base.weapon.is_some() {
        Some("weapon")
    } else if base.armour.is_some() {
        Some("armour")
    } else if matches!(it.as_str(), "wand" | "staff" | "sceptre") {
        Some("caster")
    } else {
        None
    };
    let mut slots: Vec<String> = vec![];
    if let Some(b) = base_type {
        slots.push(b.to_string());
    }
    if !it.is_empty() && !slots.iter().any(|s| s == &it) {
        slots.push(it);
    }
    slots
}

// Multiplica todos os números do texto por `factor` (como o `applyRange` do
// PoB com um valueScalar) — pra aplicar o efeito das runas socketadas.
fn scale_numbers(text: &str, factor: f64) -> String {
    if (factor - 1.0).abs() < 1e-9 {
        return text.to_string();
    }
    let re = Regex::new(r"\d+\.?\d*").unwrap();
    re.replace_all(text, |c: &regex::Captures| {
        let s = &c[0];
        let dec = s.split('.').nth(1).map_or(0, str::len);
        let v: f64 = s.parse::<f64>().unwrap_or(0.) * factor;
        if dec == 0 {
            format!("{}", v.round() as i64)
        } else {
            let p = 10f64.powi(dec as i32);
            format!("{}", (v * p).round() / p)
        }
    })
    .into_owned()
}

// Efeito de runas/soul cores socketadas lido dos mods do próprio item
// (ex. "200% increased effect of Socketed Runes" → rune = 2.0).
#[derive(Default, Clone, Copy)]
struct RuneEffect {
    rune: f64,
    soul_core: f64,
    augment: f64,
}

// Regenera as linhas das runas a partir dos dados do Admin (como o
// `ItemClass:UpdateRunes`/`ScaleAddMod` do PoB): o texto `{rune}` gravado no
// item pode ser dum patch antigo (ex. Soul Core of Zalatl em helmet dava 3%
// increased maximum Mana, agora dá 5%); o valor leva o efeito das runas
// socketadas (× (1 + efeito)) e a soma das runas iguais. Devolve `None` se
// não der pra mapear a base ou alguma runa (aí fica o texto original).
fn regen_runes(
    game_db: &Connection,
    game: &str,
    base: &BaseInfo,
    runes: &[String],
    effect: RuneEffect,
) -> Option<Vec<String>> {
    let slots = rune_slots(base);
    if slots.is_empty() {
        return None;
    }
    // Runas iguais juntam-se (o PoB mostra o total); preserva a ordem.
    let mut order: Vec<String> = vec![];
    let mut counts: HashMap<String, usize> = HashMap::new();
    for r in runes {
        if !counts.contains_key(r) {
            order.push(r.clone());
        }
        *counts.entry(r.clone()).or_insert(0) += 1;
    }
    let placeholders = vec!["?"; slots.len()].join(",");
    let sql = format!(
        "SELECT l.description, l.bonded, m.rune_type FROM mod_rune_stat_lines l
         JOIN mod_runes m ON m.id = l.rune_id
         WHERE m.game = ?1 AND m.rune_name = ?2 AND m.slot IN ({placeholders})
         ORDER BY m.slot, l.line_index"
    );
    let mut stmt = game_db.prepare(&sql).ok()?;
    let mut out = vec![];
    for rune in &order {
        let mut params: Vec<String> = vec![game.to_string(), rune.clone()];
        params.extend(slots.iter().cloned());
        let rows: Vec<(String, bool, String)> = stmt
            .query_map(rusqlite::params_from_iter(params.iter()), |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)? != 0, r.get::<_, String>(2)?))
            })
            .ok()?
            .flatten()
            .collect();
        if rows.is_empty() {
            return None; // runa não mapeada: cai no texto original
        }
        let count = counts[rune] as f64;
        for (desc, bonded, rune_type) in rows {
            // Efeito por tipo de augment (como o `ScaleAddMod` do PoB).
            let eff = effect.augment
                + match rune_type.as_str() {
                    "SoulCore" => effect.soul_core,
                    "Rune" => effect.rune,
                    _ => 0.0,
                };
            let scaled = scale_numbers(&desc, count * (1.0 + eff));
            out.push(if bonded { format!("Bonded: {scaled}") } else { scaled });
        }
    }
    Some(out)
}

// Itens mágicos/normais só têm o nome completo: a base é o maior nome de
// base contido nele ("Effervescent Ultimate Life Flask of the Wide").
fn base_from_name(game_db: &Connection, game: &str, full: &str) -> Option<String> {
    game_db
        .query_row(
            "SELECT name FROM base_items WHERE game = ?1 AND instr(?2, name) > 0 ORDER BY length(name) DESC LIMIT 1",
            (game, full),
            |r| r.get(0),
        )
        .optional()
        .ok()
        .flatten()
}

// "(10-20)" com o roll do PoB (`ModRange`, 0..1).
fn apply_range(line: &str, range: f64) -> String {
    let re = Regex::new(r"\((-?[\d.]+)-(-?[\d.]+)\)").unwrap();
    re.replace_all(line, |c: &regex::Captures| {
        let (a, b) = (&c[1], &c[2]);
        let dec = a.split('.').nth(1).map_or(0, str::len).max(b.split('.').nth(1).map_or(0, str::len));
        let (x, y): (f64, f64) = (a.parse().unwrap_or(0.), b.parse().unwrap_or(0.));
        let v = x + (y - x) * range;
        if dec == 0 {
            format!("{}", v.round() as i64)
        } else {
            let p = 10f64.powi(dec as i32);
            format!("{}", (v * p).round() / p)
        }
    })
    .into_owned()
}

// Texto do item no formato do PoB → item no formato da API da GGG.
fn item_json(
    text: &str,
    ranges: &HashMap<usize, f64>,
    game_db: &Connection,
    game: &str,
    id: &str,
) -> Result<JsonValue, String> {
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    let rarity = lines
        .first()
        .and_then(|l| l.strip_prefix("Rarity: "))
        .ok_or("item sem 'Rarity:'")?
        .to_uppercase();
    let mut i = 1;
    let (name, base_line) = match rarity.as_str() {
        "RARE" | "UNIQUE" | "RELIC" => {
            i += 2;
            (lines.get(1).copied().unwrap_or_default().to_string(), lines.get(2).copied().unwrap_or_default().to_string())
        }
        _ => {
            i += 1;
            (String::new(), lines.get(1).copied().unwrap_or_default().to_string())
        }
    };
    let base_name = if base_info(game_db, game, &base_line).is_some() {
        base_line.clone()
    } else {
        base_from_name(game_db, game, &base_line).unwrap_or(base_line.clone())
    };
    let base = base_info(game_db, game, &base_name);

    // Cabeçalho até "Implicits: N".
    let mut header: HashMap<String, String> = HashMap::new();
    let mut runes: Vec<String> = vec![];
    let mut implicits = 0usize;
    while i < lines.len() {
        let l = lines[i];
        i += 1;
        if let Some(n) = l.strip_prefix("Implicits: ") {
            implicits = n.trim().parse().unwrap_or(0);
            break;
        }
        if let Some(r) = l.strip_prefix("Rune: ") {
            runes.push(r.to_string());
            continue;
        }
        if let Some((k, v)) = l.split_once(": ") {
            header.insert(k.to_string(), v.to_string());
        }
    }
    let variant = header.get("Selected Variant").cloned();
    let re_tag = Regex::new(r"^\{([^}]*)\}").unwrap();
    let mut mods: Map<String, JsonValue> = Map::new();
    let mut corrupted = false;
    let mut local: Vec<String> = vec![];
    // Linhas de runa (texto `{rune}`): recolhidas à parte pra regenerar a
    // partir dos dados do Admin (o texto gravado pode ser dum patch antigo).
    let mut rune_texts: Vec<String> = vec![];
    // Efeito das runas socketadas (mods do item, ex. "200% increased effect
    // of Socketed Runes").
    let mut rune_effect = RuneEffect::default();
    let re_effect = Regex::new(r"(?i)(\d+)% increased effect of Socketed (Runes|Soul Cores|Items)").unwrap();
    let mut mod_index = 0usize;
    for (n, raw) in lines[i.min(lines.len())..].iter().enumerate() {
        let mut l = *raw;
        let mut tags: Vec<String> = vec![];
        while let Some(c) = re_tag.captures(l) {
            tags.push(c[1].to_string());
            l = &l[c[0].len()..];
        }
        let implicit = n < implicits;
        if !implicit && matches!(l, "Corrupted" | "Mirrored" | "Split" | "Unidentified" | "Sanctified") {
            corrupted |= l == "Corrupted";
            continue;
        }
        // Variantes de uniques: só as linhas da variante escolhida.
        if let Some(v) = tags.iter().find_map(|t| t.strip_prefix("variant:")) {
            if let Some(sel) = &variant {
                if !v.split(',').any(|x| x.trim() == sel) {
                    continue;
                }
            }
        }
        mod_index += 1;
        let range = tags
            .iter()
            .find_map(|t| t.strip_prefix("range:").and_then(|r| r.parse().ok()))
            .or_else(|| ranges.get(&mod_index).copied())
            .unwrap_or(0.5);
        let text = apply_range(l, range);
        let has = |t: &str| tags.iter().any(|x| x == t);
        let key = if implicit {
            if has("rune") {
                "runeMods"
            } else if has("enchant") {
                "enchantMods"
            } else {
                "implicitMods"
            }
        } else if has("crafted") {
            "craftedMods"
        } else if has("fractured") {
            "fracturedMods"
        } else if has("desecrated") {
            "desecratedMods"
        } else if has("enchant") {
            "enchantMods"
        } else {
            "explicitMods"
        };
        if let Some(c) = re_effect.captures(&text) {
            let v = c[1].parse::<f64>().unwrap_or(0.) / 100.0;
            match &c[2] {
                s if s.eq_ignore_ascii_case("Runes") => rune_effect.rune += v,
                s if s.eq_ignore_ascii_case("Soul Cores") => rune_effect.soul_core += v,
                _ => rune_effect.augment += v,
            }
        }
        if key == "runeMods" {
            // Tratadas depois do loop (regeneradas do Admin, ou este texto).
            rune_texts.push(text);
            continue;
        }
        // Bonded só conta com CanUseBonded — não entra nas defesas locais.
        if !text.starts_with("Bonded:") {
            local.push(text.clone());
        }
        let entry = mods.entry(key).or_insert_with(|| json!([]));
        entry.as_array_mut().unwrap().push(json!({"description": text}));
    }

    // Runas: como o PoB (`UpdateRunes`), regenera as linhas a partir dos dados
    // do Admin (por slot do item), caindo no texto do item se não der.
    let rune_lines = base
        .as_ref()
        .and_then(|b| regen_runes(game_db, game, b, &runes, rune_effect))
        .unwrap_or(rune_texts);
    if !rune_lines.is_empty() {
        let entry = mods.entry("runeMods".to_string()).or_insert_with(|| json!([]));
        for text in &rune_lines {
            entry.as_array_mut().unwrap().push(json!(text));
            // Bonded só conta com CanUseBonded — não entra nas defesas locais.
            if !text.starts_with("Bonded:") {
                local.push(text.clone());
            }
        }
    }

    let (frame, frame_id) = match rarity.as_str() {
        "MAGIC" => (1, "Magic"),
        "RARE" => (2, "Rare"),
        "UNIQUE" => (3, "Unique"),
        "RELIC" => (9, "Unique"),
        _ => (0, "Normal"),
    };
    let quality: f64 = header
        .get("Quality")
        .and_then(|q| q.trim_start_matches('+').trim_end_matches('%').parse().ok())
        .unwrap_or(0.);
    let mut props = vec![];
    if let Some(b) = &base {
        props.push(json!({"name": b.item_type, "type": 109, "values": []}));
    }
    if quality > 0. {
        props.push(json!({"name": "[Quality]", "type": 6, "values": [[format!("+{quality}%"), 1]]}));
    }
    if let Some(b) = &base {
        props.extend(local_properties(b, &local, quality, &header));
    }
    let mut socketed = vec![];
    let mut sockets = vec![];
    for (k, r) in runes.iter().enumerate() {
        socketed.push(json!({"typeLine": r, "baseType": r, "frameTypeId": "Currency", "socket": k}));
        sockets.push(json!({"group": k, "type": "rune"}));
    }
    let mut j = json!({
        "id": id,
        "name": name,
        "typeLine": if name.is_empty() { base_line.clone() } else { base_name.clone() },
        "baseType": base_name,
        "rarity": frame_id,
        "frameType": frame,
        "frameTypeId": frame_id,
        "identified": true,
        "corrupted": corrupted,
        "ilvl": header.get("Item Level").and_then(|v| v.parse::<i64>().ok()).unwrap_or(0),
        "properties": props,
        "socketedItems": socketed,
        "sockets": sockets,
    });
    for (k, v) in mods {
        j[k] = v;
    }
    if let Some(r) = header.get("Radius") {
        j["_radius"] = json!(r);
    }
    if base.is_none() {
        j["_unknownBase"] = json!(true);
    }
    Ok(j)
}

// Propriedades finais do item (CalcItem/Item.lua do PoB): base + mods
// locais × (1 + increased) × (1 + qualidade). Se o texto do PoB já traz os
// valores ("Armour: 952" — builds importadas do jogo), usa-os.
fn local_properties(b: &BaseInfo, mods: &[String], quality: f64, header: &HashMap<String, String>) -> Vec<JsonValue> {
    let num = |re: &str| -> f64 {
        let re = Regex::new(re).unwrap();
        mods.iter()
            .filter_map(|m| re.captures(m))
            .filter_map(|c| c[1].parse::<f64>().ok())
            .sum()
    };
    let hv = |k: &str| header.get(k).and_then(|v| v.trim_end_matches('%').parse::<f64>().ok());
    let mut out = vec![];
    if let Some([ar, ev, es, ward, block]) = b.armour {
        // "increased Armour" cobre também "Armour and Evasion", "Armour,
        // Evasion and Energy Shield"... (cada combinação nomeia o tipo).
        let inc = |word: &str| {
            let re = Regex::new(r"^(\d+)% increased (.+)$").unwrap();
            mods.iter()
                .filter_map(|m| re.captures(m))
                .filter(|c| {
                    let what = c[2].replace(" Rating", "");
                    let parts: Vec<&str> = what.split(", ").flat_map(|p| p.split(" and ")).map(str::trim).collect();
                    parts.contains(&word) && parts.iter().all(|p| matches!(*p, "Armour" | "Evasion" | "Energy Shield" | "Ward"))
                })
                .filter_map(|c| c[1].parse::<f64>().ok())
                .sum::<f64>()
        };
        // Item.lua (PoB2): qualidade multiplica à parte do increased.
        let calc = |base: f64, flat: f64, inc: f64| ((base + flat) * (1. + inc / 100.) * (1. + quality / 100.)).round();
        let armour = hv("Armour").unwrap_or_else(|| calc(ar, num(r"^\+(\d+) to Armour$"), inc("Armour")));
        let evasion = hv("Evasion").or_else(|| hv("Evasion Rating")).unwrap_or_else(|| calc(ev, num(r"^\+(\d+) to Evasion Rating$"), inc("Evasion")));
        let energy = hv("Energy Shield").unwrap_or_else(|| calc(es, num(r"^\+(\d+) to maximum Energy Shield$"), inc("Energy Shield")));
        let ward_v = hv("Ward").unwrap_or_else(|| calc(ward, num(r"^\+(\d+) to Ward$"), inc("Ward")));
        for (v, name, t) in [
            (armour, "[Armour]", 16),
            (evasion, "[Evasion|Evasion Rating]", 17),
            (energy, "[EnergyShield|Energy Shield]", 18),
            (ward_v, "[Ward]", 0),
        ] {
            if v > 0. {
                out.push(json!({"name": name, "type": t, "values": [[format!("{v}"), 1]]}));
            }
        }
        if block > 0. {
            let bl = hv("Block").unwrap_or_else(|| (block + num(r"^\+(\d+)% to Block chance$")) * (1. + num(r"^(\d+)% increased Block chance$") / 100.));
            out.push(json!({"name": "[Block] chance", "type": 15, "values": [[format!("{}%", bl.round()), 1]]}));
        }
    }
    if let Some(w) = b.weapon {
        let added = |t: &str| -> (f64, f64) {
            let re = Regex::new(&format!(r"^Adds (\d+) to (\d+) {t} Damage$")).unwrap();
            mods.iter().filter_map(|m| re.captures(m)).fold((0., 0.), |(a, b), c| {
                (a + c[1].parse::<f64>().unwrap_or(0.), b + c[2].parse::<f64>().unwrap_or(0.))
            })
        };
        let phys_inc = num(r"^(\d+)% increased Physical Damage$");
        let (pa, pb) = added("Physical");
        let pm = (1. + phys_inc / 100.) * (1. + quality / 100.);
        let (pmin, pmax) = (((w[0] + pa) * pm).round(), ((w[1] + pb) * pm).round());
        if pmax > 0. {
            out.push(json!({"name": "[Physical] Damage", "type": 9, "values": [[format!("{pmin}-{pmax}"), 1]]}));
        }
        let mut ele = vec![];
        for (k, t, vt) in [(2, "Fire", 4), (4, "Cold", 5), (6, "Lightning", 6)] {
            let (a, b) = added(t);
            let (mn, mx) = ((w[k] + a).round(), (w[k + 1] + b).round());
            if mx > 0. {
                ele.push(json!([format!("{mn}-{mx}"), vt]));
            }
        }
        if !ele.is_empty() {
            out.push(json!({"name": "[ElementalDamage|Elemental Damage]", "type": 10, "values": ele}));
        }
        let (ca, cb) = added("Chaos");
        if w[9] + cb > 0. {
            out.push(json!({"name": "[Chaos] Damage", "type": 11, "values": [[format!("{}-{}", (w[8] + ca).round(), (w[9] + cb).round()), 7]]}));
        }
        let crit = hv("Critical Hit Chance").unwrap_or_else(|| {
            (w[10] + num(r"^\+([\d.]+)% to Critical Hit Chance$")) * (1. + num(r"^(\d+)% increased Critical Hit Chance$") / 100.)
        });
        if crit > 0. {
            out.push(json!({"name": "[Critical|Critical Hit] Chance", "type": 12, "values": [[format!("{:.2}%", crit), 1]]}));
        }
        if w[11] > 0. {
            let aps = w[11] * (1. + num(r"^(\d+)% increased Attack Speed$") / 100.);
            out.push(json!({"name": "Attacks per Second", "type": 13, "values": [[format!("{:.2}", aps), 1]]}));
        }
        // Item.lua: ReloadTime = base / (1 + (reload speed local + attack speed local) / 100).
        if b.reload > 0. {
            let inc = num(r"^(\d+)% increased Reload Speed$") + num(r"^(\d+)% increased Attack Speed$");
            let rt = b.reload / (1. + inc / 100.);
            out.push(json!({"name": "Reload Time", "values": [[format!("{:.2}", (rt * 100.).round() / 100.), 1]]}));
        }
    }
    let spirit = hv("Spirit").or_else(|| {
        b.spirit.filter(|s| *s > 0.).map(|s| {
            ((s + num(r"^\+(\d+) to Spirit$")) * (1. + num(r"^(\d+)% increased Spirit$") / 100.)).round()
        })
    });
    if let Some(s) = spirit.filter(|s| *s > 0.) {
        out.push(json!({"name": "[Spirit]", "type": 0, "values": [[format!("{s}"), 1]]}));
    }
    if let Some([life, mana, dur, used, max]) = b.flask {
        let amount = 1. + num(r"^(\d+)% increased amount recovered$") / 100.;
        if life > 0. {
            out.push(json!({"name": "Recovers {0} Life over {1} Seconds", "values": [[format!("{}", (life * amount).round()), 1], [format!("{:.2}", dur), 0]]}));
        }
        if mana > 0. {
            out.push(json!({"name": "Recovers {0} Mana over {1} Seconds", "values": [[format!("{}", (mana * amount).round()), 1], [format!("{:.2}", dur), 0]]}));
        }
        if life + mana == 0. && dur > 0. {
            out.push(json!({"name": "Lasts {0} Seconds", "values": [[format!("{:.2}", dur), 0]]}));
        }
        if max > 0. {
            let m = (max * (1. + num(r"^(\d+)% increased Charges$") / 100.)).round();
            out.push(json!({"name": "Consumes {0} of {1} Charges on use", "values": [[format!("{used}"), 0], [format!("{m}"), 1]]}));
        }
    }
    let _ = &b.name;
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges_and_slots() {
        assert_eq!(apply_range("+(10-20) to Strength", 0.5), "+15 to Strength");
        assert_eq!(apply_range("(1.5-2.5)% to X", 0.5), "2% to X");
        assert_eq!(inventory_slot("Weapon 1 Swap"), Some(("Weapon2", 0)));
        assert_eq!(inventory_slot("Charm 1"), Some(("Flask", 2)));
        assert_eq!(inventory_slot("Flask 2"), Some(("Flask", 1)));
        assert_eq!(radius_of("Medium"), Some((0., 1150.)));
    }

    // POB_CODE=<ficheiro com o código> POB_DB=<BD tipo Admin> cargo test pob_import -- --ignored --nocapture
    #[test]
    #[ignore]
    fn converts_real_code() {
        let code = std::fs::read_to_string(std::env::var("POB_CODE").unwrap()).unwrap();
        let db = Connection::open(std::env::var("POB_DB").unwrap()).unwrap();
        let xml = decode(&code).unwrap();
        let b = convert(&xml, &db, "Teste").unwrap();
        println!("game {} class {} level {}", b.game, b.data["class"], b.data["level"]);
        for it in b.data["equipment"].as_array().unwrap() {
            println!("{} {} | {} | props {}", it["inventoryId"], it["x"], it["baseType"], it["properties"]);
        }
        println!("jewels {} jewel_data {}", b.data["jewels"].as_array().unwrap().len(), b.data["passives"]["jewel_data"]);
        println!("skills {}", b.data["skills"].as_array().unwrap().len());
        println!("config {:?}", b.config);
        println!("notes {:?}", b.notes);
    }
}
