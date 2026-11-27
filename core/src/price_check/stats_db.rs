// Matcher texto-do-mod -> stat id da trade API. Dataset gerado a partir de
// reference/poe2-currency-overlay-src/renderer/vendor/ee2/data/en/stats.ndjson
// (só entradas com trade.ids.explicit, só inglês) — ver assets/stat_matchers_en.json.
// Reference/ não é dependência de runtime, só a fonte usada pra gerar este ficheiro.
use serde::Deserialize;
use std::collections::HashMap;
use std::sync::OnceLock;

#[derive(Deserialize)]
struct RawMatcher {
    pattern: String,
    id: String,
    negate: bool,
}

struct MatcherEntry {
    id: String,
    negate: bool,
}

static MATCHERS: OnceLock<HashMap<String, MatcherEntry>> = OnceLock::new();
static MATCHERS_POE1: OnceLock<HashMap<String, MatcherEntry>> = OnceLock::new();

fn parse_matchers(json: &str, what: &str) -> HashMap<String, MatcherEntry> {
    let raw: Vec<RawMatcher> =
        serde_json::from_str(json).unwrap_or_else(|e| panic!("{what} embutido é inválido: {e}"));
    raw.into_iter()
        .map(|m| {
            (
                m.pattern,
                MatcherEntry {
                    id: m.id,
                    negate: m.negate,
                },
            )
        })
        .collect()
}

// Dataset PoE2 (default) — ver topo do ficheiro.
fn matchers() -> &'static HashMap<String, MatcherEntry> {
    MATCHERS.get_or_init(|| {
        parse_matchers(
            include_str!("../../assets/stat_matchers_en.json"),
            "stat_matchers_en.json",
        )
    })
}

// Dataset PoE1 — gerado da trade API de PoE1 (/api/trade/data/stats, grupos
// Explicit+Implicit). Os ids de stat diferem entre jogos, por isso precisa de
// mapa próprio: ex. "#% of Physical Attack Damage Leeched as Life" ou
// "#% increased Global Critical Strike Chance" (wording só de PoE1) só batem
// aqui. Ver assets/stat_matchers_poe1_en.json.
fn matchers_poe1() -> &'static HashMap<String, MatcherEntry> {
    MATCHERS_POE1.get_or_init(|| {
        parse_matchers(
            include_str!("../../assets/stat_matchers_poe1_en.json"),
            "stat_matchers_poe1_en.json",
        )
    })
}

