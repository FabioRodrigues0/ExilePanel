// Dados de jogo (passive tree, e depois gems/items/mods pro Calculator).
//
// **Fontes, por ordem (decisão do user 2026-10-18):**
//   1. BD do ExilePanelAdmin — a fonte principal. Hoje é o ficheiro local do
//      Admin (`<data_dir>/com.exilepanel.admin/exilepanel-admin.db`, aberto
//      só-leitura); no futuro fica online.
//   2. Pacote exportado (`resources/gamedata.db`, embutido no build) — só
//      quando não há ligação à BD do Admin. Pode estar desatualizado (o
//      export só se faz em algumas versões), por isso a resposta diz de que
//      fonte veio e a UI avisa.
// As duas têm o mesmo formato (o pacote é cópia `VACUUM INTO` da BD do
// Admin, ver ExilePanelAdmin/src-tauri/src/game_pack.rs); `pack_info.format`
// tem de bater com `PACK_FORMAT`.
//
// A arte da árvore (`tree_sprites`) é servida pelo protocolo `gamedata://`
// (ver `serve`), pra o canvas carregar imagens por URL sem passar MBs de
// base64 pelo IPC.
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use serde::Serialize;
use serde_json::Value as JsonValue;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
use tauri::{AppHandle, Manager};

const PACK_FORMAT: i64 = 2;
const PACK_FILE: &str = "resources/gamedata.db";

#[derive(Clone, Copy, PartialEq, Debug, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Admin,
    Pack,
}

impl Source {
    fn parse(s: &str) -> Option<Source> {
        match s {
            "admin" => Some(Source::Admin),
            "pack" => Some(Source::Pack),
            _ => None,
        }
    }
}

// As ligações à BD de jogo são agora por thread (`GAME_CONN`), sem Mutex —
// mantido como state registado (lib.rs) p/ não mudar o setup.
#[derive(Default)]
pub struct GameDataState {}

thread_local! {
    // Uma ligação só-leitura por thread e por fonte. Antes: UMA ligação atrás
    // de um Mutex, presa durante cálculos inteiros → tudo serializado e a
    // navegação (árvore/gems/ícones vêm daqui) à espera (samply 2026-11-10).
    static ADMIN_CONN: std::cell::RefCell<Option<Connection>> = const { std::cell::RefCell::new(None) };
    static PACK_CONN: std::cell::RefCell<Option<Connection>> = const { std::cell::RefCell::new(None) };
}

fn admin_path(app: &AppHandle) -> Option<PathBuf> {
    let p = app
        .path()
        .data_dir()
        .ok()?
        .join("com.exilepanel.admin/exilepanel-admin.db");
    p.exists().then_some(p)
}

fn pack_path(app: &AppHandle) -> Option<PathBuf> {
    let bundled = app
        .path()
        .resolve(PACK_FILE, tauri::path::BaseDirectory::Resource)
        .ok();
    if let Some(p) = bundled.filter(|p| p.exists()) {
        return Some(p);
    }
    // `cargo tauri dev`: o ficheiro no próprio repo.
    let dev = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(PACK_FILE);
    dev.exists().then_some(dev)
}

fn open(path: Option<PathBuf>, what: &str) -> Result<Connection, String> {
    let path = path.ok_or_else(|| format!("{what} não encontrada"))?;
    let conn = Connection::open_with_flags(
        &path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|e| format!("não consegui abrir {}: {e}", path.display()))?;
    // O Admin pode estar a escrever (import) ao mesmo tempo.
    conn.busy_timeout(std::time::Duration::from_secs(5))
        .map_err(|e| e.to_string())?;
    check_format(&conn).map_err(|e| format!("{what}: {e}"))?;
    Ok(conn)
}

fn check_format(conn: &Connection) -> Result<(), String> {
    let format: i64 = conn
        .query_row(
            "SELECT CAST(value AS INTEGER) FROM pack_info WHERE key = 'format'",
            [],
            |r| r.get(0),
        )
        .map_err(|e| format!("formato desconhecido ({e})"))?;
    if format != PACK_FORMAT {
        return Err(format!(
            "formato {format}, esta versão do ExilePanel lê o {PACK_FORMAT}"
        ));
    }
    Ok(())
}

// Cache do cálculo BASE (sem override) por (jogo, personagem, weapon_set) —
// a contribuição/node-power recalcula base + with em cada hover; o base é
// sempre o mesmo, por isso guarda-se (um calc em vez de dois por hover).
// Limpo quando a Configuração muda (set_character_config).
#[derive(Default)]
pub struct BaseCache(pub Mutex<std::collections::HashMap<(String, String, i64), std::sync::Arc<crate::calc::CalcResult>>>);

fn base_calc(
    app: &AppHandle,
    conn: &Connection,
    game_db: &Connection,
    game: &str,
    name: &str,
    ws: i64,
) -> Result<std::sync::Arc<crate::calc::CalcResult>, String> {
    let key = (game.to_string(), name.to_string(), ws);
    if let Some(b) = app.state::<BaseCache>().0.lock().unwrap().get(&key) {
        return Ok(b.clone());
    }
    let b = std::sync::Arc::new(crate::calc::calculate(conn, game_db, game, name, ws)?);
    app.state::<BaseCache>().0.lock().unwrap().insert(key, b.clone());
    Ok(b)
}

fn with_source<T>(
    app: &AppHandle,
    source: Source,
    f: impl FnOnce(&Connection) -> Result<T, String>,
) -> Result<T, String> {
    let (tl, what) = match source {
        Source::Admin => (&ADMIN_CONN, "BD do ExilePanelAdmin"),
        Source::Pack => (&PACK_CONN, "pacote de dados offline"),
    };
    tl.with(|cell| {
        let mut slot = cell.borrow_mut();
        if slot.is_none() {
            let path = match source {
                Source::Admin => admin_path(app),
                Source::Pack => pack_path(app),
            };
            let conn = open(path, what)?;
            conn.set_prepared_statement_cache_capacity(256);
            *slot = Some(conn);
        }
        // Uma transação de leitura por comando: um lock/`access()` em vez de
        // um por query (~10 s de syscalls no samply).
        crate::db::in_read_txn(slot.as_ref().unwrap(), f)
    })
}

// Admin primeiro; pacote só se o Admin falhar (sem BD, formato errado, ou
// sem os dados pedidos). Devolve também a fonte usada e, se caiu no
// pacote, porque é que o Admin falhou.
fn with_fallback<T>(
    app: &AppHandle,
    f: impl Fn(&Connection) -> Result<T, String>,
) -> Result<(T, Source, Option<String>), String> {
    match with_source(app, Source::Admin, &f) {
        Ok(v) => Ok((v, Source::Admin, None)),
        Err(admin_err) => match with_source(app, Source::Pack, &f) {
            Ok(v) => Ok((v, Source::Pack, Some(admin_err))),
            Err(pack_err) => Err(format!(
                "sem dados de jogo — BD do Admin: {admin_err}; pacote offline: {pack_err}"
            )),
        },
    }
}

#[derive(Serialize)]
pub struct TreeNode {
    pub id: i64,
    pub name: String,
    #[serde(rename = "type")]
    pub node_type: String,
    pub asc: Option<String>,
    pub x: f64,
    pub y: f64,
    pub stats: JsonValue,
    // Masteries (PoE1) / opções (PoE2): `[{kind, id, name, stats}]`.
    pub choices: JsonValue,
    pub class_start: JsonValue,
    pub icon: Option<String>,
    // Arte específica do node (do `extra` da árvore): `inactiveIcon`/
    // `activeIcon` das masteries PoE1, `nodeOverlay` {alloc,unalloc} das
    // ascendancies PoE2.
    pub art: JsonValue,
}

#[derive(Serialize)]
pub struct TreeEdge {
    pub a: i64,
    pub b: i64,
    // [cx, cy, r, a1, a2] ou null = linha reta.
    pub arc: Option<[f64; 5]>,
}

#[derive(Serialize)]
pub struct TreeAscendancy {
    pub id: String,
    pub name: String,
    pub class_name: Option<String>,
}

#[derive(Serialize)]
pub struct TreeBackground {
    pub image: String,
    pub asc: Option<String>,
    pub x: f64,
    pub y: f64,
    pub half: bool,
    pub w: Option<f64>,
    pub h: Option<f64>,
}

#[derive(Serialize)]
pub struct PassiveTree {
    pub version: String,
    pub display: Option<String>,
    pub nodes: Vec<TreeNode>,
    pub edges: Vec<TreeEdge>,
    pub ascendancies: Vec<TreeAscendancy>,
    pub backgrounds: Vec<TreeBackground>,
    // `constants` da árvore (orbitRadii, skillsPerOrbit, orbitAnglesByOrbit
    // no PoE2) — o frontend posiciona os nodes dos cluster jewels da
    // personagem (`jewel_data`, não estão nos dados) com a mesma matemática.
    pub constants: JsonValue,
    // `jewelSlots` da árvore: `jewel_data[x]` / `jewels[].x` da personagem
    // é o índice nesta lista -> node do socket (pra desenhar o raio).
    pub jewel_slots: JsonValue,
    // Versão onde está a arte (variantes tipo `_ruthless` usam a da base).
    pub art_version: String,
    // Tamanho original (px) de cada sprite: `{key: [w, h]}` — o desenho
    // usa-o pra escala e pra saber que imagens existem.
    pub sprite_sizes: JsonValue,
    pub source: Source,
    // Porque é que não veio da BD do Admin (só quando `source = pack`).
    pub fallback_reason: Option<String>,
}

// BD de jogo (Admin → pacote) pra quem está fora deste módulo (ex. import
// de builds do PoB).
pub fn with_game_db<T>(app: &AppHandle, f: impl Fn(&Connection) -> Result<T, String>) -> Result<T, String> {
    with_fallback(app, f).map(|(v, _, _)| v)
}

