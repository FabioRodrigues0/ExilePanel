// Settings core: league ativa + hotkey do quick-check, persistidos em JSON
// (`<app_config_dir>/settings.json`) via std::fs — sem plugin extra, só
// backend Rust, o frontend nunca lê/escreve o ficheiro diretamente.
use serde::{Deserialize, Serialize};
use std::{fs, path::PathBuf, str::FromStr};
use tauri::{AppHandle, Manager};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut};

use crate::price_check::{trade, PriceCheckState};
use crate::HotkeyState;

pub const DEFAULT_HOTKEY: &str = "Alt+D";
const SETTINGS_FILE: &str = "settings.json";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppSettings {
    pub league: String,
    pub hotkey: String,
    // "poe1" | "poe2" — jogo ativo, afeta trade API (trade vs trade2, ver
    // trade.rs) e o picker de leagues. Default poe2 (settings antigas sem
    // este campo caem aqui via serde default).
    #[serde(default = "default_game")]
    pub game: String,
    // Price check ligado? (toggle em Settings → secção Price Check). Settings
    // antigas sem este campo caem em `true` (comportamento de sempre).
    #[serde(default = "default_price_check_enabled")]
    pub price_check_enabled: bool,
    /// Língua da interface: "en" (omissão) ou "pt".
    #[serde(default = "default_language")]
    pub language: String,
}

fn default_language() -> String {
    "en".to_string()
}

fn default_game() -> String {
    trade::DEFAULT_GAME.to_string()
}

fn default_price_check_enabled() -> bool {
    true
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            league: trade::DEFAULT_LEAGUE.to_string(),
            hotkey: DEFAULT_HOTKEY.to_string(),
            game: default_game(),
            price_check_enabled: true,
            language: default_language(),
        }
    }
}

fn settings_path(app: &AppHandle) -> Result<PathBuf, String> {
    let dir = app
        .path()
        .app_config_dir()
        .map_err(|e| format!("config dir indisponível: {e}"))?;
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir.join(SETTINGS_FILE))
}

// Lê do disco com fallback silencioso pro default (1a vez a correr, ficheiro
// corrompido, etc — settings nunca devem impedir a app de arrancar).
pub fn load(app: &AppHandle) -> AppSettings {
    settings_path(app)
        .ok()
        .and_then(|path| fs::read_to_string(path).ok())
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

fn save(app: &AppHandle, settings: &AppSettings) -> Result<(), String> {
    let path = settings_path(app)?;
    let raw = serde_json::to_string_pretty(settings).map_err(|e| e.to_string())?;
    fs::write(path, raw).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn get_settings(app: AppHandle) -> AppSettings {
    load(&app)
}

#[tauri::command]
pub async fn list_leagues(app: AppHandle) -> Result<Vec<trade::LeagueInfo>, String> {
    let state = app.state::<PriceCheckState>();
    let client = state.http_client();
    let game = state.game.lock().unwrap().clone();
    trade::list_leagues(&client, &game).await
}

#[tauri::command]
pub fn set_league(app: AppHandle, league: String) -> Result<AppSettings, String> {
    if league.trim().is_empty() {
        return Err("league vazia".into());
    }

    let state = app.state::<PriceCheckState>();
    *state.league.lock().unwrap() = league.clone();

    let mut settings = load(&app);
    settings.league = league;
    save(&app, &settings)?;
    Ok(settings)
}

// Troca o jogo ativo (trade vs trade2, ver trade.rs) — não mexe na league
// guardada, o frontend faz `list_leagues` outra vez depois disto e o user
// escolhe/guarda a league certa pro jogo novo (não dá pra adivinhar qual
// era a "equivalente" na liga anterior).
#[tauri::command]
pub fn set_game(app: AppHandle, game: String) -> Result<AppSettings, String> {
    let game = if game == "poe1" {
        "poe1".to_string()
    } else {
        "poe2".to_string()
    };

    let state = app.state::<PriceCheckState>();
    *state.game.lock().unwrap() = game.clone();

    let mut settings = load(&app);
    settings.game = game;
    save(&app, &settings)?;
    Ok(settings)
}

// Liga/desliga o price check em runtime (watcher do clipboard + hotkey). O
// hotkey continua registado; é o handler que não faz nada quando desligado
// (ver price_check::handle_hotkey / start_clipboard_watcher).
#[tauri::command]
pub fn set_language(app: AppHandle, language: String) -> Result<AppSettings, String> {
    let mut settings = load(&app);
    settings.language = if language == "pt" { "pt".into() } else { "en".into() };
    save(&app, &settings)?;
    Ok(settings)
}

#[tauri::command]
pub fn set_price_check_enabled(app: AppHandle, enabled: bool) -> Result<AppSettings, String> {
    app.state::<PriceCheckState>()
        .enabled
        .store(enabled, std::sync::atomic::Ordering::Relaxed);

    let mut settings = load(&app);
    settings.price_check_enabled = enabled;
    save(&app, &settings)?;
    Ok(settings)
}

// Troca a hotkey global em runtime: desregista a atual, regista a nova — se
// o registo da nova falhar (ex.: combinação já usada pelo sistema), volta a
// registar a antiga em vez de deixar a app sem hotkey nenhum.
#[tauri::command]
pub fn set_hotkey(app: AppHandle, combo: String) -> Result<AppSettings, String> {
    let new_shortcut =
        Shortcut::from_str(combo.trim()).map_err(|e| format!("combinação inválida: {e}"))?;

    let hotkey_state = app.state::<HotkeyState>();
    let mut current = hotkey_state.current.lock().unwrap();

    if new_shortcut == *current {
        drop(current);
        let mut settings = load(&app);
        settings.hotkey = combo;
        save(&app, &settings)?;
        return Ok(settings);
    }

    let manager = app.global_shortcut();
    manager
        .unregister(*current)
        .map_err(|e| format!("falha ao largar hotkey antiga: {e}"))?;

    if let Err(e) = manager.register(new_shortcut) {
        let _ = manager.register(*current); // não fica sem hotkey nenhum
        return Err(format!("falha ao registar hotkey nova: {e}"));
    }

    *current = new_shortcut;
    drop(current);

    let mut settings = load(&app);
    settings.hotkey = combo;
    save(&app, &settings)?;
    Ok(settings)
}
