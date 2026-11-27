pub mod cli;
mod account;
mod calc;
mod db;
mod gamedata;
mod logs;
mod pob;
mod price_check;
mod settings;
mod timeless;

use std::{str::FromStr, sync::Mutex};
use tauri::{Manager, WebviewUrl, WebviewWindowBuilder};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};

pub const QUICK_CHECK_WINDOW: &str = "quick-check";

// Hotkey do quick-check é configurável em Settings — o handler do plugin
// (registado 1x na construção do Builder, antes de existir AppHandle/settings
// carregadas) consulta este estado em runtime em vez de comparar contra uma
// Shortcut fixa, pra `settings::set_hotkey` conseguir trocá-la sem reiniciar
// a app (unregister da antiga + register da nova).
pub struct HotkeyState {
    pub current: Mutex<Shortcut>,
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // Tentámos registar o próprio Ctrl+C como hotkey global (2026-09-07) pra
    // fugir ao 2o key — falhou: XGrabKey no X11 usa owner_events=false (ver
    // global-hotkey crate, platform_impl/x11/mod.rs), que é grab EXCLUSIVO —
    // a tecla nunca chega ao jogo, o Ctrl+C do jogo deixa de copiar nada.
    // Confirmado o mesmo problema no código da app de referência
    // (reference/poe2-currency-overlay-src/main.js): em GNOME Wayland a
    // síntese de Ctrl+C (xdotool E uiohook) também falha lá, e o fallback
    // deles é ler o que o user já copiou manualmente — exatamente o nosso
    // fluxo. A diferença real é o hotkey deles ser F6 (tecla livre, sem
    // colidir com nada do jogo/sistema). Ctrl+D colidia com algo (abria
    // "Remote Desktop" a meio de sessão) — default agora é Alt+D, mas
    // configurável em Settings se colidir de novo (ver settings.rs).