// Versão atual do jogo; `ruthless` (PoE1) escolhe a variante `_ruthless`.
pub fn pick_version(
    conn: &Connection,
    game: &str,
    ruthless: bool,
) -> Result<(String, Option<String>), String> {
    let mut stmt = conn
        .prepare("SELECT tree_version, display FROM passive_tree_versions WHERE game = ?1 ORDER BY is_latest DESC, tree_version DESC")
        .map_err(|e| e.to_string())?;
    let versions: Vec<(String, Option<String>)> = stmt
        .query_map([game], |r| Ok((r.get(0)?, r.get(1)?)))
        .map_err(|e| e.to_string())?
        .collect::<Result<_, _>>()
        .map_err(|e| e.to_string())?;
    let wanted = |v: &str| v.ends_with("_ruthless") == ruthless && !v.contains("alternate");
    versions
        .iter()
        .find(|(v, _)| wanted(v))
        .or_else(|| versions.first())
        .cloned()
        .ok_or_else(|| format!("passive tree de {game} não importada"))
}

// "3_29_ruthless" -> "3_29" (só os números).
fn base_version(version: &str) -> String {
    version
        .split('_')
        .take_while(|p| p.parse::<u32>().is_ok())
        .collect::<Vec<_>>()
        .join("_")
}

