use serde::{Deserialize, Serialize};
use std::{collections::HashMap, fs, path::Path};

use crate::account::upgrades::UpgradeRules;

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
    /// Skill principal escolhida pelo user, por personagem (chave
    /// `"{game}:{personagem}"`). Fica fora da DB de personagens para um
    /// re-import/refresh não a apagar.
    #[serde(default)]
    pub main_skills: HashMap<String, MainSkillPref>,
    /// Regras de pontuação dos upgrades, por personagem (mesma chave).
    #[serde(default)]
    pub upgrade_rules: HashMap<String, UpgradeRules>,
    /// Secções de deltas fechadas no painel do item (ids de
    /// `ui::DeltaSectionKind::id`).
    #[serde(default)]
    pub collapsed_delta_sections: Vec<String>,
    /// Versão da passive tree escolhida por jogo (`tree_version` da game DB;
    /// sem entrada = a por omissão da game DB).
    #[serde(default)]
    pub tree_versions: HashMap<String, String>,
}

/// Skill principal gravada: o grupo de socket + o nome (o grupo pode mudar
/// entre imports se as gems forem reordenadas; o nome desambigua).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MainSkillPref {
    pub group: i64,
    #[serde(default)]
    pub name: String,
}

impl AppSettings {
    fn main_skill_key(game: &str, character: &str) -> String {
        format!("{game}:{character}")
    }

    /// Skill principal gravada para a personagem (se houver).
    pub fn main_skill_for(&self, game: &str, character: &str) -> Option<&MainSkillPref> {
        self.main_skills.get(&Self::main_skill_key(game, character))
    }

    /// Grava a skill principal da personagem (chamar `save_to_path` a seguir).
    pub fn set_main_skill(&mut self, game: &str, character: &str, pref: MainSkillPref) {
        self.main_skills.insert(Self::main_skill_key(game, character), pref);
    }

    /// Regras de upgrade da personagem (defaults se nunca gravadas).
    pub fn upgrade_rules_for(&self, game: &str, character: &str) -> UpgradeRules {
        self.upgrade_rules
            .get(&Self::main_skill_key(game, character))
            .cloned()
            .unwrap_or_default()
    }

    /// Grava as regras de upgrade da personagem (chamar `save_to_path` a seguir).
    pub fn set_upgrade_rules(&mut self, game: &str, character: &str, rules: UpgradeRules) {
        self.upgrade_rules.insert(Self::main_skill_key(game, character), rules);
    }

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
            // Sem liga fixa: vem da lista da GGG quando as Settings a carregam.
            league: String::new(),
            hotkey: DEFAULT_HOTKEY.to_string(),
            game: default_game(),
            price_check_enabled: true,
            language: default_language(),
            league_poe1: String::new(),
            league_poe2: String::new(),
            main_skills: HashMap::new(),
            upgrade_rules: HashMap::new(),
            collapsed_delta_sections: Vec::new(),
            tree_versions: HashMap::new(),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn main_skill_roundtrip_and_old_files() {
        // settings.json antigo (sem main_skills) continua a carregar.
        let old = r#"{"league":"Covens","hotkey":"Alt+D","game":"poe1"}"#;
        let s: AppSettings = serde_json::from_str(old).unwrap();
        assert!(s.main_skills.is_empty());

        let dir = std::env::temp_dir().join(format!("ep-settings-{}", std::process::id()));
        let path = dir.join(SETTINGS_FILE);
        let mut s = AppSettings::default();
        s.set_main_skill("poe1", "ChillieBlock", MainSkillPref { group: 6, name: "Shield Shatter".into() });
        save_to_path(&path, &s).unwrap();
        let back = load_from_path(&path);
        assert_eq!(
            back.main_skill_for("poe1", "ChillieBlock"),
            Some(&MainSkillPref { group: 6, name: "Shield Shatter".into() })
        );
        assert!(back.main_skill_for("poe2", "ChillieBlock").is_none());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn upgrade_rules_per_character_roundtrip() {
        use crate::account::upgrades::UpgradePreset;
        let old = r#"{"league":"Covens","hotkey":"Alt+D","game":"poe1"}"#;
        let s: AppSettings = serde_json::from_str(old).unwrap();
        assert_eq!(s.upgrade_rules_for("poe1", "A"), UpgradeRules::default());

        let dir = std::env::temp_dir().join(format!("ep-settings-rules-{}", std::process::id()));
        let path = dir.join(SETTINGS_FILE);
        let mut s = AppSettings::default();
        let rules = UpgradeRules { max_defence_loss: 0.1, ..UpgradeRules::from_preset(UpgradePreset::Bossing) };
        s.set_upgrade_rules("poe2", "A", rules.clone());
        save_to_path(&path, &s).unwrap();
        let back = load_from_path(&path);
        assert_eq!(back.upgrade_rules_for("poe2", "A"), rules);
        assert_eq!(back.upgrade_rules_for("poe2", "B"), UpgradeRules::default());
        assert_eq!(back.upgrade_rules_for("poe1", "A"), UpgradeRules::default());
        let _ = fs::remove_dir_all(dir);
    }
}
