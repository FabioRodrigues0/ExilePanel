use serde::{Deserialize, Serialize};
use std::{fs, path::Path};

pub const DEFAULT_HOTKEY: &str = "Alt+D";
pub const SETTINGS_FILE: &str = "settings.json";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppSettings {
    pub league: String,
    pub hotkey: String,
    #[serde(default = "default_game")]
    pub game: String,
    #[serde(default = "default_price_check_enabled")]
    pub price_check_enabled: bool,
    #[serde(default = "default_language")]
    pub language: String,
    // Liga lembrada por jogo: trocar de jogo repõe a liga desse jogo (uma liga
    // PoE1 não deve ficar ativa em PoE2 e vice-versa). `league` continua a ser a
    // liga ATIVA (lida pelo resto do código e pelo src-tauri).
    #[serde(default)]
    pub league_poe1: String,
    #[serde(default)]
    pub league_poe2: String,
}

impl AppSettings {
    /// Liga guardada do jogo dado.
    fn league_for(&self, game: &str) -> &str {
        if game == "poe1" {
            &self.league_poe1
        } else {
            &self.league_poe2
        }
    }

    /// Troca o jogo ativo, lembrando a liga de cada jogo: grava a liga atual no
    /// jogo que sai e repõe a liga do jogo que entra (vazia se nunca definida —
    /// nunca reaproveita a liga do outro jogo).
    pub fn switch_game(&mut self, new_game: &str) {
        if self.game == new_game {
            return;
        }
        if self.game == "poe1" {
            self.league_poe1 = self.league.clone();
        } else {
            self.league_poe2 = self.league.clone();
        }
        self.game = new_game.to_string();
        self.league = self.league_for(new_game).to_string();
    }

    /// Migração suave: se ainda não há liga por-jogo mas existe `league`, guarda-a
    /// no jogo atual (não perde a liga que já estava configurada).
    pub fn seed_per_game_league(&mut self) {
        if self.league_poe1.is_empty() && self.league_poe2.is_empty() && !self.league.is_empty() {
            if self.game == "poe1" {
                self.league_poe1 = self.league.clone();
            } else {
                self.league_poe2 = self.league.clone();
            }
        }
    }
}

fn default_language() -> String {
    "en".to_string()
}

fn default_game() -> String {
    crate::price_check::trade::DEFAULT_GAME.to_string()
}

fn default_price_check_enabled() -> bool {
    true
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            league: crate::price_check::trade::DEFAULT_LEAGUE.to_string(),
            hotkey: DEFAULT_HOTKEY.to_string(),
            game: default_game(),
            price_check_enabled: true,
            language: default_language(),
            league_poe1: String::new(),
            league_poe2: String::new(),
        }
    }
}

pub fn load_from_path(path: impl AsRef<Path>) -> AppSettings {
    let mut s: AppSettings = fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default();
    s.seed_per_game_league();
    s
}

pub fn save_to_path(path: impl AsRef<Path>, settings: &AppSettings) -> Result<(), String> {
    let path = path.as_ref();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let raw = serde_json::to_string_pretty(settings).map_err(|e| e.to_string())?;
    fs::write(path, raw).map_err(|e| e.to_string())
}
