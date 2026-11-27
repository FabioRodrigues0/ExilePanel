// Settings: league ativa + hotkey do quick-check — wrapper Tauri sobre `core::settings`.
use std::{fs, path::PathBuf, str::FromStr};
use tauri::{AppHandle, Manager};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut};

pub use core::settings::{AppSettings, DEFAULT_HOTKEY, SETTINGS_FILE};
use crate::price_check::{trade, PriceCheckState};
use crate::HotkeyState;

fn settings_path(app: &AppHandle) -> Result<PathBuf, String> {
    let dir = app
        .path()
        .app_config_dir()
        .map_err(|e| format!("config dir indisponível: {e}"))?;
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir.join(SETTINGS_FILE))
}

pub fn load(app: &AppHandle) -> AppSettings {
    settings_path(app)
        .ok()
        .map(core::settings::load_from_path)
        .unwrap_or_default()
}

fn save(app: &AppHandle, settings: &AppSettings) -> Result<(), String> {
    let path = settings_path(app)?;
    core::settings::save_to_path(path, settings)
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
    let mut current = load(&app);
    current.league = league.clone();
    save(&app, &current)?;
    *app.state::<PriceCheckState>().league.lock().unwrap() = league;
    Ok(current)
}

#[tauri::command]
pub fn set_language(app: AppHandle, language: String) -> Result<AppSettings, String> {
    let mut current = load(&app);
    current.language = language;
    save(&app, &current)?;
    Ok(current)
}

#[tauri::command]
pub fn set_game(app: AppHandle, game: String) -> Result<AppSettings, String> {
    let game = game.to_lowercase();
    if game != "poe1" && game != "poe2" {
        return Err("jogo inválido (usa 'poe1' ou 'poe2')".into());
    }
    let mut current = load(&app);
    current.game = game.clone();
    save(&app, &current)?;
    *app.state::<PriceCheckState>().game.lock().unwrap() = game;
    Ok(current)
}

#[tauri::command]
pub fn set_price_check_enabled(app: AppHandle, enabled: bool) -> Result<AppSettings, String> {
    let mut current = load(&app);
    current.price_check_enabled = enabled;
    save(&app, &current)?;
    app.state::<PriceCheckState>()
        .enabled
        .store(enabled, std::sync::atomic::Ordering::Relaxed);
    Ok(current)
}

#[tauri::command]
pub fn set_hotkey(app: AppHandle, hotkey: String) -> Result<AppSettings, String> {
    let new_shortcut = Shortcut::from_str(&hotkey)
        .map_err(|e| format!("combinação de teclas inválida: {e}"))?;

    let hotkey_state = app.state::<HotkeyState>();
    let mut guard = hotkey_state.current.lock().unwrap();
    let old_shortcut = *guard;

    if old_shortcut == new_shortcut {
        return Ok(load(&app));
    }

    let gs = app.global_shortcut();
    let _ = gs.unregister(old_shortcut);
    gs.register(new_shortcut).map_err(|e| {
        let _ = gs.register(old_shortcut);
        format!("não foi possível registar o atalho (já em uso por outra app?): {e}")
    })?;

    *guard = new_shortcut;
    let mut current = load(&app);
    current.hotkey = hotkey;
    save(&app, &current)?;
    Ok(current)
}