pub fn load_tree(
    conn: &Connection,
    game: &str,
    ruthless: bool,
) -> Result<(String, Option<String>, PassiveTree), String> {
    let (version, display) = pick_version(conn, game, ruthless)?;
    let json = |s: Option<String>| {
        s.and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or(JsonValue::Null)
    };

    let mut stmt = conn
        .prepare(
            r#"
            SELECT n.node_id, n.name, n.node_type, n.ascendancy_name, l.x, l.y,
                   (SELECT json_group_array(text) FROM
                        (SELECT text FROM passive_node_stats WHERE node_ref = n.id ORDER BY line_index)),
                   (SELECT json_group_array(json_object('kind', kind, 'id', choice_id, 'name', name, 'stats', json(stats)))
                    FROM (SELECT * FROM passive_node_choices WHERE node_ref = n.id ORDER BY choice_index)),
                   n.class_start, n.icon,
                   json_object('inactiveIcon', json_extract(n.extra, '$.inactiveIcon'),
                               'activeIcon', json_extract(n.extra, '$.activeIcon'),
                               'overlay', json_extract(n.extra, '$.nodeOverlay'))
            FROM passive_nodes n
            JOIN tree_layout_nodes l ON l.game = n.game AND l.tree_version = n.tree_version AND l.node_id = n.node_id
            WHERE n.game = ?1 AND n.tree_version = ?2
            "#,
        )
        .map_err(|e| e.to_string())?;
    let nodes = stmt
        .query_map((game, &version), |r| {
            Ok(TreeNode {
                id: r.get(0)?,
                name: r.get(1)?,
                node_type: r.get(2)?,
                asc: r.get(3)?,
                x: r.get(4)?,
                y: r.get(5)?,
                stats: json(r.get(6)?),
                choices: json(r.get(7)?),
                class_start: json(r.get(8)?),
                icon: r.get(9)?,
                art: json(r.get(10)?),
            })
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    if nodes.is_empty() {
        return Err(format!(
            "passive tree de {game} sem desenho (reimporta-a no Admin)"
        ));
    }

    let mut stmt = conn
        .prepare("SELECT from_node, to_node, arc_cx, arc_cy, arc_r, arc_a1, arc_a2 FROM tree_layout_edges WHERE game = ?1 AND tree_version = ?2")
        .map_err(|e| e.to_string())?;
    let edges = stmt
        .query_map((game, &version), |r| {
            let arc: Option<f64> = r.get(4)?;
            Ok(TreeEdge {
                a: r.get(0)?,
                b: r.get(1)?,
                arc: match arc {
                    Some(radius) => Some([r.get(2)?, r.get(3)?, radius, r.get(5)?, r.get(6)?]),
                    None => None,
                },
            })
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;

    let mut stmt = conn
        .prepare("SELECT ascendancy_id, name, class_name FROM passive_ascendancies WHERE game = ?1 AND tree_version = ?2")
        .map_err(|e| e.to_string())?;
    let ascendancies = stmt
        .query_map((game, &version), |r| {
            Ok(TreeAscendancy {
                id: r.get(0)?,
                name: r.get(1)?,
                class_name: r.get(2)?,
            })
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;

    let mut stmt = conn
        .prepare("SELECT image, ascendancy, x, y, half, w, h FROM tree_layout_backgrounds WHERE game = ?1 AND tree_version = ?2")
        .map_err(|e| e.to_string())?;
    let backgrounds = stmt
        .query_map((game, &version), |r| {
            Ok(TreeBackground {
                image: r.get(0)?,
                asc: r.get(1)?,
                x: r.get(2)?,
                y: r.get(3)?,
                half: r.get::<_, i64>(4)? != 0,
                w: r.get(5)?,
                h: r.get(6)?,
            })
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;

    let (constants, jewel_slots): (Option<String>, Option<String>) = conn
        .query_row(
            "SELECT constants, jewel_slots FROM passive_tree_versions WHERE game = ?1 AND tree_version = ?2",
            (game, &version),
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(|e| e.to_string())?;

    let art_version = base_version(&version);
    let mut stmt = conn
        .prepare("SELECT key, w, h FROM tree_sprites WHERE game = ?1 AND tree_version = ?2")
        .map_err(|e| e.to_string())?;
    let mut sizes = serde_json::Map::new();
    for row in stmt
        .query_map((game, &art_version), |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, i64>(2)?,
            ))
        })
        .map_err(|e| e.to_string())?
    {
        let (k, w, h) = row.map_err(|e| e.to_string())?;
        sizes.insert(k, serde_json::json!([w, h]));
    }

    let tree = PassiveTree {
        version: version.clone(),
        display: display.clone(),
        nodes,
        edges,
        ascendancies,
        backgrounds,
        constants: json(constants),
        jewel_slots: json(jewel_slots),
        art_version,
        sprite_sizes: JsonValue::Object(sizes),
        source: Source::Admin,
        fallback_reason: None,
    };
    Ok((version, display, tree))
}

// async: corre fora da thread principal (senão congela a janela).
#[tauri::command(async)]
pub fn get_passive_tree(
    app: AppHandle,
    game: String,
    ruthless: Option<bool>,
) -> Result<PassiveTree, String> {
    let ruthless = ruthless.unwrap_or(false);
    let ((_, _, mut tree), source, reason) =
        with_fallback(&app, |conn| load_tree(conn, &game, ruthless))?;
    tree.source = source;
    tree.fallback_reason = reason;
    Ok(tree)
}

// Tooltip de uma gem (props tipo PoB + linhas descritivas azuis) p/ a tab
// Personagens, que só tem a gem crua (no PoE2 sem os mods/números da skill).
// Lê da BD, sem cálculo. Admin primeiro, pacote offline em fallback.
#[tauri::command(async)]
pub fn get_gem_lines(
    app: AppHandle,
    game: String,
    name: String,
    level: Option<i64>,
) -> Result<crate::calc::GemTip, String> {
    let level = level.unwrap_or(1);
    let (tip, _, _) = with_fallback(&app, |conn| Ok(crate::calc::gem_tip_for(conn, &game, &name, level)))?;
    Ok(tip)
}

// Protocolo `gamedata://localhost/sprite/<fonte>/<jogo>/<versão>/<chave>`
// (no Windows `http://gamedata.localhost/...`) -> bytes da imagem.
pub fn serve(app: &AppHandle, path: &str) -> Result<(Vec<u8>, &'static str), String> {
    // `item-art/<jogo>/<base>`: arte da base (items e gems) tirada dos
    // ficheiros do jogo pelo Admin (`item_art.rs`). Admin, senão pacote.
    if let Some(rest) = path.trim_start_matches('/').strip_prefix("item-art/") {
        let (game, base) = rest.split_once('/').ok_or("pedido inválido")?;
        let base = urlencoding::decode(base).map_err(|e| e.to_string())?.into_owned();
        let (png, _, _) = with_fallback(app, |conn| {
            conn.query_row(
                "SELECT f.png FROM item_art a JOIN item_art_files f ON f.game = a.game AND f.dds_path = a.dds_path WHERE a.game = ?1 AND a.base_name = ?2",
                (game, &base),
                |r| r.get::<_, Vec<u8>>(0),
            )
            .map_err(|e| format!("item-art {base}: {e}"))
        })?;
        return Ok((png, "image/png"));
    }
    let mut parts = path.trim_start_matches('/').splitn(5, '/');
    let (Some("sprite"), Some(source), Some(game), Some(version), Some(key)) = (
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
    ) else {
        return Err(format!("pedido inválido: {path}"));
    };
    let source = Source::parse(source).ok_or("fonte inválida")?;
    let key = urlencoding::decode(key)
        .map_err(|e| e.to_string())?
        .into_owned();
    let bytes: Vec<u8> = with_source(app, source, |conn| {
        conn.query_row(
            "SELECT png FROM tree_sprites WHERE game = ?1 AND tree_version = ?2 AND key = ?3",
            (game, version, &key),
            |r| r.get(0),
        )
        .map_err(|e| format!("sprite {key}: {e}"))
    })?;
    let mime = if bytes.starts_with(&[0xFF, 0xD8]) {
        "image/jpeg"
    } else {
        "image/png"
    };
    Ok((bytes, mime))
}

#[derive(Serialize)]
pub struct CharacterTimeless {
    #[serde(flatten)]
    pub result: crate::timeless::TimelessResult,
    pub source: Source,
    pub fallback_reason: Option<String>,
}

// Conversões das Timeless Jewels da personagem guardada (tab Personagens).
// async: corre fora da thread principal (senão congela a janela).
#[tauri::command(async)]
pub fn get_character_timeless(app: AppHandle, name: String) -> Result<CharacterTimeless, String> {
    let game = app
        .state::<crate::price_check::PriceCheckState>()
        .game
        .lock()
        .unwrap()
        .clone();
    let saved = {
        let db = app.state::<crate::db::DbState>();
        let conn = db.0.lock().unwrap();
        crate::account::character::load_character(&conn, &game, &name)?
            .ok_or_else(|| format!("personagem '{name}' não importada"))?
    };
    let ruthless = saved.data["ruthless"].as_bool().unwrap_or(false);
    let cache = app.state::<crate::timeless::LutCache>();
    let (result, source, fallback_reason) = with_fallback(&app, |conn| {
        let (version, _) = pick_version(conn, &game, ruthless)?;
        crate::timeless::compute(conn, &cache, &game, &version, &saved.data)
    })?;
    Ok(CharacterTimeless {
        result,
        source,
        fallback_reason,
    })
}

// Liga uma personagem guardada às tabelas `character_*` (passo 2 dos dados
// ligados, ver account/character_link.rs): índice dos dados de jogo
// (Admin → pacote) + conversões de Timeless Jewels, depois escreve tudo
// numa transação na BD do ExilePanel.
pub fn link_saved_character(
    app: &AppHandle,
    game: &str,
    name: &str,
) -> Result<crate::account::character_link::LinkReport, String> {
    use crate::account::character_link::{link_character, GameIndex};
    let saved = {
        let db = app.state::<crate::db::DbState>();
        let conn = db.0.lock().unwrap();
        crate::account::character::load_character(&conn, game, name)?
            .ok_or_else(|| format!("personagem '{name}' não importada"))?
    };
    let ruthless = saved.data["ruthless"].as_bool().unwrap_or(false);
    let cache = app.state::<crate::timeless::LutCache>();
    let ((ix, timeless), source, _) = with_fallback(app, |conn| {
        let version = pick_version(conn, game, ruthless).ok().map(|v| v.0);
        let ix = GameIndex::load(conn, game, version.clone())?;
        let timeless = version.and_then(|v| crate::timeless::compute(conn, &cache, game, &v, &saved.data).ok());
        Ok((ix, timeless))
    })
    .map_err(|e| {
        if e.contains("stat lines") {
            format!(
                "a BD do ExilePanelAdmin ainda não tem as stat lines de {game} — abre o Admin (versão atual), reimporta Levels → Mods → Uniques → Passive Tree e carrega em \"Gerar stat lines\" na tab Stat lines; depois \"Religar\" aqui. (detalhe: {e})"
            )
        } else {
            e
        }
    })?;
    let source = match source {
        Source::Admin => "admin",
        Source::Pack => "pack",
    };
    let db = app.state::<crate::db::DbState>();
    let mut conn = db.0.lock().unwrap();
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    let report = link_character(&tx, &ix, game, &saved.data, timeless.as_ref(), source)?;
    tx.commit().map_err(|e| e.to_string())?;
    drop(conn);
    // A build mudou → invalida os caches da contribuição (base + stat lines,
    // caso o Admin tenha sido atualizado antes do religar).
    app.state::<BaseCache>().0.lock().unwrap().clear();
    crate::calc::clear_effects_cache();
    crate::pob::invalidate_loaded(app);
    Ok(report)
}

#[derive(Serialize)]
pub struct CharacterCalc {
    #[serde(flatten)]
    pub result: crate::calc::CalcResult,
    pub source: Source,
    pub fallback_reason: Option<String>,
}

// Stats da personagem guardada (tab Calculator). `weapon_set` 1/2.
// async: corre fora da thread principal (senão congela a janela).
#[tauri::command(async)]
pub fn calculate_character(
    app: AppHandle,
    name: String,
    weapon_set: Option<i64>,
) -> Result<CharacterCalc, String> {
    let game = app
        .state::<crate::price_check::PriceCheckState>()
        .game
        .lock()
        .unwrap()
        .clone();
    // Personagem importada antes da ligação existir (ou com o Admin
    // desatualizado na altura): liga agora.
    let linked = {
        let db = app.state::<crate::db::DbState>();
        let conn = db.0.lock().unwrap();
        crate::account::character_link::link_status(&conn, &game, &name)?.is_some()
    };
    if !linked {
        link_saved_character(&app, &game, &name)?;
    }
    let (result, source, fallback_reason) = with_fallback(&app, |game_db| {
        crate::db::with_read(&app, |conn| crate::calc::calculate(conn, game_db, &game, &name, weapon_set.unwrap_or(1)))
    })?;
    Ok(CharacterCalc {
        result,
        source,
        fallback_reason,
    })
}

// Contribuição % de uma fonte (item/nó) p/ o DPS da skill de referência + as
// defesas/recursos — o hover verde/vermelho do PoB. Corre o cálculo com e sem
// a fonte (`calculate_ex` exclui as linhas de `owner_type`/`owner_id`) e faz o
// diff. `skill_group`/`skill_name`/`skill_part` = a skill fixada (pin) cujo DPS
// se mede; omissos = só globais.
#[tauri::command(async)]
pub fn source_contribution(
    app: AppHandle,
    name: String,
    owner_type: String,
    owner_id: String,
    skill_group: Option<i64>,
    skill_name: Option<String>,
    skill_part: Option<String>,
    weapon_set: Option<i64>,
) -> Result<Vec<crate::calc::StatDelta>, String> {
    let game = app.state::<crate::price_check::PriceCheckState>().game.lock().unwrap().clone();
    let ws = weapon_set.unwrap_or(1);
    let (deltas, _, _) = with_fallback(&app, |game_db| crate::db::with_read(&app, |conn| {
        let base = base_calc(&app, conn, game_db, &game, &name, ws)?;
        // Uma runa/idol (`rune`, "<item>|<socket>"): as linhas de runa do item
        // vêm agregadas (2 runas iguais = "40%"), por isso tiram-se TODAS e
        // volta-se a pôr as das OUTRAS runas desse item (mod_runes do Admin).
        let mut added = crate::calc::Extra::default();
        let exclude = if owner_type == "rune" {
            let (item_id, socket) = owner_id.split_once('|').ok_or("runa sem item")?;
            let socket: i64 = socket.parse().map_err(|_| "socket inválido")?;
            let item = saved_item(conn, &game, &name, item_id)?;
            for r in item["socketedItems"].as_array().into_iter().flatten() {
                if r["socket"].as_i64() == Some(socket) {
                    continue;
                }
                let rname = r["typeLine"].as_str().or(r["baseType"].as_str()).unwrap_or_default();
                for (text, bonded) in rune_lines_for(game_db, &game, &item, rname) {
                    let text = crate::account::character_link::clean(&text);
                    let tpl = crate::account::character_link::template(&text);
                    let vals = serde_json::to_string(&crate::account::character_link::numbers(&text)).unwrap_or_else(|_| "[]".into());
                    added.rows.push(("item".into(), item_id.to_string(), if bonded { "bonded" } else { "rune" }.into(), text, tpl, vals));
                }
            }
            ("runes".to_string(), item_id.to_string())
        } else {
            (owner_type.clone(), owner_id.clone())
        };
        // Sem pin: skill de referência = a de maior headline (como o PoB usa a
        // main skill). Com pin: a escolhida. EXCEÇÃO: um support sem grupo
        // explícito (hover na tab Personagens) mede-se na SUA PRÓPRIA skill —
        // senão um support numa skill que não é a de maior DPS (ex. Shield
        // Shatter) dava "sem efeito mensurável" apesar de mudar o dano/mana/
        // reserva dessa skill.
        let support_group = if owner_type == "support" && skill_group.is_none() {
            base.skills
                .iter()
                .find(|s| s.supports.iter().any(|x| x.id.as_deref() == Some(owner_id.as_str())))
                .map(|s| (s.group, s.name.clone(), s.part.clone()))
        } else {
            None
        };
        let (g, n, p) = match (skill_group, support_group) {
            (Some(g), _) => (Some(g), skill_name.clone(), skill_part.clone()),
            (None, Some((g, n, p))) => (Some(g), Some(n), p),
            (None, None) => crate::calc::top_skill(&base).map_or((None, None, None), |(g, n, p)| (Some(g), Some(n), p)),
        };
        let without = crate::calc::calculate_ex_added(conn, game_db, &game, &name, ws, std::slice::from_ref(&exclude), &added)?;
        Ok(crate::calc::contribution_deltas(&base, &without, g, n.as_deref(), p.as_deref()))
    }))?;
    Ok(deltas)
}

/// Resultado do "price check vs item equipado": o diff de stats (sobretudo da
/// skill de referência) de TROCAR o item do slot pelo item do clipboard.
#[derive(Serialize)]
pub struct ItemDelta {
    pub item_class: String,
    pub rarity: String,
    pub name: String,
    pub base_type: Option<String>,
    /// Personagem/skill usadas (da build ativa quando não vêm por argumento).
    pub character: String,
    /// inventoryId do slot comparado + id do item que lá estava (None = vazio).
    /// = a opção por omissão (maior ganho de DPS); ver `slots` para as outras.
    pub compared_slot: Option<String>,
    pub replaced_item: Option<String>,
    /// Quantas linhas de mod do item o calc conseguiu mapear (match vs
    /// `stat_lines`); linhas não mapeadas não contam para o delta.
    pub lines_matched: usize,
    pub lines_total: usize,
    pub deltas: Vec<crate::calc::StatDelta>,
    /// Uma entrada por slot comparável (anéis/dual-wield têm 2 → a overlay
    /// deixa escolher esquerda/direita). Ordenadas por maior ganho de DPS.
    pub slots: Vec<SlotOption>,
}

#[derive(Serialize, Clone)]
pub struct SlotOption {
    /// inventoryId (ex. "Ring", "Ring2", "Weapon", "Weapon2"); None = vazio.
    pub slot: Option<String>,
    pub slot_label: String,
    pub replaced_item: Option<String>,
    /// Item substituído é "espelho" (copia o oposto, ex. Kalandra's Touch) —
    /// não modelado, delta deste slot não fiável.
    pub mirror: bool,
    pub deltas: Vec<crate::calc::StatDelta>,
}

/// base_type → inventoryId(s) candidatos (o PoB/GGG usam estes nomes de slot).
/// Rings e armas têm 2 slots → compara-se vs cada e fica o melhor.
pub(crate) fn candidate_slots(item_type: &str) -> Vec<&'static str> {
    let t = item_type.to_lowercase();
    match t.as_str() {
        "ring" => vec!["Ring", "Ring2"],
        "amulet" => vec!["Amulet"],
        "belt" => vec!["Belt"],
        "helmet" | "helm" => vec!["Helm"],
        "body armour" | "body armor" => vec!["BodyArmour"],
        "gloves" => vec!["Gloves"],
        "boots" => vec!["Boots"],
        "quiver" | "shield" | "buckler" | "focus" => vec!["Offhand", "Weapon2"],
        _ => vec!["Weapon", "Weapon2"], // armas (wand/bow/staff/mace/…)
    }
}

/// (item_id, inventoryId, base_type) dos items equipados cujo slot está em `slots`.
pub(crate) fn equipped_in_slots(conn: &Connection, game: &str, name: &str, slots: &[&str]) -> Vec<(String, String, String)> {
    let Ok(data): Result<String, _> =
        conn.query_row("SELECT data FROM characters WHERE game = ?1 AND name = ?2", (game, name), |r| r.get(0))
    else {
        return vec![];
    };
    let Ok(data): Result<JsonValue, _> = serde_json::from_str(&data) else {
        return vec![];
    };
    data["equipment"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|it| {
            let inv = it["inventoryId"].as_str()?;
            let id = it["id"].as_str()?;
            let base = it["baseType"].as_str().or_else(|| it["typeLine"].as_str()).unwrap_or_default();
            slots.contains(&inv).then(|| (id.to_string(), inv.to_string(), base.to_string()))
        })
        .collect()
}

/// Linhas de mod ATIVAS de um item equipado (character_mod_lines), na forma
/// (kind, text, template, values-json) — pronto para `Extra.rows`.
fn item_lines(conn: &Connection, game: &str, name: &str, item_id: &str) -> Vec<(String, String, String, String)> {
    conn.prepare_cached(
        r#"SELECT kind, text, template, "values" FROM character_mod_lines
           WHERE game = ?1 AND character = ?2 AND owner_type = 'item' AND owner_id = ?3 AND active = 1
           ORDER BY line_index"#,
    )
    .and_then(|mut st| {
        st.query_map((game, name, item_id), |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
            .map(|rs| rs.flatten().collect())
    })
    .unwrap_or_default()
}

/// É uma arma (vs escudo/buckler/foci/quiver, que são off-hands não-arma)?
/// Usado para: numa arma nova, só oferecer os slots que TÊM arma (dual wield),
/// não o slot de escudo/foci.
fn is_weapon_type(item_type: &str) -> bool {
    !matches!(item_type.to_lowercase().as_str(), "shield" | "buckler" | "focus" | "foci" | "quiver")
}

/// Nome legível do slot pro toggle da overlay.
fn slot_label(inv: &str) -> &'static str {
    match inv {
        "Weapon" => "Arma esquerda",
        "Weapon2" => "Arma direita",
        "Offhand" => "Off-hand",
        "Ring" => "Anel 1",
        "Ring2" => "Anel 2",
        _ => "Slot",
    }
}

/// Ponto 2: com uma build aberta + skill fixada, comparar um item do clipboard
/// (price check) com o que está equipado. `name`/skill vêm da **build ativa**
/// (registada pela tab Build) quando não são passados. O slot é inferido do
/// base do item (`replace_item_id` força um); em slots duplos (anéis/armas)
/// compara vs cada e devolve o MELHOR. Resultado = `item novo − atual` na skill
/// de referência + stats globais (verde/vermelho como a contribuição do PoB).
#[tauri::command(async)]
pub fn price_check_item_delta(
    app: AppHandle,
    name: Option<String>,
    item_text: String,
    replace_item_id: Option<String>,
    skill_group: Option<i64>,
    skill_name: Option<String>,
    skill_part: Option<String>,
    weapon_set: Option<i64>,
) -> Result<ItemDelta, String> {
    let game = app.state::<crate::price_check::PriceCheckState>().game.lock().unwrap().clone();
    let parsed = crate::price_check::parser::parse_item_text(&item_text, &game)?;
    item_delta_from_parsed(&app, &parsed, name, replace_item_id, skill_group, skill_name, skill_part, weapon_set)
}

/// Núcleo do ponto 2 a partir de um `ParsedItem` já parseado — usado pelo
/// comando (parseia o texto) e pelo fluxo do price check (`show_parsed_item`,
/// que já tem o item parseado e emite o delta se houver build aberta).
pub fn item_delta_from_parsed(
    app: &AppHandle,
    parsed: &crate::price_check::parser::ParsedItem,
    name: Option<String>,
    replace_item_id: Option<String>,
    skill_group: Option<i64>,
    skill_name: Option<String>,
    skill_part: Option<String>,
    weapon_set: Option<i64>,
) -> Result<ItemDelta, String> {
    use crate::account::character_link::{link_item, GameIndex};
    let game = app.state::<crate::price_check::PriceCheckState>().game.lock().unwrap().clone();
    // Build ativa como fallback de personagem/skill/weapon set.
    let active = app.state::<crate::price_check::PriceCheckState>().active_build.lock().unwrap().clone();
    let name = name
        .or_else(|| active.as_ref().map(|a| a.character.clone()))
        .ok_or("sem build aberta (abre uma personagem na tab Build)")?;
    let ws = weapon_set.or_else(|| active.as_ref().map(|a| a.weapon_set)).unwrap_or(1);
    let (sg, sn, sp) = match (skill_group, &active) {
        (Some(g), _) => (Some(g), skill_name.clone(), skill_part.clone()),
        (None, Some(a)) => (a.skill_group, a.skill_name.clone(), a.skill_part.clone()),
        (None, None) => (None, None, None),
    };
    // JSON na shape da API GGG (o que o `link_item` espera): os mods do
    // tooltip entram como `explicitMods` (o parser não separa implicit/explicit;
    // para o delta o bucket não importa, só o texto → template → stat line).
    let item = serde_json::json!({
        "rarity": parsed.rarity.clone(),
        "name": parsed.name.clone(),
        "baseType": parsed.base_type.clone(),
        "typeLine": parsed.base_type.clone().unwrap_or_else(|| parsed.name.clone()),
        "ilvl": parsed.item_level.unwrap_or(0),
        "explicitMods": parsed.mods.iter().map(|m| serde_json::json!({ "description": m.text })).collect::<Vec<_>>(),
    });
    let lines_total = parsed.mods.len();
    let base_type = parsed.base_type.clone();
    let (out, _, _) = with_fallback(app, |game_db| crate::db::with_read(app, |conn| {
        let base = base_calc(app, conn, game_db, &game, &name, ws)?;
        let tv = tree_version_of(conn, &game, &name);
        let ix = GameIndex::load(game_db, &game, tv)?;
        let lines = link_item(&ix, &item);
        let lines_matched = lines.iter().filter(|l| l.stat_status.as_deref() != Some("unsupported")).count();
        let mut added = crate::calc::Extra::default();
        for l in &lines {
            let vals = serde_json::to_string(&l.values).unwrap_or_else(|_| "[]".into());
            added.rows.push(("item".into(), "pricecheck".into(), l.kind.clone(), l.text.clone(), l.template.clone(), vals));
        }
        // Item NOVO é um anel-espelho (Kalandra's Touch: copia o anel OPOSTO)?
        // Não tem stats próprios → modelamos injetando as linhas do anel do
        // outro slot (ver loop). Deteta pelo texto/nome.
        let new_is_mirror = parsed.name.contains("Kalandra")
            || parsed.mods.iter().any(|m| m.text.contains("Reflect") && m.text.contains("opposite"));
        // item_type do item NOVO (pra inferir slots e saber se é arma).
        let item_type_new: Option<String> = base_type.as_ref().and_then(|b| {
            game_db.query_row("SELECT item_type FROM base_items WHERE game = ?1 AND name = ?2", (&game, b), |r| r.get::<_, Option<String>>(0)).ok().flatten()
        });
        let all_slots = ["Ring","Ring2","Amulet","Belt","Helm","BodyArmour","Gloves","Boots","Offhand","Weapon","Weapon2"];
        // Que item(s) comparar: (id, inventoryId). Explícito > inferido do base.
        let targets: Vec<(Option<String>, Option<String>)> = if let Some(id) = &replace_item_id {
            let slot = equipped_in_slots(conn, &game, &name, &all_slots)
                .into_iter().find(|(i, _, _)| i == id).map(|(_, s, _)| s);
            vec![(Some(id.clone()), slot)]
        } else {
            let slots = candidate_slots(item_type_new.as_deref().unwrap_or(""));
            let new_is_weapon = slots.contains(&"Weapon");
            let eq = equipped_in_slots(conn, &game, &name, &slots);
            // Arma nova: só oferece os slots que TÊM arma (dual wield) — não o
            // slot de escudo/buckler/foci/quiver (não se compara arma com esses).
            let eq: Vec<_> = eq.into_iter()
                .filter(|(_, _, base)| {
                    if !new_is_weapon { return true; }
                    let it: Option<String> = game_db.query_row("SELECT item_type FROM base_items WHERE game = ?1 AND name = ?2", (&game, base), |r| r.get::<_, Option<String>>(0)).ok().flatten();
                    it.as_deref().map_or(true, is_weapon_type)
                })
                .collect();
            if eq.is_empty() {
                vec![(None, None)] // slot (válido) vazio → só somar
            } else {
                eq.into_iter().map(|(id, slot, _)| (Some(id), Some(slot))).collect()
            }
        };
        // Anéis equipados (pra o espelho saber o "oposto").
        let rings = equipped_in_slots(conn, &game, &name, &["Ring", "Ring2"]);
        // Avalia CADA alvo (anéis/dual-wield têm 2 → a overlay deixa escolher
        // esquerda/direita); o default = o de maior ganho de DPS.
        let mut options: Vec<SlotOption> = vec![];
        for (rid, slot) in targets {
            // Linhas a injetar. Normalmente = o item novo. Mas se o item novo é
            // um espelho (Kalandra's), injeta o anel do slot OPOSTO (é o que ele
            // copia) — assim o delta é real, não "anel vazio".
            let mut added_target = added.clone();
            let mut mirror = false;
            let mut label_extra = String::new();
            if new_is_mirror {
                let opposite = match slot.as_deref() {
                    Some("Ring") => rings.iter().find(|(_, s, _)| s == "Ring2"),
                    Some("Ring2") => rings.iter().find(|(_, s, _)| s == "Ring"),
                    _ => None,
                };
                match opposite {
                    Some((opp_id, opp_slot, _)) => {
                        added_target = crate::calc::Extra::default();
                        for (kind, text, template, values) in item_lines(conn, &game, &name, opp_id) {
                            added_target.rows.push(("item".into(), "pricecheck".into(), kind, text, template, values));
                        }
                        label_extra = format!(" (copia {})", slot_label(opp_slot));
                    }
                    // Sem anel no slot oposto → espelho não tem o que copiar.
                    None => mirror = true,
                }
            }
            // Slot que o item novo vai ocupar → bónus de anéis/amuleto escalam
            // igual ao item removido (ver calc::Extra::item_slot).
            added_target.item_slot = slot.clone();
            let exclude: Vec<(String, String)> = rid.iter().map(|id| ("item".to_string(), id.clone())).collect();
            let with = crate::calc::calculate_ex_added(conn, game_db, &game, &name, ws, &exclude, &added_target)?;
            let deltas = crate::calc::contribution_deltas(&with, &base, sg, sn.as_deref(), sp.as_deref());
            // Item SUBSTITUÍDO é espelho e o novo NÃO é — base fica imprecisa
            // (não modelamos o que o espelho equipado copia) → avisa.
            if !new_is_mirror {
                mirror = rid.as_ref().is_some_and(|id| {
                    saved_item(conn, &game, &name, id).ok().is_some_and(|it| {
                        it["explicitMods"].as_array().into_iter().flatten().chain(it["implicitMods"].as_array().into_iter().flatten())
                            .filter_map(|m| m.as_str().or_else(|| m["description"].as_str()))
                            .any(|t| t.contains("Reflect") && t.contains("opposite"))
                    })
                });
            }
            options.push(SlotOption {
                slot_label: format!("{}{label_extra}", slot.as_deref().map(slot_label).unwrap_or("Slot vazio")),
                slot,
                replaced_item: rid,
                mirror,
                deltas,
            });
        }
        let score = |o: &SlotOption| o.deltas.iter().find(|d| d.stat == "CombinedDPS").or_else(|| o.deltas.first()).map(|d| d.delta).unwrap_or(0.0);
        options.sort_by(|a, b| score(b).total_cmp(&score(a)));
        Ok((options, lines_matched))
    }))?;
    let options = out.0;
    let default = options.first();
    Ok(ItemDelta {
        item_class: parsed.item_class.clone(),
        rarity: parsed.rarity.clone(),
        name: parsed.name.clone(),
        base_type: parsed.base_type.clone(),
        character: name,
        compared_slot: default.and_then(|o| o.slot.clone()),
        replaced_item: default.and_then(|o| o.replaced_item.clone()),
        lines_matched: out.1,
        lines_total,
        deltas: default.map(|o| o.deltas.clone()).unwrap_or_default(),
        slots: options,
    })
}

/// Item guardado da personagem (JSON da API/PoB) por id — equipamento ou jewels.
fn saved_item(conn: &Connection, game: &str, name: &str, item_id: &str) -> Result<JsonValue, String> {
    let data: String = conn
        .query_row("SELECT data FROM characters WHERE game = ?1 AND name = ?2", (game, name), |r| r.get(0))
        .map_err(|e| e.to_string())?;
    let data: JsonValue = serde_json::from_str(&data).map_err(|e| e.to_string())?;
    ["equipment", "jewels"]
        .iter()
        .flat_map(|k| data[*k].as_array().into_iter().flatten())
        .find(|it| it["id"].as_str() == Some(item_id))
        .cloned()
        .ok_or_else(|| format!("item {item_id} não encontrado"))
}

/// Linhas que uma runa/idol dá NESTE item (`mod_runes`: o PoB escolhe pelo
/// tipo do item — "bow", "helmet"… — e cai para "weapon"/"caster"/"armour").
/// (texto, bonded)
fn rune_lines_for(game_db: &Connection, game: &str, item: &JsonValue, rune: &str) -> Vec<(String, bool)> {
    let base = item["baseType"].as_str().or(item["typeLine"].as_str()).unwrap_or_default();
    let item_type: String = game_db
        .query_row("SELECT item_type FROM base_items WHERE game = ?1 AND name = ?2", (game, base), |r| r.get::<_, Option<String>>(0))
        .ok()
        .flatten()
        .unwrap_or_default()
        .to_lowercase();
    const ARMOUR: &[&str] = &["body armour", "helmet", "gloves", "boots", "shield", "buckler", "focus"];
    const CASTER: &[&str] = &["wand", "staff", "sceptre"];
    let mut slots = vec![item_type.clone()];
    if ARMOUR.contains(&item_type.as_str()) {
        slots.push("armour".into());
    } else if CASTER.contains(&item_type.as_str()) {
        slots.push("caster".into());
        slots.push("weapon".into());
    } else {
        slots.push("weapon".into());
    }
    for slot in slots {
        let lines: Vec<(String, bool)> = game_db
            .prepare_cached(
                "SELECT l.description, l.bonded FROM mod_runes m JOIN mod_rune_stat_lines l ON l.rune_id = m.id
                 WHERE m.game = ?1 AND m.rune_name = ?2 AND m.slot = ?3 ORDER BY l.line_index",
            )
            .and_then(|mut st| st.query_map((game, rune, &slot), |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)? != 0))).map(|r| r.flatten().collect()))
            .unwrap_or_default();
        if !lines.is_empty() {
            return lines;
        }
    }
    vec![]
}

#[derive(Serialize)]
pub struct RuneLine {
    pub text: String,
    pub bonded: bool,
}

/// Linhas de uma runa/idol socketada num item (tooltip da runa).
#[tauri::command(async)]
pub fn rune_lines(app: AppHandle, name: String, item_id: String, rune: String) -> Result<Vec<RuneLine>, String> {
    let game = app.state::<crate::price_check::PriceCheckState>().game.lock().unwrap().clone();
    let (lines, _, _) = with_fallback(&app, |game_db| crate::db::with_read(&app, |conn| {
        let item = saved_item(conn, &game, &name, &item_id)?;
        Ok(rune_lines_for(game_db, &game, &item, &rune).into_iter().map(|(text, bonded)| RuneLine { text, bonded }).collect())
    }))?;
    Ok(lines)
}

// "Node power" (item 4 / pré-edição): o diff de alocar (`add`) e/ou tirar
// (`remove`) um conjunto de nós — o lado addNodes/removeNodes do PoB. Serve o
// nó em si E o caminho inteiro (vários nós). `add` = inserir temporariamente as
// linhas (shaping = `template`/`numbers` do import) + recalcular; `remove` =
// excluir essas linhas do cálculo. Devolve `com − base` (ganho +, perda −).
#[tauri::command(async)]
pub fn node_power(
    app: AppHandle,
    name: String,
    add: Vec<i64>,
    remove: Vec<i64>,
    skill_group: Option<i64>,
    skill_name: Option<String>,
    skill_part: Option<String>,
    weapon_set: Option<i64>,
) -> Result<Vec<crate::calc::StatDelta>, String> {
    let game = app.state::<crate::price_check::PriceCheckState>().game.lock().unwrap().clone();
    let skill = (skill_group, skill_name, skill_part);
    node_power_compute(&app, &game, &name, &add, &remove, &skill, weapon_set.unwrap_or(1))
}

type SkillRef = (Option<i64>, Option<String>, Option<String>);

/// Núcleo do node power (`node_power` e o scan em background).
fn node_power_compute(
    app: &AppHandle,
    game: &str,
    name: &str,
    add: &[i64],
    remove: &[i64],
    skill: &SkillRef,
    ws: i64,
) -> Result<Vec<crate::calc::StatDelta>, String> {
    use crate::account::character_link::{clean, numbers, template};
    if add.is_empty() && remove.is_empty() {
        return Ok(vec![]);
    }
    let (deltas, _, _) = with_fallback(app, |game_db| crate::db::with_read(app, |conn| {
        let base = base_calc(app, conn, game_db, game, name, ws)?;
        let tv = tree_version_of(conn, game, name);
        let exclude: Vec<(String, String)> = remove.iter().map(|id| ("node".to_string(), id.to_string())).collect();
        // addNodes EM MEMÓRIA (`calc::Extra`): as linhas do nó entram na
        // modlist sem escrever na BD (antes: INSERTs num SAVEPOINT por hover).
        let mut added = crate::calc::Extra::default();
        for &node_id in add {
            added.nodes.push(node_id);
            for raw in &node_stat_texts(game_db, game, node_id, tv.as_deref()) {
                let text = clean(raw);
                if text.trim().is_empty() {
                    continue;
                }
                let tpl = template(&text);
                let vals = serde_json::to_string(&numbers(&text)).unwrap_or_else(|_| "[]".into());
                added.rows.push(("node".into(), node_id.to_string(), "passive".into(), text, tpl, vals));
            }
        }
        let with = crate::calc::calculate_ex_added(conn, game_db, game, name, ws, &exclude, &added)?;
        let (g, n, p) = match skill.0 {
            Some(g) => (Some(g), skill.1.clone(), skill.2.clone()),
            None => crate::calc::top_skill(&base).map_or((None, None, None), |(g, n, p)| (Some(g), Some(n), p)),
        };
        Ok(crate::calc::contribution_deltas(&with, &base, g, n.as_deref(), p.as_deref()))
    }))?;
    Ok(deltas)
}

fn tree_version_of(conn: &Connection, game: &str, name: &str) -> Option<String> {
    conn.query_row(
        "SELECT tree_version FROM character_link_status WHERE game = ?1 AND character = ?2",
        (game, name),
        |r| r.get(0),
    )
    .optional()
    .ok()
    .flatten()
}

fn node_stat_texts(game_db: &Connection, game: &str, node_id: i64, tv: Option<&str>) -> Vec<String> {
    game_db
        .prepare_cached(
            "SELECT s.text FROM passive_nodes n JOIN passive_node_stats s ON s.node_ref = n.id
             WHERE n.game = ?1 AND n.node_id = ?2 AND n.tree_version = COALESCE(?3, n.tree_version)
             ORDER BY s.line_index",
        )
        .and_then(|mut st| st.query_map((game, node_id, tv), |r| r.get::<_, String>(0)).map(|rs| rs.flatten().collect()))
        .unwrap_or_default()
}

// ---- F2: node power da árvore toda em BACKGROUND ----
// Como o PowerBuilder do PoB / power_scan do PoB Redux: ao abrir a árvore
// calcula-se o "alocar este nó" (não alocados) e o "tirar este nó"
// (alocados) de todos os nós pedidos, em threads próprias (cores − 2, p/ a
// UI continuar fluida), e os resultados vão chegando por evento — o hover
// passa a ser instantâneo. Nós não alocados com as MESMAS linhas (ex. todos
// os "+10 to Strength") calculam-se uma vez (o `modKey` do PoB). Um scan
// novo (ou `node_power_scan_cancel`) cancela o anterior.
pub(crate) static SCAN_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub const NODE_POWER_EVENT: &str = "node-power-scan";

#[derive(Serialize, Clone)]
pub(crate) struct ScanBatch {
    pub scan: u64,
    // (ids que partilham o resultado, deltas)
    pub results: Vec<(Vec<i64>, Vec<crate::calc::StatDelta>)>,
    pub done: usize,
    pub total: usize,
    pub finished: bool,
}

#[tauri::command(async)]
pub fn node_power_scan(app: AppHandle, name: String, add: Vec<i64>, remove: Vec<i64>, weapon_set: Option<i64>) -> Result<u64, String> {
    use std::sync::atomic::Ordering;
    let scan = SCAN_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    let game = app.state::<crate::price_check::PriceCheckState>().game.lock().unwrap().clone();
    let ws = weapon_set.unwrap_or(1);
    std::thread::Builder::new()
        .name("node-power-scan".into())
        .spawn(move || {
            if let Err(e) = run_scan(&app, scan, &game, &name, &add, &remove, ws) {
                let _ = crate::logs::log_client_error(app.clone(), "node_power_scan".into(), e);
            }
        })
        .map_err(|e| e.to_string())?;
    Ok(scan)
}

/// Cancela o scan `scan` (só se ainda for o atual — um cancel atrasado não
/// mata um scan mais novo).
#[tauri::command]
pub fn node_power_scan_cancel(scan: u64) {
    use std::sync::atomic::Ordering;
    let _ = SCAN_GEN.compare_exchange(scan, scan + 1, Ordering::SeqCst, Ordering::SeqCst);
}

fn run_scan(app: &AppHandle, scan: u64, game: &str, name: &str, add: &[i64], remove: &[i64], ws: i64) -> Result<(), String> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tauri::Emitter;
    let live = || SCAN_GEN.load(Ordering::SeqCst) == scan;
    let t0 = std::time::Instant::now();
    // Base primeiro (uma vez; os workers reusam-na do BaseCache) + jobs.
    let jobs: Vec<(bool, Vec<i64>)> = with_fallback(app, |game_db| crate::db::with_read(app, |conn| {
        base_calc(app, conn, game_db, game, name, ws)?;
        let tv = tree_version_of(conn, game, name);
        let mut jobs: Vec<(bool, Vec<i64>)> = remove.iter().map(|&id| (false, vec![id])).collect();
        let mut by_key: HashMap<String, usize> = HashMap::new();
        for &id in add {
            let texts = node_stat_texts(game_db, game, id, tv.as_deref());
            if texts.is_empty() {
                continue;
            }
            // Keystones: o nome também conta (vira Condition:Have<Keystone>).
            let ks: Option<String> = game_db
                .query_row(
                    "SELECT name FROM passive_nodes WHERE game = ?1 AND node_id = ?2 AND node_type = 'keystone' AND tree_version = COALESCE(?3, tree_version)",
                    (game, id, tv.as_deref()),
                    |r| r.get(0),
                )
                .ok();
            let key = format!("{}\u{1}{}", ks.unwrap_or_default(), texts.join("\n"));
            match by_key.get(&key) {
                Some(&j) => jobs[j].1.push(id),
                None => {
                    by_key.insert(key, jobs.len());
                    jobs.push((true, vec![id]));
                }
            }
        }
        Ok(jobs)
    }))?
    .0;
    let total = jobs.len();
    let next = AtomicUsize::new(0);
    let done = AtomicUsize::new(0);
    let out: Mutex<Vec<(Vec<i64>, Vec<crate::calc::StatDelta>)>> = Mutex::new(vec![]);
    let workers = std::thread::available_parallelism().map_or(4, |n| n.get()).saturating_sub(2).max(1);
    let emit = |finished: bool| {
        let results = std::mem::take(&mut *out.lock().unwrap());
        if (!results.is_empty() || finished) && live() {
            let _ = app.emit(NODE_POWER_EVENT, ScanBatch { scan, results, done: done.load(Ordering::SeqCst), total, finished });
        }
    };
    std::thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| loop {
                if !live() {
                    break;
                }
                let i = next.fetch_add(1, Ordering::SeqCst);
                let Some((is_add, ids)) = jobs.get(i) else { break };
                let one = [ids[0]];
                let (a, r): (&[i64], &[i64]) = if *is_add { (&one, &[]) } else { (&[], &one) };
                let d = node_power_compute(app, game, name, a, r, &(None, None, None), ws).unwrap_or_default();
                out.lock().unwrap().push((ids.clone(), d));
                done.fetch_add(1, Ordering::SeqCst);
            });
        }
        // Envia o que houver a cada ~250 ms (menos mensagens IPC).
        while done.load(Ordering::SeqCst) < total && live() {
            std::thread::sleep(std::time::Duration::from_millis(250));
            emit(false);
        }
    });
    emit(true);
    if std::env::var("TIME").is_ok() || cfg!(debug_assertions) {
        eprintln!("[node_power_scan] {total} cálculos ({} nós) em {:?} com {workers} threads", add.len() + remove.len(), t0.elapsed());
    }
    Ok(())
}

