// Parser do texto de item copiado do jogo (Ctrl+C sobre item -> clipboard).
// Formato confirmado por reference/poe2-currency-overlay-src/renderer/vendor/ee2/src/parser/Parser.ts:
// secções separadas por uma linha literal "--------"; primeira secção é:
//   Item Class: <class>
//   Rarity: <rarity>
//   <Name>
//   <BaseType>          (presente quando o item tem nome próprio distinto do base type)
use super::stats_db;

const SECTION_SEPARATOR: &str = "--------";

// Markers de "isto parece texto de item copiado do jogo", uma língua por linha
// (Item Class / Rarity). Usado só pra saber quando parar de fazer poll ao
// clipboard depois do hotkey — não faz parse multi-língua (isso é M1 scope,
// só inglês por agora). Lista copiada de reference/poe2-currency-overlay-src/main.js.
const ITEM_TEXT_MARKERS: &[&str] = &[
    "Item Class: ",
    "Rarity: ",
    "Gegenstandsklasse: ",
    "Seltenheit: ",
    "Класс предмета: ",
    "Редкость: ",
    "Classe d'objet: ",
    "Rareté: ",
    "Clase de objeto: ",
    "Rareza: ",
    "Classe do Item: ",
    "Raridade: ",
];

pub fn looks_like_item_text(text: &str) -> bool {
    !text.is_empty() && ITEM_TEXT_MARKERS.iter().any(|m| text.contains(m))
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct ModLine {
    pub text: String,
    // `None` quando a linha não bate com nenhum template do dataset (dataset
    // só inglês, só domínio "explicit" — ver stats_db.rs) — a UI mostra a
    // linha sem checkbox nesse caso, resto do item continua normal.
    pub stat_id: Option<String>,
    pub value: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct ParsedItem {
    pub item_class: String,
    pub rarity: String,
    pub name: String,
    pub base_type: Option<String>,
    pub item_level: Option<u32>,
    // Uma entrada por linha do tooltip (ex.: "+49 to maximum Life"), com
    // stat_id/value resolvidos via stats_db quando possível — ver checkboxes
    // de filtro de busca na quick-check window.
    pub mods: Vec<ModLine>,
}

// trim() em vez de trim_end() + strip_prefix tolerante a espaço variável: a
// primeira tentativa contra clipboard real (2026-09-07) falhou com um item
// que "batia certo" visualmente — provável BOM/whitespace invisível vindo da
// ponte de clipboard do Wine/Proton. Mais defensivo agora: remove BOM inicial
// do texto todo, `trim()` cada linha, e separa por ":" em vez de exigir
// "Item Class: " byte-a-byte.
fn strip_labeled(line: &str, label: &str) -> Option<String> {
    let rest = line.trim().strip_prefix(label)?;
    Some(rest.trim_start_matches(':').trim().to_string())
}

// Debug do texto que falhou vai no próprio erro (Debug format revela \r, \n,
// BOM, etc que "parecem bem" quando lidos por um humano mas quebram o strip
// exato) — assim um erro em uso real já vem com o suficiente pra diagnosticar
// sem ter de pedir ao user pra copiar o item outra vez.
fn debug_snippet(text: &str) -> String {
    format!("{:?}", text.chars().take(120).collect::<String>())
}

pub fn parse_item_text(text: &str) -> Result<ParsedItem, String> {
    let text = text.trim_start_matches('\u{FEFF}');

    let first_section: Vec<&str> = text
        .split(SECTION_SEPARATOR)
        .next()
        .ok_or("item.parse_error: texto vazio")?
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();

    let mut lines = first_section.into_iter();

    let item_class = lines
        .next()
        .and_then(|l| strip_labeled(l, "Item Class"))
        .ok_or_else(|| {
            format!(
                "item.parse_error: falta 'Item Class:' | raw: {}",
                debug_snippet(text)
            )
        })?;

    let rarity = lines
        .next()
        .and_then(|l| strip_labeled(l, "Rarity"))
        .ok_or_else(|| {
            format!(
                "item.parse_error: falta 'Rarity:' | raw: {}",
                debug_snippet(text)
            )
        })?;

    let name = lines
        .next()
        .ok_or("item.parse_error: falta nome do item")?
        .trim()
        .to_string();

    let base_type = lines.next().map(|l| l.trim().to_string());

    let mut item_level = None;
    let mut mods = Vec::new();
    for section in text.split(SECTION_SEPARATOR).skip(1) {
        for line in section.lines().map(str::trim).filter(|l| !l.is_empty()) {
            if let Some(rest) = strip_labeled(line, "Item Level") {
                item_level = rest.parse().ok();
            } else if line.starts_with('{') || line.starts_with("Requires:") {
                // header de affix ("{ Prefix Modifier ... }") ou requisitos —
                // metadata, não é o stat em si.
                continue;
            } else {
                let matched =
                    stats_db::match_mod_line(line).or_else(|| stats_db::match_property_line(line));
                mods.push(ModLine {
                    text: line.to_string(),
                    stat_id: matched.as_ref().map(|m| m.stat_id.clone()),
                    value: matched.and_then(|m| m.value),
                });
            }
        }
    }

    Ok(ParsedItem {
        item_class,
        rarity,
        name,
        base_type,
        item_level,
        mods,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_rare_item_with_name_and_base_type() {
        let text = "Item Class: Wands\n\
Rarity: Rare\n\
Doom Whisper\n\
Siphoning Wand\n\
--------\n\
Quality: +20%\n\
--------\n\
Adds 5 to 10 Fire Damage\n";

        let parsed = parse_item_text(text).unwrap();
        assert_eq!(parsed.item_class, "Wands");
        assert_eq!(parsed.rarity, "Rare");
        assert_eq!(parsed.name, "Doom Whisper");
        assert_eq!(parsed.base_type.as_deref(), Some("Siphoning Wand"));
    }

    #[test]
    fn parses_normal_item_without_separate_name() {
        let text = "Item Class: Life Flasks\n\
Rarity: Normal\n\
Small Life Flask\n\
--------\n\
Recovers 70 Life over 2.50 Seconds\n";

        let parsed = parse_item_text(text).unwrap();
        assert_eq!(parsed.rarity, "Normal");
        assert_eq!(parsed.name, "Small Life Flask");
        assert_eq!(parsed.base_type, None);
    }

    #[test]
    fn rejects_non_item_clipboard_text() {
        let result = parse_item_text("just some random text I copied");
        assert!(result.is_err());
    }

    #[test]
    fn parses_real_item_captured_from_game_2026_09_07() {
        // Item real colado pelo user depois do parser falhar em uso real —
        // guardado como regressão. Ver SPEC.md M1.
        let text = "Item Class: Bows\n\
Rarity: Rare\n\
Damnation Thirst\n\
Artillery Bow\n\
--------\n\
Physical Damage: 39-72\n\
Elemental Damage: 17-26 (fire), 7-13 (cold), 1-29 (lightning)\n\
Critical Hit Chance: 5.00%\n\
Attacks per Second: 1.10\n\
--------\n\
Requires: Level 45, 68 (augmented) Dex\n\
--------\n\
Item Level: 50\n\
--------\n\
{ Implicit Modifier }\n\
50% reduced Projectile Range\n\
--------\n\
{ Prefix Modifier \"Snapping\" (Tier: 8) — Damage, Elemental, Lightning, Attack }\n\
Adds 1(1-2) to 29(20-30) Lightning Damage\n";

        let parsed = parse_item_text(text).unwrap();
        assert_eq!(parsed.item_class, "Bows");
        assert_eq!(parsed.rarity, "Rare");
        assert_eq!(parsed.name, "Damnation Thirst");
        assert_eq!(parsed.base_type.as_deref(), Some("Artillery Bow"));
    }

    #[test]
    fn parses_second_real_item_captured_from_game_2026_09_07() {
        // Segundo item real colado pelo user (mesmo erro reportado outra
        // vez) — texto bate certo com o formato, confirma que o parser em si
        // não é o problema (ver SPEC.md M1, nota do debug_snippet).
        let text = "Item Class: Wands\n\
Rarity: Rare\n\
Miracle Needle\n\
Siphoning Wand\n\
--------\n\
Requires: Level 26, 23 Int\n\
--------\n\
Item Level: 52\n\
--------\n\
Grants Skill: Level 13 Power Siphon\n\
--------\n\
{ Prefix Modifier \"Scholar's\" (Tier: 6) — Damage, Caster }\n\
53(45-54)% increased Spell Damage\n";

        let parsed = parse_item_text(text).unwrap();
        assert_eq!(parsed.item_class, "Wands");
        assert_eq!(parsed.rarity, "Rare");
        assert_eq!(parsed.name, "Miracle Needle");
        assert_eq!(parsed.base_type.as_deref(), Some("Siphoning Wand"));
    }

    #[test]
    fn detects_item_text_across_markers() {
        assert!(looks_like_item_text("Item Class: Wands\nRarity: Rare\n"));
        assert!(looks_like_item_text(
            "Classe do Item: Varinhas\nRaridade: Rara\n"
        ));
        assert!(!looks_like_item_text("just some random text I copied"));
        assert!(!looks_like_item_text(""));
    }
}
