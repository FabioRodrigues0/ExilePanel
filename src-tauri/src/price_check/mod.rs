pub mod focus;
pub mod parser;
pub mod stats_db;
pub mod trade;

use crate::QUICK_CHECK_WINDOW;
use parser::{looks_like_item_text, parse_item_text, ParsedItem};
use std::sync::Mutex;
use std::{thread, time::Duration};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_clipboard_manager::ClipboardExt;
use trade::{IlvlFilterInput, PriceListing, StatFilterInput};

pub const ITEM_PARSED_EVENT: &str = "price-check://item-parsed";
pub const PRICE_FETCHED_EVENT: &str = "price-check://price-fetched";
// Ponto 2: delta do item vs o equipado na build aberta (verde/vermelho).
pub const BUILD_DELTA_EVENT: &str = "price-check://build-delta";

const POLL_INTERVAL: Duration = Duration::from_millis(25);
const POLL_TRIES: u32 = 20; // ~500ms budget, igual ao poll da app de referência

pub struct PriceCheckState {
    http_client: reqwest::Client,
    // League ativa, configurável em Settings — arranca com a do settings.json
    // (ver settings.rs), trocável em runtime sem reiniciar a app.
    pub league: Mutex<String>,
    // "poe1" | "poe2" — jogo ativo, também configurável em Settings. Afeta
    // que host/path da trade API é usado (trade vs trade2, ver trade.rs) e
    // que ligas aparecem no picker. Stash (account/stash.rs) não depende
    // disto — GET /stash/{league} é o mesmo request pros dois jogos, só que
    // só devolve dados reais pra ligas PoE1 (API oficial da GGG é PoE1-only,
    // ver SPEC.md M7).
    pub game: Mutex<String>,
    // Price check ligado? (toggle em Settings). Desligado = o watcher do
    // clipboard e o hotkey não fazem nada. Arranca com o do settings.json.
    pub enabled: std::sync::atomic::AtomicBool,
    // Build aberta no momento (ponto 2): a janela de price check é um overlay
    // separado e não conhece o equipamento/skills da personagem — a tab Build
    // regista aqui a personagem aberta, o weapon set e a skill fixada (pin) pra
    // o price check poder comparar o item com o equipado. `None` = sem build
    // aberta → o price check só mostra preço, sem delta.
    pub active_build: Mutex<Option<ActiveBuild>>,
    // Cache dos preços poe.ninja (exchange+item overview) por (jogo, liga), TTL
    // curto — partilhado pelo sell-finder e pelo valor da conta pra não re-bater
    // a economia (~20 GETs) a cada avaliação. Ver account/pricing.rs.
    pub ninja_cache: crate::account::pricing::NinjaCache,
}

#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct ActiveBuild {
    pub character: String,
    pub weapon_set: i64,
    // Skill de referência (pin). None = usa a de maior DPS.
    pub skill_group: Option<i64>,
    pub skill_name: Option<String>,
    pub skill_part: Option<String>,
}

impl PriceCheckState {
    pub fn new(league: String, game: String, enabled: bool) -> Self {
        Self {
            http_client: reqwest::Client::new(),
            league: Mutex::new(league),
            game: Mutex::new(game),
            enabled: std::sync::atomic::AtomicBool::new(enabled),
            active_build: Mutex::new(None),
            ninja_cache: crate::account::pricing::new_cache(),
        }
    }

    pub fn http_client(&self) -> reqwest::Client {
        self.http_client.clone()
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled.load(std::sync::atomic::Ordering::Relaxed)
    }
}

/// A tab Build regista a personagem aberta + a skill fixada (pin) pra o price
/// check comparar o item com o equipado. Chamado ao abrir a build e ao
/// fixar/desafixar uma skill.
#[tauri::command]
pub fn set_active_build(
    app: AppHandle,
    character: String,
    weapon_set: Option<i64>,
    skill_group: Option<i64>,
    skill_name: Option<String>,
    skill_part: Option<String>,
) {
    let st = app.state::<PriceCheckState>();
    *st.active_build.lock().unwrap() = Some(ActiveBuild {
        character,
        weapon_set: weapon_set.unwrap_or(1),
        skill_group,
        skill_name,
        skill_part,
    });
}

/// Build fechada / sem skill fixada → price check volta a só preço.
#[tauri::command]
pub fn clear_active_build(app: AppHandle) {
    *app.state::<PriceCheckState>().active_build.lock().unwrap() = None;
}

#[tauri::command]
pub fn get_active_build(app: AppHandle) -> Option<ActiveBuild> {
    app.state::<PriceCheckState>().active_build.lock().unwrap().clone()
}

