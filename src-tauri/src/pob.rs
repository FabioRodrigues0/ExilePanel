//! Motor Lua do PoB2 embutido — wrapper Tauri sobre `core::pob`.

use std::path::PathBuf;
use pob_engine::{EngineConfig, EngineHandle, EnginePool};
use serde_json::{json, Value};
use tauri::{AppHandle, Manager, State};

#[allow(unused_imports)]
pub use core::pob::{
    call, deltas_between, deltas_from, deltas_support, flatten_mods, item_contrib_lua,
    node_power_lua, pob_slot, round1, scatter_nodes, support_contrib_lua, MOD_FIELDS,
    PobEngine, POWER_STATS,
};

/// Raiz da árvore PoB2 preparada (ver tools/build_pob_tree.sh). Override por
/// env `POB2_ROOT`; senão resource dir do bundle; senão o resources/ do crate
/// (dev nesta máquina).
fn pob_root(app: &AppHandle) -> PathBuf {
    if let Ok(p) = std::env::var("POB2_ROOT") {
        return PathBuf::from(p);
    }
    if let Ok(dir) = app.path().resource_dir() {
        for cand in [dir.join("pob2"), dir.join("resources/pob2")] {
            if cand.join("Launch.lua").is_file() {
                return cand;
            }
        }
    }
    PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/resources/pob2"))
}

fn user_dir(app: &AppHandle) -> PathBuf {
    app.path()
        .app_data_dir()
        .unwrap_or_else(|_| std::env::temp_dir())
        .join("pob-engine")
}

fn engine_config(app: &AppHandle) -> EngineConfig {
    let ud = user_dir(app);
    std::fs::create_dir_all(&ud).ok();
    EngineConfig {
        pob_root: pob_root(app),
        user_dir: ud.clone(),
        cache_dir: Some(ud.join("luacache")),
    }
}

/// Garante o motor arrancado (spawn não-bloqueante; o 1º `call` espera o boot).
/// Devolve o handle já dentro do lock do estado.
fn with_engine<T>(
    app: &AppHandle,
    state: &PobEngine,
    f: impl FnOnce(&EngineHandle) -> Result<T, String>,
) -> Result<T, String> {
    let mut guard = state.engine.lock().unwrap();
    if guard.is_none() {
        *guard = Some(EngineHandle::spawn_with_idle_work(engine_config(app)));
    }
    f(guard.as_ref().unwrap())
}

/// Garante motor + pool arrancados (tamanho = cores − 2, mín. 2). Para
/// node-power/gem scan paralelo. `f` recebe o motor principal + o pool.
fn with_pool<T>(
    app: &AppHandle,
    state: &PobEngine,
    f: impl FnOnce(&EngineHandle, &EnginePool) -> Result<T, String>,
) -> Result<T, String> {
    let size = std::thread::available_parallelism().map(|n| n.get().saturating_sub(2)).unwrap_or(2).max(2);
    let mut eguard = state.engine.lock().unwrap();
    if eguard.is_none() {
        *eguard = Some(EngineHandle::spawn_with_idle_work(engine_config(app)));
    }
    let mut pguard = state.pool.lock().unwrap();
    if pguard.is_none() {
        let pool = EnginePool::new(engine_config(app), size);
        pool.warm();
        *pguard = Some(pool);
    }
    f(eguard.as_ref().unwrap(), pguard.as_ref().unwrap())
}

/// Carrega a build da personagem (XML do `pobCode` guardado = tree+config+skill
/// do user, parity exata) UMA vez; reusa enquanto a personagem não muda. Tem de
/// ser chamado com o lock do motor já tratado por `with_engine`.
fn ensure_build(app: &AppHandle, engine: &EngineHandle, state: &PobEngine, game: &str, name: &str) -> Result<(), String> {
    {
        let loaded = state.loaded.lock().unwrap();
        if loaded.as_ref().map(|(g, n)| g == game && n == name).unwrap_or(false) {
            return Ok(());
        }
    }
    let xml: String = crate::db::with_read(app, |conn| {
        conn.query_row(
            "SELECT json_extract(data, '$.pobCode') FROM characters WHERE game = ?1 AND name = ?2",
            (game, name),
            |r| r.get::<_, Option<String>>(0),
        )
        .map_err(|e| format!("personagem '{name}' ({game}): {e}"))?
        .ok_or_else(|| format!("personagem '{name}' sem pobCode (XML PoB)"))
    })?;
    call(engine, "load_build_xml", json!({ "xml": xml, "name": name }))?;
    apply_app_config(app, engine, game, name);
    *state.loaded.lock().unwrap() = Some((game.to_string(), name.to_string()));
    Ok(())
}