// Muda uma opção da Configuração da personagem (`value` null = volta ao
// default). `var` vazio = limpa tudo.
#[tauri::command(async)]
pub fn set_character_config(
    app: AppHandle,
    name: String,
    var: String,
    value: Option<JsonValue>,
) -> Result<(), String> {
    let game = app
        .state::<crate::price_check::PriceCheckState>()
        .game
        .lock()
        .unwrap()
        .clone();
    let db = app.state::<crate::db::DbState>();
    let conn = db.0.lock().unwrap();
    let mut input: serde_json::Map<String, JsonValue> = conn
        .query_row(
            "SELECT input FROM character_config WHERE game = ?1 AND character = ?2",
            (&game, &name),
            |r| r.get::<_, String>(0),
        )
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    if var.is_empty() {
        input.clear();
    } else {
        match value {
            Some(v) if !v.is_null() => {
                input.insert(var, v);
            }
            _ => {
                input.remove(&var);
            }
        }
    }
    conn.execute(
        "INSERT INTO character_config (game, character, input) VALUES (?1, ?2, ?3)
         ON CONFLICT(game, character) DO UPDATE SET input = excluded.input",
        (&game, &name, JsonValue::Object(input).to_string()),
    )
    .map_err(|e| e.to_string())?;
    // O base cache da contribuição depende da Configuração — invalida.
    app.state::<BaseCache>().0.lock().unwrap().clear();
    crate::pob::invalidate_loaded(&app);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    // F2: o scan em paralelo (ligações por thread) escala e dá o mesmo que em
    // série. UI_CHAR=<nome> SCAN_N=<nós> cargo test --release scan_parallel -- --ignored --nocapture
    #[test]
    #[ignore]
    fn scan_parallel_matches_serial() {
        use crate::account::character_link::{clean, numbers, template};
        use std::time::Instant;
        let home = std::env::var("HOME").unwrap();
        let admin_p = PathBuf::from(&home).join(".local/share/com.exilepanel.admin/exilepanel-admin.db");
        let app_p = PathBuf::from(&home).join(".local/share/com.exilepanel.app/exilepanel.db");
        let name = std::env::var("UI_CHAR").unwrap_or_else(|_| "Coiling bolts".into());
        let n_nodes: usize = std::env::var("SCAN_N").ok().and_then(|s| s.parse().ok()).unwrap_or(160);
        let conns = || {
            let a = open(Some(admin_p.clone()), "admin").unwrap();
            a.set_prepared_statement_cache_capacity(256);
            let c = Connection::open_with_flags(&app_p, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
            c.set_prepared_statement_cache_capacity(256);
            (a, c)
        };
        let (admin, app) = conns();
        let game: String = app.query_row("SELECT game FROM characters WHERE name = ?1", [&name], |r| r.get(0)).unwrap();
        let tv = tree_version_of(&app, &game, &name);
        let alloc: std::collections::HashSet<i64> = app.prepare("SELECT node_id FROM character_passives WHERE game = ?1 AND character = ?2").unwrap().query_map((&game, &name), |r| r.get(0)).unwrap().flatten().collect();
        let ids: Vec<i64> = admin
            .prepare("SELECT node_id FROM passive_nodes WHERE game = ?1 AND tree_version = COALESCE(?2, tree_version) AND node_type IN ('normal','notable','keystone') AND ascendancy_name IS NULL ORDER BY node_id")
            .unwrap()
            .query_map((&game, tv.as_deref()), |r| r.get(0))
            .unwrap()
            .flatten()
            .filter(|id| !alloc.contains(id))
            .take(n_nodes)
            .collect();
        let mut by_key: HashMap<String, Vec<i64>> = HashMap::new();
        for &id in &ids {
            by_key.entry(node_stat_texts(&admin, &game, id, tv.as_deref()).join("\n")).or_default().push(id);
        }
        let jobs: Vec<i64> = by_key.values().map(|v| v[0]).collect();
        eprintln!("{} nós → {} cálculos únicos (dedup)", ids.len(), jobs.len());
        let one = |a: &Connection, c: &Connection, id: i64| -> String {
            let mut added = crate::calc::Extra::default();
            added.nodes.push(id);
            for raw in node_stat_texts(a, &game, id, tv.as_deref()) {
                let text = clean(&raw);
                if text.trim().is_empty() {
                    continue;
                }
                let tpl = template(&text);
                let vals = serde_json::to_string(&numbers(&text)).unwrap();
                added.rows.push(("node".into(), id.to_string(), "passive".into(), text, tpl, vals));
            }
            let r = crate::db::in_read_txn(a, |a| crate::db::in_read_txn(c, |c| crate::calc::calculate_ex_added(c, a, &game, &name, 1, &[], &added))).unwrap();
            serde_json::to_string(&r.stats.iter().map(|(k, v)| (k.clone(), v.value)).collect::<std::collections::BTreeMap<_, _>>()).unwrap()
        };
        crate::calc::calculate(&app, &admin, &game, &name, 1).unwrap(); // aquece caches
        let t = Instant::now();
        let serial: Vec<String> = jobs.iter().map(|&id| one(&admin, &app, id)).collect();
        let ts = t.elapsed();
        let workers = std::thread::available_parallelism().map_or(4, |n| n.get()).saturating_sub(2).max(1);
        let next = std::sync::atomic::AtomicUsize::new(0);
        let par: Mutex<Vec<Option<String>>> = Mutex::new(vec![None; jobs.len()]);
        let t = Instant::now();
        std::thread::scope(|s| {
            for _ in 0..workers {
                s.spawn(|| {
                    let (a, c) = conns();
                    loop {
                        let i = next.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                        let Some(&id) = jobs.get(i) else { break };
                        let r = one(&a, &c, id);
                        par.lock().unwrap()[i] = Some(r);
                    }
                });
            }
        });
        let tp = t.elapsed();
        let par: Vec<String> = par.into_inner().unwrap().into_iter().map(Option::unwrap).collect();
        assert_eq!(serial, par, "paralelo ≠ série");
        eprintln!("série {:?} ({:?}/calc) · paralelo {workers} threads {:?} → {:.1}×", ts, ts / jobs.len() as u32, tp, ts.as_secs_f64() / tp.as_secs_f64());
    }

    // F0 perf (2026-11-10): o node power em memória (`calc::Extra`) dá o MESMO
    // resultado que o caminho antigo (INSERTs num SAVEPOINT), e mede tempos.
    // UI_CHAR=<nome> cargo test node_power_extra_matches_inserts -- --ignored --nocapture
    #[test]
    #[ignore]
    fn node_power_extra_matches_inserts() {
        use crate::account::character_link::{clean, numbers, template};
        use std::time::Instant;
        let home = std::env::var("HOME").unwrap();
        let admin = open(Some(PathBuf::from(&home).join(".local/share/com.exilepanel.admin/exilepanel-admin.db")), "admin").unwrap();
        admin.set_prepared_statement_cache_capacity(256);
        let src = PathBuf::from(&home).join(".local/share/com.exilepanel.app/exilepanel.db");
        let tmp = std::env::temp_dir().join("exilepanel-np-test.db");
        std::fs::copy(&src, &tmp).unwrap();
        let app = Connection::open(&tmp).unwrap();
        app.set_prepared_statement_cache_capacity(256);
        let name = std::env::var("UI_CHAR").unwrap_or_else(|_| "Coiling bolts".into());
        let game: String = app.query_row("SELECT game FROM characters WHERE name = ?1", [&name], |r| r.get(0)).unwrap();
        let tv: Option<String> = app.query_row("SELECT tree_version FROM character_link_status WHERE game = ?1 AND character = ?2", (&game, &name), |r| r.get(0)).unwrap();
        // Tempos: frio (caches vazios), quente fora de transação, quente dentro.
        crate::calc::clear_effects_cache();
        let t = Instant::now();
        let base = crate::calc::calculate(&app, &admin, &game, &name, 1).unwrap();
        eprintln!("calculate frio {:?}", t.elapsed());
        let t = Instant::now();
        crate::calc::calculate(&app, &admin, &game, &name, 1).unwrap();
        eprintln!("calculate quente (autocommit) {:?}", t.elapsed());
        let t = Instant::now();
        crate::db::in_read_txn(&admin, |a| crate::db::in_read_txn(&app, |c| crate::calc::calculate(c, a, &game, &name, 1))).unwrap();
        eprintln!("calculate quente (1 transação) {:?}", t.elapsed());
        // Nós não alocados com stats (notables primeiro).
        let nodes: Vec<i64> = admin
            .prepare("SELECT DISTINCT n.node_id FROM passive_nodes n JOIN passive_node_stats s ON s.node_ref = n.id WHERE n.game = ?1 AND n.tree_version = COALESCE(?2, n.tree_version) AND n.node_type IN ('notable','normal','keystone') ORDER BY n.node_type = 'notable' DESC, n.node_id LIMIT 400")
            .unwrap()
            .query_map((&game, tv.as_deref()), |r| r.get(0))
            .unwrap()
            .flatten()
            .collect();
        let alloc: std::collections::HashSet<i64> = app.prepare("SELECT node_id FROM character_passives WHERE game = ?1 AND character = ?2").unwrap().query_map((&game, &name), |r| r.get(0)).unwrap().flatten().collect();
        let mut tested = 0;
        let (mut t_old, mut t_new) = (std::time::Duration::ZERO, std::time::Duration::ZERO);
        for &id in nodes.iter().filter(|n| !alloc.contains(n)).step_by(17).take(12) {
            let stats: Vec<String> = admin
                .prepare("SELECT s.text FROM passive_nodes n JOIN passive_node_stats s ON s.node_ref = n.id WHERE n.game = ?1 AND n.node_id = ?2 AND n.tree_version = COALESCE(?3, n.tree_version) ORDER BY s.line_index")
                .unwrap()
                .query_map((&game, id, tv.as_deref()), |r| r.get::<_, String>(0))
                .unwrap()
                .flatten()
                .collect();
            // ANTIGO: INSERTs num SAVEPOINT.
            let t = Instant::now();
            app.execute("SAVEPOINT np", []).unwrap();
            app.execute("INSERT OR IGNORE INTO character_passives (game, character, node_id, kind) VALUES (?1, ?2, ?3, 'test')", rusqlite::params![game, name, id]).unwrap();
            let mut added = crate::calc::Extra::default();
            added.nodes.push(id);
            for (i, raw) in stats.iter().enumerate() {
                let text = clean(raw);
                if text.trim().is_empty() {
                    continue;
                }
                let tpl = template(&text);
                let vals = serde_json::to_string(&numbers(&text)).unwrap();
                app.execute(
                    r#"INSERT INTO character_mod_lines (game, character, owner_type, owner_id, line_index, kind, text, template, "values", stat_status, active) VALUES (?1, ?2, 'node', ?3, ?4, 'passive', ?5, ?6, ?7, 'ok', 1)"#,
                    rusqlite::params![game, name, id.to_string(), i as i64, text, tpl, vals],
                )
                .unwrap();
                added.rows.push(("node".into(), id.to_string(), "passive".into(), text, tpl, vals));
            }
            let old = crate::calc::calculate_ex(&app, &admin, &game, &name, 1, &[]).unwrap();
            app.execute("ROLLBACK TO np", []).unwrap();
            app.execute("RELEASE np", []).unwrap();
            t_old += t.elapsed();
            // NOVO: em memória, numa transação de leitura.
            let t = Instant::now();
            let new = crate::db::in_read_txn(&admin, |a| crate::db::in_read_txn(&app, |c| crate::calc::calculate_ex_added(c, a, &game, &name, 1, &[], &added))).unwrap();
            t_new += t.elapsed();
            let (o, n) = (serde_json::to_value(&old).unwrap(), serde_json::to_value(&new).unwrap());
            assert_eq!(o, n, "nó {id}: resultado difere");
            let d = crate::calc::contribution_deltas(&new, &base, None, None, None);
            eprintln!("nó {id} ({} linhas): igual; {} stats mudam", added.rows.len(), d.len());
            tested += 1;
        }
        assert!(tested > 0);
        eprintln!("{tested} nós: antigo {:?}/nó, novo {:?}/nó", t_old / tested, t_new / tested);
    }

    // Mede religar + calcular nas BDs reais (cargo test --release perf_ -- --ignored --nocapture).
    #[test]
    #[ignore]
    fn perf_link_and_calc() {
        use crate::account::character_link::{link_character, GameIndex};
        use std::time::Instant;
        let home = std::env::var("HOME").unwrap();
        let admin = open(Some(PathBuf::from(&home).join(".local/share/com.exilepanel.admin/exilepanel-admin.db")), "admin").unwrap();
        let src = PathBuf::from(&home).join(".local/share/com.exilepanel.app/exilepanel.db");
        let tmp = std::env::temp_dir().join("exilepanel-perf.db");
        std::fs::copy(&src, &tmp).unwrap();
        let mut app = Connection::open(&tmp).unwrap();
        let cache = crate::timeless::LutCache::default();
        let (game, name) = ("poe2", "SparthaSetsuna");
        let t = Instant::now();
        let saved = crate::account::character::load_character(&app, game, name).unwrap().unwrap();
        eprintln!("load_character {:?}", t.elapsed());
        let t = Instant::now();
        let version = pick_version(&admin, game, false).ok().map(|v| v.0);
        let ix = GameIndex::load(&admin, game, version.clone()).unwrap();
        eprintln!("GameIndex::load {:?}", t.elapsed());
        let t = Instant::now();
        let timeless = version.and_then(|v| crate::timeless::compute(&admin, &cache, game, &v, &saved.data).ok());
        eprintln!("timeless {:?}", t.elapsed());
        let t = Instant::now();
        let tx = app.transaction().unwrap();
        link_character(&tx, &ix, game, &saved.data, timeless.as_ref(), "admin").unwrap();
        tx.commit().unwrap();
        eprintln!("link_character {:?}", t.elapsed());
        for i in 0..2 {
            let t = Instant::now();
            crate::calc::calculate(&app, &admin, game, name, 1).unwrap();
            eprintln!("calculate #{i} {:?}", t.elapsed());
        }
        let t = Instant::now();
        load_tree(&admin, game, false).unwrap();
        eprintln!("load_tree {:?}", t.elapsed());
    }

    // JSON dos comandos da UI pra uma personagem (testar a UI no browser):
    // UI_CHAR=<nome> UI_OUT=<pasta> cargo test dump_ui_json -- --ignored
    #[test]
    #[ignore]
    fn dump_ui_json() {
        let home = std::env::var("HOME").unwrap();
        let name = std::env::var("UI_CHAR").unwrap();
        let out = PathBuf::from(std::env::var("UI_OUT").unwrap());
        let admin = open(Some(PathBuf::from(&home).join(".local/share/com.exilepanel.admin/exilepanel-admin.db")), "admin").unwrap();
        let app = Connection::open(PathBuf::from(&home).join(".local/share/com.exilepanel.app/exilepanel.db")).unwrap();
        let game = "poe2";
        let saved = crate::account::character::load_character(&app, game, &name).unwrap().unwrap();
        std::fs::write(out.join("saved.json"), serde_json::to_string(&saved).unwrap()).unwrap();
        let (_, _, tree) = load_tree(&admin, game, false).unwrap();
        std::fs::write(out.join("tree.json"), serde_json::to_string(&tree).unwrap()).unwrap();
        let cache = crate::timeless::LutCache::default();
        let (version, _) = pick_version(&admin, game, false).unwrap();
        let t = crate::timeless::compute(&admin, &cache, game, &version, &saved.data).unwrap();
        std::fs::write(out.join("timeless.json"), serde_json::to_string(&serde_json::json!({"result": t, "source": "admin"})).unwrap()).unwrap();
        let r = crate::calc::calculate(&app, &admin, game, &name, 1).unwrap();
        std::fs::write(out.join("calc.json"), serde_json::to_string(&serde_json::json!({"result": r, "source": "admin"})).unwrap()).unwrap();
    }

    // Lista supports rejeitadas e notas das skills de cada personagem guardada
    // (cargo test dump_skills -- --ignored --nocapture).
    #[test]
    #[ignore]
    fn dump_skills() {
        let home = std::env::var("HOME").unwrap();
        // ADMIN_DB = outra BD do Admin (ex. cópia com stat lines novas).
        let admin_path = std::env::var("ADMIN_DB").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from(&home).join(".local/share/com.exilepanel.admin/exilepanel-admin.db"));
        let admin = open(Some(admin_path), "admin").unwrap();
        // Cópia (CFG = JSON de Configuração pra CHAR, sem mexer na BD real).
        let tmp = std::env::temp_dir().join("exilepanel-dump.db");
        std::fs::copy(PathBuf::from(&home).join(".local/share/com.exilepanel.app/exilepanel.db"), &tmp).unwrap();
        let mut app = Connection::open(&tmp).unwrap();
        crate::db::migrate(&app).unwrap();
        // POB_CODE=<ficheiro com código/XML do PoB> POB_NAME=<nome>: importa a
        // build (com a Configuração dela) e liga-a, como o botão da tab.
        if let (Ok(path), Ok(name)) = (std::env::var("POB_CODE"), std::env::var("POB_NAME")) {
            use crate::account::character_link::{link_character, GameIndex};
            let xml = crate::account::pob_import::decode(&std::fs::read_to_string(path).unwrap()).unwrap();
            let b = crate::account::pob_import::convert(&xml, &admin, &name).unwrap();
            for n in &b.notes {
                eprintln!("POB nota: {n}");
            }
            crate::account::character::save_character(&app, &b.game, &b.data).unwrap();
            app.execute(
                "INSERT OR REPLACE INTO character_config (game, character, input) VALUES (?1, ?2, ?3)",
                (&b.game, &name, JsonValue::Object(b.config.clone()).to_string()),
            )
            .unwrap();
            let version = pick_version(&admin, &b.game, false).ok().map(|v| v.0);
            let ix = GameIndex::load(&admin, &b.game, version.clone()).unwrap();
            let cache = crate::timeless::LutCache::default();
            let timeless = version.and_then(|v| crate::timeless::compute(&admin, &cache, &b.game, &v, &b.data).ok());
            let tx = app.transaction().unwrap();
            let report = link_character(&tx, &ix, &b.game, &b.data, timeless.as_ref(), "admin").unwrap();
            tx.commit().unwrap();
            eprintln!("POB ligada: {}/{} linhas, {}/{} gems, {}/{} passives; sem stat line: {:?}", report.lines_with_stat, report.lines, report.skills - report.skills_unknown, report.skills, report.passives - report.passives_unknown, report.passives, report.unlinked.iter().take(15).collect::<Vec<_>>());
        }
        // RELINK=1: religa CHAR (ou todas) antes de calcular.
        if std::env::var("RELINK").is_ok() {
            use crate::account::character_link::{link_character, GameIndex};
            let cache = crate::timeless::LutCache::default();
            let only = std::env::var("CHAR").ok();
            let chars: Vec<(String, String)> = app
                .prepare("SELECT game, character FROM character_link_status").unwrap()
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap()
                .map(|r| r.unwrap()).filter(|(_, n): &(String, String)| only.as_ref().is_none_or(|o| o == n)).collect();
            for (game, name) in chars {
                let saved = crate::account::character::load_character(&app, &game, &name).unwrap().unwrap();
                let version = pick_version(&admin, &game, false).ok().map(|v| v.0);
                let ix = GameIndex::load(&admin, &game, version.clone()).unwrap();
                let timeless = version.and_then(|v| crate::timeless::compute(&admin, &cache, &game, &v, &saved.data).ok());
                let tx = app.transaction().unwrap();
                link_character(&tx, &ix, &game, &saved.data, timeless.as_ref(), "admin").unwrap();
                tx.commit().unwrap();
            }
        }
        if let (Ok(ch), Ok(cfg)) = (std::env::var("CHAR"), std::env::var("CFG")) {
            app.execute("INSERT OR REPLACE INTO character_config (game, character, input) SELECT game, name, ?2 FROM characters WHERE name = ?1", (&ch, &cfg)).unwrap();
        }
        let chars: Vec<(String, String)> = app
            .prepare("SELECT game, character FROM character_link_status").unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap()
            .map(|r| r.unwrap()).collect();
        for (game, name) in chars {
            let r = match crate::calc::calculate(&app, &admin, &game, &name, 1) {
                Ok(r) => r,
                Err(e) => { eprintln!("## {game} {name}: ERRO {e}"); continue; }
            };
            eprintln!("## {game} {name}");
            for o in r.config.iter().filter(|o| !o.auto.is_null()) {
                eprintln!("  AUTO {} = {} ({}) user={}", o.var.as_deref().unwrap_or(""), o.auto, o.auto_reason.as_deref().unwrap_or(""), o.user);
            }
            for s in &r.skills {
                let no: Vec<&str> = s.supports.iter().filter(|x| !x.applies).map(|x| x.name.as_str()).collect();
                eprintln!("  [{}] {}{} types={:?}", s.group, s.name, s.part.as_ref().map(|p| format!(" ({p})")).unwrap_or_default(), s.types);
                if !no.is_empty() { eprintln!("     NÃO: {no:?}"); }
                let lv: Vec<String> = s.supports.iter().filter(|x| !x.level_bonus.is_empty()).map(|x| format!("{} nv{}", x.name, x.level)).collect();
                if !lv.is_empty() { eprintln!("     SUP+NV: {lv:?}"); }
                let g = |k: &str| s.stats.get(k).map(|x| format!("{k}={:.1}", x.value)).unwrap_or_default();
                eprintln!("     DMG {} {} {} {} {} {} {}", g("DPS"), g("EffectiveDPS"), g("AverageDamage"), g("EffectiveAverageDamage"), g("HitChance"), g("CritChance"), g("CombinedDPS"));
                eprintln!("     AIL {} {} {} {}", g("BleedDPS"), g("IgniteDPS"), g("PoisonDPS"), g("TotalDot"));
                if let (Ok(want), Ok(ks)) = (std::env::var("SKILL"), std::env::var("SKSTAT")) {
                    if s.name == want {
                        for d in &s.damage { eprintln!("     RANGE {} {}–{}", d.damage_type, d.min, d.max); }
                        for k in ks.split(',') {
                            if let Some(st) = s.stats.get(k) {
                                eprintln!("     SK {k} = {}", st.value);
                                for b in &st.breakdown { eprintln!("        {} {} {}", b.mod_type, b.value, b.source); }
                            }
                        }
                    }
                }
                if let Some(e) = s.stats.get("EffectiveDPS").or(s.stats.get("EffectiveAverageDamage")) {
                    for b in &e.breakdown { eprintln!("        {} {:.2}", b.source, b.value); }
                }
                for n in &s.notes { eprintln!("     nota: {n}"); }
            }
            eprintln!("  ignorados: {}", r.ignored.len());
            if let Ok(k) = std::env::var("STAT") {
                if let Some(st) = r.stats.get(&k) {
                    eprintln!("  STAT {k} = {}", st.value);
                    for b in &st.breakdown { eprintln!("     {} {} {}", b.mod_type, b.value, b.source); }
                }
            }
            let shown: Vec<String> = r.config.iter().filter(|o| o.shown && o.var.is_some())
                .map(|o| format!("{}={}", o.var.as_deref().unwrap(), o.value)).collect();
            eprintln!("  CONFIG ({}): {}", shown.len(), shown.join(" | "));
            for n in &r.notes { eprintln!("  NOTA {n}"); }
            for i in &r.ignored { eprintln!("  IGN\t{}\t{}\t{}", i.reason, i.source, i.text); }
        }
    }

    #[test]
    fn base_version_strips_variant() {
        assert_eq!(base_version("3_29_ruthless"), "3_29");
        assert_eq!(base_version("0_5"), "0_5");
    }

    // Lê o pacote do repo, se existir e tiver a árvore.
    #[test]
    fn loads_tree_from_repo_pack() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(PACK_FILE);
        let Ok(conn) = open(path.exists().then_some(path), "pacote") else {
            eprintln!("sem pacote no formato {PACK_FORMAT} — teste saltado");
            return;
        };
        for game in ["poe1", "poe2"] {
            let Ok((version, _, tree)) = load_tree(&conn, game, false) else {
                continue;
            };
            assert!(
                tree.nodes.len() > 2500,
                "{game}: {} nodes",
                tree.nodes.len()
            );
            assert!(!version.contains("ruthless"));
        }
    }
}
