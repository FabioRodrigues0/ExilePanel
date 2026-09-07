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

fn matchers() -> &'static HashMap<String, MatcherEntry> {
    MATCHERS.get_or_init(|| {
        let raw: Vec<RawMatcher> =
            serde_json::from_str(include_str!("../../assets/stat_matchers_en.json"))
                .expect("stat_matchers_en.json embutido é inválido");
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
pub fn match_mod_line(line: &str) -> Option<MatchedStat> {
    let (normalized, values) = normalize(line);
    let entry = matchers().get(&normalized)?;
    let value = values.first().map(|v| if entry.negate { -v } else { *v });
    Some(MatchedStat {
        stat_id: entry.id.clone(),
        value,
    })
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
        let m = match_mod_line("+49 to maximum Life").expect("should match");
        assert_eq!(m.value, Some(49.0));
    }

    #[test]
    fn matches_augmented_crafted_roll_stripping_parens() {
        let m = match_mod_line("53(45-54)% increased Spell Damage").expect("should match");
        assert_eq!(m.value, Some(53.0));
    }

    #[test]
    fn matches_two_number_added_damage() {
        let m = match_mod_line("Adds 1(1-2) to 29(20-30) Lightning Damage").expect("should match");
        assert_eq!(m.value, Some(1.0));
    }

    #[test]
    fn returns_none_for_unmatched_property_line() {
        assert!(match_mod_line("Attacks per Second: 1.10").is_none());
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