/// Aplica a NOSSA `character_config` (o que o user editou na app) por cima da
/// config do pobCode no motor — senão o motor usava só a config do pobCode e as
/// mudanças do user (ex. Rage, condições) não se refletiam na contribuição.
/// Melhor-esforço: se falhar, a build fica com a config do pobCode.
fn apply_app_config(app: &AppHandle, engine: &EngineHandle, game: &str, name: &str) {
    let input: Option<String> = crate::db::with_read(app, |conn| {
        Ok(conn
            .query_row(
                "SELECT input FROM character_config WHERE game = ?1 AND character = ?2",
                (game, name),
                |r| r.get::<_, String>(0),
            )
            .ok())
    })
    .unwrap_or(None);
    let Some(input) = input else { return };
    if input.contains("]==]") {
        return;
    }
    let lua = format!(
        r#"
local build = main.modes["BUILD"]
local ct = build.configTab
local store = ct.configSets[ct.activeConfigSetId].input
local cfg = require("dkjson").decode([==[{input}]==])
if type(cfg) == "table" then
  for k, v in pairs(cfg) do store[k] = v end
  ct:BuildModList()
  ct.modFlag = true
end
return true
"#
    );
    if let Err(e) = engine.eval(&lua) {
        log::warn!("[pob-engine] aplicar config falhou: {e}");
    }
}

/// Força recarregar a build no próximo pedido (a personagem mudou de tree/itens).
pub fn invalidate_loaded(app: &AppHandle) {
    if let Some(state) = app.try_state::<PobEngine>() {
        *state.loaded.lock().unwrap() = None;
    }
}

/// Arranca o motor em background (chamar no setup) para aquecer enquanto o user
/// navega — o primeiro cálculo não paga os ~2s de boot.
pub fn warm(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        let state = app.state::<PobEngine>();
        let _ = with_engine(&app, &state, |e| {
            e.wait_ready().map_err(|e| e.to_string())?;
            Ok(())
        });
        log::info!("[pob-engine] aquecido");
    });
}

/// Estado do motor (version + se há build carregada). Arranca-o se preciso.
#[tauri::command(async)]
pub fn pob_status(app: AppHandle, state: State<PobEngine>) -> Result<Value, String> {
    with_engine(&app, &state, |e| {
        let ping = call(e, "ping", Value::Null)?;
        let version = call(e, "version", Value::Null)?;
        Ok(json!({ "ping": ping, "version": version, "status": format!("{:?}", e.status().state) }))
    })
}

/// Carrega uma build a partir de XML do PoB (ex.: o `pobCode` guardado, que é
/// XML cru) — traz config + skill principal do user, parity ao número.
#[tauri::command(async)]
pub fn pob_load_build_xml(
    app: AppHandle,
    state: State<PobEngine>,
    xml: String,
    name: Option<String>,
) -> Result<Value, String> {
    with_engine(&app, &state, |e| {
        call(e, "load_build_xml", json!({ "xml": xml, "name": name }))
    })
}

/// Carrega uma personagem guardada (GGG JSON cru de `characters.data`),
/// normalizando os mods objeto→string. `game` omisso = o jogo ativo.
#[tauri::command(async)]
pub fn pob_load_character(
    app: AppHandle,
    state: State<PobEngine>,
    name: String,
    game: Option<String>,
) -> Result<Value, String> {
    let game = game.unwrap_or_else(|| {
        app.state::<crate::price_check::PriceCheckState>()
            .game
            .lock()
            .unwrap()
            .clone()
    });
    let mut data: Value = crate::db::with_read(&app, |conn| {
        conn.query_row(
            "SELECT data FROM characters WHERE game = ?1 AND name = ?2",
            (&game, &name),
            |r| r.get::<_, String>(0),
        )
        .map_err(|e| format!("personagem '{name}' ({game}): {e}"))
        .and_then(|s| serde_json::from_str(&s).map_err(|e| e.to_string()))
    })?;
    flatten_mods(&mut data);
    let data_str = serde_json::to_string(&data).map_err(|e| e.to_string())?;
    with_engine(&app, &state, |e| {
        call(e, "import_character", json!({ "data": data_str, "name": name }))
    })
}

/// Stats da build carregada. `fields` = nomes PoB (CombinedDPS, Life, …);
/// vazio devolve a lista curada do bridge.
#[tauri::command(async)]
pub fn pob_stats(
    app: AppHandle,
    state: State<PobEngine>,
    fields: Option<Vec<String>>,
) -> Result<Value, String> {
    let params = match fields {
        Some(f) => json!({ "fields": f }),
        None => Value::Null,
    };
    with_engine(&app, &state, |e| call(e, "get_stats", params))
}