    // tokio-metrics: amostra o runtime do Tauri a cada 1s → JSONL p/ análise
    // offline (perf do calc). Só em debug. Ficheiro: $EXILEPANEL_METRICS ou
    // /tmp/exilepanel-metrics.jsonl. handle() cria/obtém o runtime global que
    // o próprio Builder usa, portanto mede o runtime real da app.
    #[cfg(debug_assertions)]
    {
        use std::io::Write;
        let rt = tauri::async_runtime::handle().inner().clone();
        let path = std::env::var("EXILEPANEL_METRICS")
            .unwrap_or_else(|_| "/tmp/exilepanel-metrics.jsonl".to_string());
        log::info!("[metrics] tokio-metrics 1s → {path}");
        std::thread::spawn(move || {
            let monitor = tokio_metrics::RuntimeMonitor::new(&rt);
            let mut f = match std::fs::File::create(&path) {
                Ok(f) => f,
                Err(e) => {
                    eprintln!("[metrics] falhou criar {path}: {e}");
                    return;
                }
            };
            for m in monitor.intervals() {
                let line = serde_json::json!({
                    "ts_ms": std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_millis())
                        .unwrap_or(0),
                    "elapsed_ms": m.elapsed.as_secs_f64() * 1000.0,
                    "workers": m.workers_count,
                    "total_polls": m.total_polls_count,
                    "busy_ms": m.total_busy_duration.as_secs_f64() * 1000.0,
                    "busy_ratio": m.busy_ratio(),
                    "live_tasks": m.live_tasks_count,
                    "local_schedules": m.total_local_schedule_count,
                    "remote_schedules": m.num_remote_schedules,
                    "mean_poll_us": m.mean_poll_duration.as_secs_f64() * 1e6,
                    "global_queue_depth": m.global_queue_depth,
                    "steals": m.total_steal_count,
                    "overflows": m.total_overflow_count,
                });
                let _ = writeln!(f, "{line}");
                let _ = f.flush();
                std::thread::sleep(std::time::Duration::from_secs(1));
            }
        });
    }

    tauri::Builder::default()
        // Arte da passive tree (ver gamedata::serve) — imagens por URL pro canvas.
        .register_asynchronous_uri_scheme_protocol("gamedata", |ctx, request, responder| {
            let app = ctx.app_handle().clone();
            let path = request.uri().path().to_string();
            std::thread::spawn(move || {
                let response = match gamedata::serve(&app, &path) {
                    Ok((bytes, mime)) => tauri::http::Response::builder()
                        .header("Content-Type", mime)
                        .header("Cache-Control", "max-age=86400")
                        .header("Access-Control-Allow-Origin", "*")
                        .body(bytes),
                    Err(e) => tauri::http::Response::builder()
                        .status(404)
                        .body(e.into_bytes()),
                };
                responder.respond(response.unwrap());
            });
        })
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(move |app, shortcut, event| {
                    let hotkey_state = app.state::<HotkeyState>();
                    let is_current = *shortcut == *hotkey_state.current.lock().unwrap();
                    if is_current && event.state() == ShortcutState::Pressed {
                        price_check::handle_hotkey(app);
                    }
                })
                .build(),
        )
        .invoke_handler(tauri::generate_handler![
            price_check::quick_check_from_clipboard,
            price_check::search_by_stats,
            price_check::set_active_build,
            price_check::clear_active_build,
            price_check::get_active_build,
            settings::get_settings,
            settings::set_language,
            settings::list_leagues,
            settings::set_league,
            settings::set_hotkey,
            settings::set_game,
            settings::set_price_check_enabled,
            account::account_login,
            account::account_logout,
            account::account_status,
            account::list_stash_tabs,
            account::get_stash_tab,
            account::get_priced_stash_tab,
            account::get_currency_value,
            account::evaluate_tab_for_sale,
            account::stash_upgrades,
            account::save_item_price_check,
            account::save_listing_price_check,
            account::get_value_history,
            account::get_latest_snapshot,
            account::list_account_characters,
            account::import_character,
            account::import_pob_build,
            account::list_saved_characters,
            account::get_saved_character,
            account::delete_saved_character,
            account::relink_character,
            account::relink_all_characters,
            account::get_character_link_status,
            gamedata::get_passive_tree,
            gamedata::get_character_timeless,
            gamedata::calculate_character,
            gamedata::get_gem_lines,
            gamedata::source_contribution,
            gamedata::price_check_item_delta,
            gamedata::node_power,
            gamedata::rune_lines,
            gamedata::node_power_scan,
            gamedata::node_power_scan_cancel,
            gamedata::set_character_config,
            pob::pob_status,
            pob::pob_load_build_xml,
            pob::pob_load_character,
            pob::pob_stats,
            pob::pob_tree_power,
            pob::pob_node_power,
            pob::pob_node_power_batch,
            pob::pob_node_power_scan,
            pob::pob_source_contribution,
            logs::log_client_error,
            logs::list_error_logs,
            logs::clear_error_logs,
            logs::count_error_logs
        ])
        .setup(move |app| {
            // BD do user (histórico de valor da conta, ver db.rs) — separada da BD
            // de dados de jogo do ExilePanelAdmin. Abrir/migrar antes do resto do
            // setup, nada mais depende dela mas falhar cedo é mais claro.
            let conn = db::open(&app.handle()).expect("falha a abrir/migrar a BD do ExilePanel");
            app.manage(db::DbState(Mutex::new(conn)));
            app.manage(gamedata::GameDataState::default());
            app.manage(gamedata::BaseCache::default());
            app.manage(timeless::LutCache::default());
            // Motor PoB2 embutido (andaime) — aquece em background p/ o 1º
            // cálculo não pagar o boot (~2s). Ver src/pob.rs.
            app.manage(pob::PobEngine::default());
            pob::warm(&app.handle());

            // Settings carregadas do disco (fallback pro default se 1a vez a
            // correr) antes de gerir os estados que dependem delas — league ativa
            // do price-check e a hotkey do quick-check.
            let loaded_settings = settings::load(&app.handle());
            app.manage(price_check::PriceCheckState::new(
                loaded_settings.league.clone(),
                loaded_settings.game.clone(),
                loaded_settings.price_check_enabled,
            ));

            let initial_shortcut =
                Shortcut::from_str(&loaded_settings.hotkey).unwrap_or_else(|e| {
                    log::warn!(
                        "hotkey guardada '{}' inválida ({e}), a usar default {}",
                        loaded_settings.hotkey,
                        settings::DEFAULT_HOTKEY
                    );
                    Shortcut::from_str(settings::DEFAULT_HOTKEY)
                        .expect("default hotkey sempre válida")
                });
            app.manage(HotkeyState {
                current: Mutex::new(initial_shortcut),
            });
            if cfg!(debug_assertions) {
                app.handle().plugin(
                    tauri_plugin_log::Builder::default()
                        .level(log::LevelFilter::Info)
                        .build(),
                )?;
            }
            app.global_shortcut().register(initial_shortcut)?;

            // Fluxo principal: sem sintetizar Ctrl+C nenhum (xdotool/ydotool/uinput
            // todos falharam ou são disruptivos no PoE2, ver focus.rs) — vigia o
            // clipboard e mostra o preço no instante em que aparece um item novo.
            // O hotkey Alt+D fica só como fallback manual (recheck/repeat).
            price_check::start_clipboard_watcher(app.handle().clone());

            // Janela separada always-on-top, escondida até ao 1o hotkey — evita
            // alt-tab pra ver o resultado (era o problema original do M5).
            //
            // Tamanho antigo (360x420) ficava bem alinhado com o jogo à esquerda —
            // user pediu pra crescer sem mexer nesse alinhamento. `.center()`
            // recalcularia o centro pro tamanho novo (empurrava a borda esquerda
            // pra fora), por isso calculamos aqui a posição que o antigo tamanho
            // centrado teria (mesmo canto superior-esquerdo) e usamos `.position`
            // com o tamanho novo — só cresce pra baixo/direita.
            const OLD_WIDTH: f64 = 360.0;
            const OLD_HEIGHT: f64 = 420.0;
            const NEW_WIDTH: f64 = 475.0;
            const NEW_HEIGHT: f64 = 575.0;
            let (pos_x, pos_y) = app
                .primary_monitor()
                .ok()
                .flatten()
                .map(|monitor| {
                    let scale = monitor.scale_factor();
                    let screen_w = monitor.size().width as f64 / scale;
                    let screen_h = monitor.size().height as f64 / scale;
                    ((screen_w - OLD_WIDTH) / 2.0, (screen_h - OLD_HEIGHT) / 2.0)
                })
                .unwrap_or((100.0, 100.0));

            WebviewWindowBuilder::new(
                app,
                QUICK_CHECK_WINDOW,
                WebviewUrl::App("pages/quick-check.html".into()),
            )
            .title("ExilePanel — Quick Check")
            .inner_size(NEW_WIDTH, NEW_HEIGHT)
            .position(pos_x, pos_y)
            .always_on_top(true)
            .decorations(false)
            .skip_taskbar(true)
            .resizable(false)
            .transparent(true)
            .visible(false)
            .focused(false)
            .build()?;

            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