// Escrito no clipboard depois de consumir um item — garante que repetir o
// Ctrl+C no MESMO item (texto idêntico) dispara outra vez: sem isto, o texto
// ficava lá igual pra sempre e nunca mais "mudava" pro watcher reagir de novo.
const CONSUMED_MARKER: &str = "[ExilePanel — pronto para novo item]";

fn mark_consumed(app: &AppHandle) {
    let _ = app.clipboard().write_text(CONSUMED_MARKER.to_string());
}

fn read_clipboard_text(app: &AppHandle) -> Result<String, String> {
    app.clipboard()
        .read_text()
        .map_err(|e| format!("clipboard read failed: {e}"))
}

// Botão manual não tem noção de "último servido" (o user pode legitimamente
// querer testar o mesmo item outra vez) — só espera que apareça QUALQUER
// texto com cara de item, mesmo poll do hotkey mas sem o guard de "diferente".
// Sem isto, um clique logo a seguir ao Ctrl+C caía no mesmo erro que o hotkey
// tinha antes do fix (clipboard ainda não tinha chegado, lia vazio/velho).
fn wait_for_any_item_clipboard(app: &AppHandle) -> Result<String, String> {
    for _ in 0..POLL_TRIES {
        let text = read_clipboard_text(app)?;
        if looks_like_item_text(&text) {
            return Ok(text);
        }
        thread::sleep(POLL_INTERVAL);
    }
    // Sem texto de item no clipboard — devolve erro em vez do conteúdo. Antes
    // devolvia o último texto visto (não-item) e o parser falhava logando-o
    // (`raw: ...`): isso despejava QUALQUER coisa no clipboard (passwords,
    // chaves) no log. Agora só texto com markers de item chega ao parser.
    Err("nenhum item no clipboard — copia um item do jogo (Ctrl+C sobre ele) e tenta outra vez".into())
}

async fn fetch_price(app: &AppHandle, parsed: &ParsedItem) -> Result<Vec<PriceListing>, String> {
    let state = app.state::<PriceCheckState>();
    let client = state.http_client();
    let league = state.league.lock().unwrap().clone();
    let game = state.game.lock().unwrap().clone();
    trade::search_item_price(&client, &league, &game, parsed).await
}

// Refino via checkboxes de stat (quick-check.js) — o frontend já guarda
// item_type + id/value de cada mod (vieram no evento item-parsed), então o
// comando é stateless: não depende de "último item" nenhum no lado Rust.
#[tauri::command]
pub async fn search_by_stats(
    app: AppHandle,
    item_type: Option<String>,
    stats: Vec<StatFilterInput>,
    ilvl: Option<IlvlFilterInput>,
    sockets: Option<trade::SocketFilterInput>,
) -> Result<Vec<PriceListing>, String> {
    let state = app.state::<PriceCheckState>();
    let client = state.http_client();
    let league = state.league.lock().unwrap().clone();
    let game = state.game.lock().unwrap().clone();
    trade::search_item_price_with_stats(
        &client,
        &league,
        &game,
        item_type.as_deref(),
        &stats,
        ilvl.as_ref(),
        sockets.as_ref(),
    )
    .await
}

#[tauri::command]
pub async fn quick_check_from_clipboard(app: AppHandle) -> Result<serde_json::Value, String> {
    let text = wait_for_any_item_clipboard(&app)?;
    mark_consumed(&app);
    let game = app.state::<PriceCheckState>().game.lock().unwrap().clone();
    let parsed = parse_item_text(&text, &game)?;
    println!("[price-check] parsed item: {parsed:?}");

    let listings = fetch_price(&app, &parsed).await;
    Ok(serde_json::json!({
        "item": parsed,
        "listings": listings.as_ref().ok(),
        "price_error": listings.err(),
    }))
}