/// Node power da árvore inteira (sequencial). `stat` = power stat (CombinedDPS,
/// Life…); `max_depth` limita a distância. NOTA: a árvore toda é cara (~dezenas
/// de s em debug) — usar pool/por-nó no uso real; isto é p/ validação.
#[tauri::command(async)]
pub fn pob_tree_power(
    app: AppHandle,
    state: State<PobEngine>,
    stat: Option<String>,
    max_depth: Option<f64>,
) -> Result<Value, String> {
    with_engine(&app, &state, |e| {
        call(e, "tree_power", json!({ "stat": stat, "maxDepth": max_depth }))
    })
}

/// Node power via o motor PoB (override `getMiscCalculator`, exato+incremental).
/// Mesma assinatura/retorno que `gamedata::node_power` (`Vec<StatDelta>`), pra o
/// frontend trocar sem mudar nada. `skill_*` ainda ignorado (usa a main skill da
/// build); `weapon_set` idem (a build do pobCode traz o set do user).
#[tauri::command(async)]
pub fn pob_node_power(
    app: AppHandle,
    state: State<PobEngine>,
    name: String,
    add: Vec<i64>,
    remove: Vec<i64>,
    skill_group: Option<i64>,
    skill_name: Option<String>,
    skill_part: Option<String>,
    weapon_set: Option<i64>,
) -> Result<Vec<crate::calc::StatDelta>, String> {
    let _ = (&skill_group, &skill_name, &skill_part, &weapon_set);
    if add.is_empty() && remove.is_empty() {
        return Ok(vec![]);
    }
    let game = app
        .state::<crate::price_check::PriceCheckState>()
        .game
        .lock()
        .unwrap()
        .clone();
    with_engine(&app, &state, |e| {
        ensure_build(&app, e, &state, &game, &name)?;
        let out = e
            .eval(&node_power_lua(&add, &remove))
            .map_err(|err| format!("pob node_power: {err}"))?;
        Ok(deltas_from(&out))
    })
}

/// Contribuição duma fonte via motor PoB. Mesma shape (`Vec<StatDelta>`) e
/// semântica que `gamedata::source_contribution`, p/ o frontend trocar com
/// fallback. Suporta owner_type "item" (precisa `slot` = GGG inventoryId) e
/// "support" (precisa `support_name`, opcional `skill_group`). Outros tipos
/// (rune/radius/node) → Err (o frontend cai no antigo).
#[tauri::command(async)]
pub fn pob_source_contribution(
    app: AppHandle,
    state: State<PobEngine>,
    name: String,
    owner_type: String,
    owner_id: Option<String>,
    slot: Option<String>,
    slot_x: Option<i64>,
    skill_group: Option<i64>,
    support_name: Option<String>,
    gain: Option<bool>,
    weapon_set: Option<i64>,
) -> Result<Vec<crate::calc::StatDelta>, String> {
    let _ = (owner_id, weapon_set);
    let game = app.state::<crate::price_check::PriceCheckState>().game.lock().unwrap().clone();
    match owner_type.as_str() {
        "item" => {
            let inv = slot.ok_or("item sem slot")?;
            let pslot = pob_slot(&inv, slot_x).ok_or_else(|| format!("slot {inv} não mapeado no PoB"))?;
            with_engine(&app, &state, |e| {
                ensure_build(&app, e, &state, &game, &name)?;
                let out = e.eval(&item_contrib_lua(&pslot)).map_err(|err| format!("pob item contrib: {err}"))?;
                Ok(deltas_from(&out))
            })
        }
        "support" => {
            let sname = support_name.ok_or("support sem support_name")?;
            with_engine(&app, &state, |e| {
                ensure_build(&app, e, &state, &game, &name)?;
                let out = e.eval(&support_contrib_lua(skill_group, &sname)).map_err(|err| format!("pob support contrib: {err}"))?;
                if let Some(err) = out.get("err").and_then(Value::as_str) {
                    return Err(err.to_string());
                }
                Ok(deltas_support(&out["on"], &out["off"], gain.unwrap_or(false)))
            })
        }
        other => Err(format!("owner_type '{other}' não suportado pelo motor PoB (usar fallback)")),
    }
}