// Remove "(min-max)" de rolls aumentados/crafted (ex.: "53(45-54)% increased
// Spell Damage") — não faz parte do template do matcher, só metadata visual
// do jogo pro range possível daquele tier.
fn strip_parens(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut depth = 0u32;
    for c in s.chars() {
        match c {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    out
}

// Troca cada número (com sinal/decimal) por "#" — mesmo placeholder usado nos
// templates do dataset — e devolve os números extraídos, na ordem em que
// apareceram (mods tipo "Adds # to # Fire Damage" têm 2).
fn normalize(s: &str) -> (String, Vec<f64>) {
    let stripped = strip_parens(s);
    let chars: Vec<char> = stripped.chars().collect();
    let mut out = String::with_capacity(chars.len());
    let mut values = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        // Mods do jogo vêm com sinal explícito ("+49 to maximum Life"), mas o
        // template do dataset consome o sinal dentro do "#" (não aparece no
        // texto do matcher) — trata "+"/"-" como parte do número, não output.
        let starts_number = c.is_ascii_digit()
            || ((c == '-' || c == '+')
                && i + 1 < chars.len()
                && chars[i + 1].is_ascii_digit()
                && (i == 0 || !chars[i - 1].is_alphanumeric()));
        if starts_number {
            let start = i;
            if c == '-' || c == '+' {
                i += 1;
            }
            while i < chars.len() && chars[i].is_ascii_digit() {
                i += 1;
            }
            if i < chars.len()
                && chars[i] == '.'
                && chars.get(i + 1).is_some_and(char::is_ascii_digit)
            {
                i += 1;
                while i < chars.len() && chars[i].is_ascii_digit() {
                    i += 1;
                }
            }
            let num: String = chars[start..i].iter().collect();
            if let Ok(v) = num.parse::<f64>() {
                values.push(v);
            }
            out.push('#');
        } else {
            out.push(c);
            i += 1;
        }
    }
    (out.trim().to_string(), values)
}

pub struct MatchedStat {
    pub stat_id: String,
    // Primeiro número da linha (ex.: min de "Adds # to # Fire Damage"). `None`
    // quando a linha não tem número (ex.: "Cannot be Frozen").
    pub value: Option<f64>,
}

// Best-effort — mods fora do dataset (multi-língua, formato de propriedade
// tipo "Attacks per Second: 1.10", stats novos que faltam no ndjson) voltam
// `None`: linha mostra-se na UI sem checkbox, resto do item continua normal.
pub fn match_mod_line(line: &str, game: &str, item_class: &str) -> Option<MatchedStat> {
    // Cada jogo tem o seu dataset: os stat ids da trade API diferem entre PoE1
    // e PoE2, e muitos mods de PoE1 (leech, crit global, …) nem existem no de
    // PoE2 — por isso sem este switch não batiam e a linha ficava sem checkbox.
    let map = if game == "poe1" {
        matchers_poe1()
    } else {
        matchers()
    };
    let (normalized, values) = normalize(line);
    let value_from = |entry: &MatcherEntry| {
        let value = values.first().map(|v| if entry.negate { -v } else { *v });
        MatchedStat {
            stat_id: entry.id.clone(),
            value,
        }
    };
    // Stats LOCAIS ao item usam o id "(Local)" (o texto do clipboard é igual ao
    // global, mas o id difere). Sem isto a trade procura o id GLOBAL, que vive em
    // items que naturalmente não têm o stat (ex. defesas → passivas/jóias) → 0
    // resultados certos. Local = defesas (Armour/Evasion/ES) em ARMADURA; dano
    // adicionado / attack speed / accuracy / leech / poison-on-hit em ARMAS.
    if wants_local_variant(game, item_class, &normalized) {
        let local_key = format!("{normalized} (Local)");
        if let Some(entry) = map.get(&local_key) {
            return Some(value_from(entry));
        }
    }
    if let Some(entry) = map.get(&normalized) {
        return Some(value_from(entry));
    }
    // Fallback de wording PoE1: os mods de "+# to Level of all ... Skill Gems"
    // (PoE1) batem com os templates PoE2 "+# to Level of all ... Skills" (o
    // dataset é derivado dos dados PoE2 — ver topo). Os stat ids destes mods
    // são partilhados entre os dois jogos, por isso trocar " Skill Gems" por
    // " Skills" deixa o item PoE1 ser selecionável sem um dataset PoE1 próprio.
    // Só se aplica quando a 1ª tentativa falha, logo nunca afeta texto PoE2.
    if normalized.contains("Skill Gems") {
        let poe1 = normalized.replace("Skill Gems", "Skills");
        if let Some(entry) = map.get(&poe1) {
            return Some(value_from(entry));
        }
    }
    None
}

/// Deve usar-se a variante "(Local)" do stat para este item + linha?
/// Armadura → defesas locais; Arma → dano/velocidade/precisão/leech locais.
/// Outros slots (anéis, amuletos, cintos) → nunca (esses stats são globais lá).
fn wants_local_variant(game: &str, item_class: &str, normalized: &str) -> bool {
    match crate::price_check::trade::category_for_class(game, item_class) {
        Some(c) if c.starts_with("armour") => {
            normalized.contains("Armour")
                || normalized.contains("Evasion")
                || normalized.contains("Energy Shield")
        }
        Some(c) if c.starts_with("weapon") => {
            normalized.contains("Attack Speed")
                || normalized.starts_with("Adds ")
                || normalized.contains("Accuracy")
                || normalized.contains("Leeched as")
                || normalized.contains("Poison on Hit")
        }
        _ => false,
    }
}

// Prefixo que marca um `stat_id` como propriedade de defesa base (Armour/
// Evasion Rating/Energy Shield), não um stat "explicit" — trade.rs::search
// olha pra este prefixo e manda o filtro pra `equipment_filters` em vez de
// `stats` (ids diferentes, campos diferentes na trade2 API). Ver
// reference/poe2-currency-overlay-src/renderer/vendor/ee2/src/web/price-check/trade/pathofexile-trade.ts:305-324
// pro mapeamento ar/ev/es confirmado contra a API real.
pub const PROPERTY_PREFIX: &str = "property.";

const PROPERTY_LABELS: &[(&str, &str)] = &[
    ("Armour", "ar"),
    ("Evasion Rating", "ev"),
    ("Energy Shield", "es"),
];

// "Evasion Rating: 222" (ou "... (augmented)", normalize() já ignora o que
// está entre parênteses) -> id "property.ev", value 222.0. Chamado como
// fallback quando match_mod_line não bate — linhas de propriedade nunca têm
// forma de afixo, mas mantemos a ordem "tenta stat explicit primeiro" por
// segurança caso algum texto colida.
pub fn match_property_line(line: &str) -> Option<MatchedStat> {
    for (label, key) in PROPERTY_LABELS.iter().copied() {
        let Some(rest) = line.strip_prefix(label).map(str::trim_start) else {
            continue;
        };
        let Some(rest) = rest.strip_prefix(':') else {
            continue;
        };
        let (_, values) = normalize(rest);
        return Some(MatchedStat {
            stat_id: format!("{PROPERTY_PREFIX}{key}"),
            value: values.first().copied(),
        });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_simple_life_mod() {
        let m = match_mod_line("+49 to maximum Life", "poe2", "").expect("should match");
        assert_eq!(m.value, Some(49.0));
    }

    #[test]
    fn matches_augmented_crafted_roll_stripping_parens() {
        let m = match_mod_line("53(45-54)% increased Spell Damage", "poe2", "").expect("should match");
        assert_eq!(m.value, Some(53.0));
    }

    #[test]
    fn matches_poe1_spell_skill_gems_level_mod() {
        // PoE1 tem variantes por elemento ("+# to Level of all Physical Spell
        // Skill Gems"), não o genérico — verifica uma real do dataset PoE1.
        let m = match_mod_line("+1 to Level of all Physical Spell Skill Gems", "poe1", "")
            .expect("should match in poe1 dataset");
        assert_eq!(m.value, Some(1.0));
    }

    #[test]
    fn matches_poe2_skill_gems_level_mod_via_fallback() {
        // PoE1-style wording contra o dataset PoE2: o fallback converte
        // "Skill Gems"->"Skills" e bate no template PoE2.
        let m = match_mod_line("+1 to Level of all Spell Skill Gems", "poe2", "")
            .expect("should match via fallback");
        assert_eq!(m.value, Some(1.0));
    }

    #[test]
    fn matches_poe1_leech_mod_only_in_poe1_dataset() {
        // Mod clássico de PoE1 ausente do dataset PoE2: sem o switch de jogo
        // ficaria sem stat_id (= sem checkbox na UI de price-check).
        let m = match_mod_line("2.87(2.6-3.2)% of Physical Attack Damage Leeched as Life", "poe1", "")
            .expect("should match in poe1 dataset");
        assert_eq!(m.value, Some(2.87));
        assert!(match_mod_line(
            "2.87(2.6-3.2)% of Physical Attack Damage Leeched as Life",
            "poe2",
            ""
        )
        .is_none());
    }

    #[test]
    fn matches_poe1_global_crit_chance() {
        let m = match_mod_line("38% increased Global Critical Strike Chance", "poe1", "")
            .expect("should match in poe1 dataset");
        assert_eq!(m.value, Some(38.0));
    }

    #[test]
    fn matches_two_number_added_damage() {
        let m = match_mod_line("Adds 1(1-2) to 29(20-30) Lightning Damage", "poe2", "")
            .expect("should match");
        assert_eq!(m.value, Some(1.0));
    }

    #[test]
    fn returns_none_for_unmatched_property_line() {
        assert!(match_mod_line("Attacks per Second: 1.10", "poe2", "").is_none());
    }

    #[test]
    fn matches_evasion_rating_property_line() {
        let m = match_property_line("Evasion Rating: 222").expect("should match");
        assert_eq!(m.stat_id, "property.ev");
        assert_eq!(m.value, Some(222.0));
    }

    #[test]
    fn matches_augmented_armour_property_line() {
        let m = match_property_line("Armour: 45 (augmented)").expect("should match");
        assert_eq!(m.stat_id, "property.ar");
        assert_eq!(m.value, Some(45.0));
    }

    #[test]
    fn property_matcher_ignores_unrelated_lines() {
        assert!(match_property_line("Attacks per Second: 1.10").is_none());
    }
}