// Mostra o item já parseado na janela quick-check e dispara a busca de preço
// à parte (rede, mais lento — item aparece já, preço chega a seguir por um
// 2o evento). Chamado tanto pelo watcher de clipboard como pelo hotkey manual.
fn show_parsed_item(app: &AppHandle, parse_result: Result<ParsedItem, String>) {
    match &parse_result {
        Ok(parsed) => println!("[price-check] parsed item: {parsed:?}"),
        Err(e) => eprintln!("[price-check] clipboard parse failed: {e}"),
    }

    let payload = match &parse_result {
        Ok(parsed) => serde_json::to_value(parsed).unwrap_or_default(),
        Err(e) => serde_json::json!({ "error": e }),
    };
    let _ = app.emit(ITEM_PARSED_EVENT, payload);

    // hide+show força remap da janela — garante que reaparece por cima do
    // jogo mesmo que já estivesse aberta (só "show()" é no-op se já visível
    // e não a traz de volta pra cima).
    if let Some(window) = app.get_webview_window(QUICK_CHECK_WINDOW) {
        let _ = window.hide();
        let _ = window.show();
        let _ = window.set_always_on_top(true);
    }

    // Auto-hide agora é responsabilidade do JS da própria janela (ver
    // quick-check.js) — reinicia o timer a cada item-parsed e pausa enquanto
    // o rato está em cima, pra dar tempo de ler sem fechar a meio.

    if let Ok(parsed) = parse_result {
        // Ponto 2: se houver uma build aberta (registada pela tab Build),
        // calcula o delta do item vs o equipado e emite-o. Calc é síncrono e
        // pesado (~260ms) → thread própria, pra não bloquear o fetch de preço.
        if app.state::<PriceCheckState>().active_build.lock().unwrap().is_some() {
            let app_delta = app.clone();
            let parsed_delta = parsed.clone();
            std::thread::spawn(move || {
                let payload = match crate::gamedata::item_delta_from_parsed(
                    &app_delta, &parsed_delta, None, None, None, None, None, None,
                ) {
                    Ok(d) => serde_json::to_value(d).unwrap_or_default(),
                    Err(e) => serde_json::json!({ "error": e }),
                };
                let _ = app_delta.emit(BUILD_DELTA_EVENT, payload);
            });
        }
        let app_handle = app.clone();
        tauri::async_runtime::spawn(async move {
            let listings = fetch_price(&app_handle, &parsed).await;
            let payload = match &listings {
                Ok(listings) => serde_json::json!({ "listings": listings }),
                Err(e) => serde_json::json!({ "error": e }),
            };
            let _ = app_handle.emit(PRICE_FETCHED_EVENT, payload);
        });
    }
}

const WATCH_POLL_INTERVAL: Duration = Duration::from_millis(150);

// Sem hotkey nenhum: o próprio Ctrl+C que o jogador já faz pra ler o item
// (hover + Ctrl+C, o gesto nativo do jogo) É o gatilho. Vigia o clipboard em
// background e mostra o preço sozinho assim que aparece texto de item novo —
// mesma técnica do Exiled Exchange 2 (o overlay PoE2 mais usado em Linux):
// eles também não sintetizam Ctrl+C, só leem o clipboard reativamente. Isto
// evita de vez toda a saga xdotool/ydotool/uinput (nenhuma sintetiza fiável
// no PoE2 — ver focus.rs) porque não precisa sintetizar nada.
pub fn start_clipboard_watcher(app: AppHandle) {
    thread::spawn(move || {
        // Se já houver texto de item no clipboard ao arrancar (sessão
        // anterior), consome-o já — evita disparar a janela no arranque,
        // antes de qualquer Ctrl+C novo. Conteúdo não-item fica intocado.
        if let Ok(text) = read_clipboard_text(&app) {
            if looks_like_item_text(&text) {
                mark_consumed(&app);
            }
        }

        loop {
            thread::sleep(WATCH_POLL_INTERVAL);
            // Price check desligado em Settings → não reage ao clipboard.
            if !app.state::<PriceCheckState>().is_enabled() {
                continue;
            }
            let Ok(text) = read_clipboard_text(&app) else {
                continue;
            };
            if !looks_like_item_text(&text) {
                continue;
            }

            // Consome já, antes de parsear/mostrar — liberta o clipboard pra
            // um Ctrl+C seguinte (mesmo item ou outro) já ser detetado como
            // "novo" da próxima vez, em vez de comparar contra o texto
            // anterior (isso impedia repetir o MESMO item de propósito).
            mark_consumed(&app);
            let game = app.state::<PriceCheckState>().game.lock().unwrap().clone();
            let parse_result = parse_item_text(&text, &game);
            show_parsed_item(&app, parse_result);
        }
    });
}

// Hotkey manual (Alt+D) — fallback pra forçar um recheck (ex.: re-tentar se o
// watcher perdeu a janela de poll por algum motivo).
pub fn handle_hotkey(app: &AppHandle) {
    // Price check desligado em Settings → hotkey não faz nada.
    if !app.state::<PriceCheckState>().is_enabled() {
        return;
    }
    let clipboard_result = wait_for_any_item_clipboard(app);
    if clipboard_result.is_ok() {
        mark_consumed(app);
    }
    let game = app.state::<PriceCheckState>().game.lock().unwrap().clone();
    let parse_result = clipboard_result.and_then(|text| parse_item_text(&text, &game));

    let parse_result = parse_result.map_err(|e| match focus::game_has_focus() {
        Some(false) => format!(
            "{e}\n[dica] jogo sem foco no momento do hotkey — clica no jogo, faz Ctrl+C sobre o item, depois tenta o hotkey outra vez"
        ),
        Some(true) => e,
        None => e,
    });

    show_parsed_item(app, parse_result);
}