/// Lock só do pool (sem o motor principal) — p/ o scan não bloquear os hovers
/// single (`pob_node_power`, que usa o motor principal).
fn with_pool_only<T>(
    app: &AppHandle,
    state: &PobEngine,
    f: impl FnOnce(&EnginePool) -> Result<T, String>,
) -> Result<T, String> {
    let size = std::thread::available_parallelism().map(|n| n.get().saturating_sub(2)).unwrap_or(2).max(2);
    let mut pguard = state.pool.lock().unwrap();
    if pguard.is_none() {
        let pool = EnginePool::new(engine_config(app), size);
        pool.warm();
        *pguard = Some(pool);
    }
    f(pguard.as_ref().unwrap())
}

/// Node power de VÁRIOS nós em paralelo (pool). `remove=true` p/ nós alocados
/// (removeNodes); senão addNodes. Devolve (node_id, deltas) por nó.
#[tauri::command(async)]
pub fn pob_node_power_batch(
    app: AppHandle,
    state: State<PobEngine>,
    name: String,
    nodes: Vec<i64>,
    remove: Option<bool>,
) -> Result<Vec<(i64, Vec<crate::calc::StatDelta>)>, String> {
    if nodes.is_empty() {
        return Ok(vec![]);
    }
    let game = app.state::<crate::price_check::PriceCheckState>().game.lock().unwrap().clone();
    let removing = remove.unwrap_or(false);
    with_pool(&app, &state, |engine, pool| {
        ensure_build(&app, engine, &state, &game, &name)?;
        pob_engine::pool::sync_from(engine, pool).map_err(|e| format!("pool sync: {e}"))?;
        scatter_nodes(pool, &nodes, removing)
    })
}

/// Scan de toda a árvore (como `gamedata::node_power_scan`, mas via motor PoB +
/// pool). `add` = nós não-alocados (addNodes), `remove` = alocados (removeNodes).
/// Emite o MESMO evento `node-power-scan` (shape `ScanBatch`) por lotes; o
/// `node_power_scan_cancel` existente cancela (partilha o `SCAN_GEN`). Devolve o
/// id do scan. Não bloqueia os hovers single (usa o pool, não o motor principal).
#[tauri::command(async)]
pub fn pob_node_power_scan(
    app: AppHandle,
    state: State<PobEngine>,
    name: String,
    add: Vec<i64>,
    remove: Vec<i64>,
    weapon_set: Option<i64>,
) -> Result<u64, String> {
    use std::sync::atomic::Ordering;
    let _ = weapon_set;
    let scan = crate::gamedata::SCAN_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    let game = app.state::<crate::price_check::PriceCheckState>().game.lock().unwrap().clone();
    let xml = with_engine(&app, &state, |e| {
        ensure_build(&app, e, &state, &game, &name)?;
        let r = call(e, "save_build_xml", Value::Null)?;
        r.get("xml").and_then(Value::as_str).map(str::to_string).ok_or_else(|| "save_build_xml sem xml".to_string())
    })?;
    let app2 = app.clone();
    std::thread::Builder::new()
        .name("pob-node-power-scan".into())
        .spawn(move || {
            use tauri::Emitter;
            let state = app2.state::<PobEngine>();
            let live = || crate::gamedata::SCAN_GEN.load(Ordering::SeqCst) == scan;
            let total = add.len() + remove.len();
            let done = std::sync::atomic::AtomicUsize::new(0);
            let res = with_pool_only(&app2, &state, |pool| {
                pool.sync(&xml).map_err(|e| format!("pool sync: {e}"))?;
                let batch = (pool.size() * 16).max(32);
                for (nodes, removing) in [(&add, false), (&remove, true)] {
                    for pass in nodes.chunks(batch) {
                        if !live() {
                            return Ok(());
                        }
                        let rows = scatter_nodes(pool, pass, removing)?;
                        let results: Vec<(Vec<i64>, Vec<crate::calc::StatDelta>)> =
                            rows.into_iter().map(|(id, d)| (vec![id], d)).collect();
                        done.fetch_add(pass.len(), Ordering::SeqCst);
                        if live() {
                            let _ = app2.emit(crate::gamedata::NODE_POWER_EVENT, crate::gamedata::ScanBatch {
                                scan, results, done: done.load(Ordering::SeqCst), total, finished: false,
                            });
                        }
                    }
                }
                if live() {
                    let _ = app2.emit(crate::gamedata::NODE_POWER_EVENT, crate::gamedata::ScanBatch {
                        scan, results: vec![], done: total, total, finished: true,
                    });
                }
                Ok(())
            });
            if let Err(e) = res {
                let _ = crate::logs::log_client_error(app2.clone(), "pob_node_power_scan".into(), e);
            }
        })
        .map_err(|e| e.to_string())?;
    Ok(scan)
}
