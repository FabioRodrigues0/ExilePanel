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

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ModLine {
    pub text: String,
    // `None` quando a linha não bate com nenhum template do dataset (dataset
    // só inglês, só domínio "explicit" — ver stats_db.rs) — a UI mostra a
    // linha sem checkbox nesse caso, resto do item continua normal.
    pub stat_id: Option<String>,
    pub value: Option<f64>,
    // Grupo do affix: linhas do MESMO mod (ex. "increased Armour and Evasion" +
    // "increased Stun and Block Recovery" do mesmo prefixo) partilham o id, vindo
    // do cabeçalho `{ Prefix Modifier … }`. `None` = linha isolada (um checkbox).
    #[serde(default)]
    pub group: Option<usize>,
    // Linha numa secção `{ Implicit Modifier }`. O stat_id já vem com prefixo
    // `implicit.` nesse caso (ver parser) — p/ a trade distinguir do explicit
    // (ex. Viscera: o AoE é implicit, id implicit.stat_… não explicit.stat_…).
    #[serde(default)]
    pub is_implicit: bool,
}

#[derive(Debug, Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub struct ParsedItem {
    pub item_class: String,
    pub rarity: String,
    pub name: String,
    pub base_type: Option<String>,
    pub item_level: Option<u32>,
    // Uma entrada por linha do tooltip (ex.: "+49 to maximum Life"), com
    // stat_id/value resolvidos via stats_db quando possível.
    pub mods: Vec<ModLine>,
    // Requirements do item (ex. "Level: 65, Str: 40, Dex: 40") — cada
    // entrada é o texto cru de uma linha de requirements (ex. "Level: 65").
    // Enviados tal-quais para o frontend mostrar como bloco único.
    #[serde(default)]
    pub requirements: Vec<String>,
    // Sockets (PoE1): ex. "W-B-R W B" — agrupados por links; cada grupo
    // separado por espaço, dentro do grupo separado por "-". O texto cru
    // vem do clipboard como "Sockets: R-G-B W-B" ou "Sockets: W".
    // Pré-processado em `socket_groups: Vec<Vec<String>>` para o frontend
    // desenhar os links sem parsear de novo.
    #[serde(default)]
    pub socket_groups: Vec<Vec<String>>,
    // Número total de sockets e de links (maior grupo linked).
    #[serde(default)]
    pub socket_count: u32,
    #[serde(default)]
    pub link_count: u32,
    // Propriedades de arma (clipboard já inclui quality + mods locais = dano
    // final da arma). Preenchidas a partir das linhas "Physical Damage",
    // "Elemental Damage", etc; as linhas continuam TAMBÉM em `mods` (a UI
    // mostra o texto cru). Usadas para o pDPS/eDPS no delta do price-check.
    #[serde(default)]
    pub physical_damage: Option<(f64, f64)>,
    #[serde(default)]
    pub elemental_damage: Vec<(f64, f64)>,
    #[serde(default)]
    pub attacks_per_second: Option<f64>,
    #[serde(default)]
    pub crit_chance: Option<f64>,
    #[serde(default)]
    pub quality: Option<f64>,
    // --- Campos de GEM (só preenchidos quando item_class contém "Gem") ---
    // Tags da gem (ex. ["Fire","Minion","Spell","Golem"]) — 1ª linha após o nome.
    #[serde(default)]
    pub gem_tags: Vec<String>,
    // Nível da gem (linha "Level: N" FORA dos requirements). Searchable no trade.
    #[serde(default)]
    pub gem_level: Option<u32>,
    // Flags que mudam muito o preço (searchable). `imbued` = linha "Imbued".
    #[serde(default)]
    pub corrupted: bool,
    #[serde(default)]
    pub imbued: bool,
    // Propriedades da gem para o card estilo tooltip do jogo (Cost, Attack
    // Speed, Cast Time, Cooldown, Reservation…), SEM Level/Quality/tags (esses
    // já têm campo próprio). (label, valor).
    #[serde(default)]
    pub gem_properties: Vec<(String, String)>,
    // Descrição longa (frase em itálico cinza no tooltip).
    #[serde(default)]
    pub gem_description: Option<String>,
    // Linhas de stat da gem ("Fires 6 Projectiles"…) — azul, sem checkbox.
    #[serde(default)]
    pub gem_stat_lines: Vec<String>,
}

/// Item é uma gem (skill/support)?
pub fn is_gem(item_class: &str) -> bool {
    item_class.to_lowercase().contains("gem")
}

/// Secção de gem que é só texto de ajuda/meta (não entra no card): experiência,
/// "Supported by", help de socket, nota de preço, descrição de support gem.
fn is_gem_noise(first: &str) -> bool {
    first.starts_with("Experience")
        || first.starts_with("Supported by")
        || first.starts_with("Place into")
        || first.starts_with("Note:")
        || first.starts_with("This is a Support Gem")
        || first.starts_with("Right click")
}

/// Linha é a lista de tags da gem? (ex. "Attack, Projectile, Bow") — só
/// palavras separadas por vírgula.
fn is_tag_line(line: &str) -> bool {
    line.contains(',') && line.chars().all(|c| c.is_alphabetic() || c == ',' || c == ' ')
}

/// A secção é a de propriedades da gem (tags/Level/Cost/Quality…)?
fn gem_is_property_section(lines: &[&str]) -> bool {
    lines.iter().any(|l| {
        is_tag_line(l)
            || l.starts_with("Level:")
            || l.starts_with("Cost:")
            || l.starts_with("Quality:")
            || l.starts_with("Cooldown")
            || l.starts_with("Attack Speed")
            || l.starts_with("Cast Time")
    })
}

/// A secção (gameplay) lê-se como descrição em prosa (uma frase longa), não
/// como stat lines curtas.
fn looks_like_gem_description(lines: &[&str]) -> bool {
    lines.len() == 1
        && lines[0].split_whitespace().count() >= 8
        && !lines[0].chars().next().is_some_and(|c| c.is_ascii_digit())
}

/// Parseia um range "X-Y" (ex. "39-72") em (min, max). Tolerante a texto
/// extra à volta (ex. "17-26 (fire)" → já deve vir só "17-26"). Aceita também
/// um único número ("10" → (10, 10)).
fn parse_range(s: &str) -> Option<(f64, f64)> {
    let s = s.trim();
    if let Some((a, b)) = s.split_once('-') {
        let min = a.trim().parse().ok()?;
        let max = b.trim().parse().ok()?;
        Some((min, max))
    } else {
        let v: f64 = s.parse().ok()?;
        Some((v, v))
    }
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

pub fn parse_item_text(text: &str, game: &str) -> Result<ParsedItem, String> {
    let text = text.trim_start_matches('\u{FEFF}');

    let first_section: Vec<&str> = text
        .split(SECTION_SEPARATOR)
        .next()
        .ok_or("item.parse_error: texto vazio")?
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();

    let mut lines = first_section.into_iter().peekable();

    let item_class = lines
        .next()
        .and_then(|l| strip_labeled(l, "Item Class"))
        .ok_or_else(|| {
            format!(
                "item.parse_error: falta 'Item Class:' | raw: {}",
                debug_snippet(text)
            )
        })?;

    // Rarity é OPCIONAL: alguns items copiados não a têm (ex. Viscera). Só a
    // consome se a próxima linha for mesmo "Rarity:"; senão assume "Normal" e
    // essa linha passa a ser o nome.
    let rarity = if lines.peek().is_some_and(|l| l.trim().starts_with("Rarity")) {
        lines.next().and_then(|l| strip_labeled(l, "Rarity")).unwrap_or_else(|| "Normal".into())
    } else {
        "Normal".to_string()
    };

    let name = lines
        .next()
        .ok_or("item.parse_error: falta nome do item")?
        .trim()
        .to_string();

    let base_type = lines.next().map(|l| l.trim().to_string());

    let mut item_level = None;
    let mut mods = Vec::new();
    let mut requirements: Vec<String> = Vec::new();
    let mut socket_groups: Vec<Vec<String>> = Vec::new();
    let mut socket_count = 0u32;
    let mut link_count = 0u32;
    let mut physical_damage: Option<(f64, f64)> = None;
    let mut elemental_damage: Vec<(f64, f64)> = Vec::new();
    let mut attacks_per_second: Option<f64> = None;
    let mut crit_chance: Option<f64> = None;
    let mut quality: Option<f64> = None;
    let gem = is_gem(&item_class);
    let mut gem_tags: Vec<String> = Vec::new();
    let mut gem_level: Option<u32> = None;
    let mut corrupted = false;
    let mut imbued = false;
    let mut gem_properties: Vec<(String, String)> = Vec::new();
    let mut gem_description: Option<String> = None;
    let mut gem_stat_lines: Vec<String> = Vec::new();
    let mut gem_props_done = false;
    // Agrupamento de affixes: cada cabeçalho `{ … Modifier … }` começa um grupo
    // novo; as linhas seguintes partilham-no (um só checkbox na UI).
    let mut group_counter: usize = 0;
    let mut current_group: Option<usize> = None;
    let mut current_is_implicit = false;

    for section in text.split(SECTION_SEPARATOR).skip(1) {
        current_group = None; // grupos não atravessam secções
        current_is_implicit = false;
        let lines_in_section: Vec<&str> = section
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect();
        if lines_in_section.is_empty() {
            continue;
        }

        // Secção de requirements: primeira linha é "Requirements:" ou "Requires: ...".
        let is_req_section = lines_in_section
            .first()
            .map(|l| l.eq_ignore_ascii_case("Requirements:") || l.starts_with("Requires:"))
            .unwrap_or(false);

        // --- Gems: roteamento por secção (o card é estilo tooltip do jogo; o
        //     texto cru NÃO vai para `mods`, ao contrário dos items normais). ---
        if gem {
            let first = lines_in_section[0];
            // Flags universais em qualquer secção.
            for l in &lines_in_section {
                if l.eq_ignore_ascii_case("Corrupted") {
                    corrupted = true;
                }
                if l.eq_ignore_ascii_case("Imbued") {
                    imbued = true;
                }
            }
            if is_req_section {
                for l in lines_in_section.iter().skip(1) {
                    requirements.push(l.trim().to_string());
                }
            } else if is_gem_noise(first) {
                // texto de ajuda/meta — ignorar.
            } else if !gem_props_done && gem_is_property_section(&lines_in_section) {
                for l in &lines_in_section {
                    if is_tag_line(l) {
                        gem_tags = l.split(',').map(|s| s.trim().to_string()).collect();
                    } else if let Some(rest) = strip_labeled(l, "Level") {
                        gem_level = rest.trim().parse().ok();
                    } else if let Some(rest) = strip_labeled(l, "Quality") {
                        quality = rest
                            .split('%')
                            .next()
                            .map(|s| s.trim().trim_start_matches('+').trim())
                            .and_then(|s| s.parse().ok());
                    } else if let Some((k, v)) = l.split_once(':') {
                        let v = v.trim();
                        if !v.is_empty() {
                            gem_properties.push((k.trim().to_string(), v.to_string()));
                        }
                    }
                }
                gem_props_done = true;
            } else if gem_description.is_none() && looks_like_gem_description(&lines_in_section) {
                gem_description = Some(lines_in_section.join(" "));
            } else {
                for l in &lines_in_section {
                    if l.eq_ignore_ascii_case("Corrupted") || l.eq_ignore_ascii_case("Imbued") {
                        continue;
                    }
                    gem_stat_lines.push(l.to_string());
                }
            }
            continue;
        }

        // Secção de propriedades de arma? (p/ tirar a linha-categoria "Rune Dagger".)
        let weapon_section = lines_in_section
            .iter()
            .any(|l| l.starts_with("Physical Damage"));

        for line in &lines_in_section {
            // Flags universais (gems e items corrompidos).
            if line.eq_ignore_ascii_case("Corrupted") {
                corrupted = true;
                continue;
            }
            if line.eq_ignore_ascii_case("Imbued") {
                imbued = true;
                continue;
            }
            if let Some(rest) = strip_labeled(line, "Item Level") {
                item_level = rest.parse().ok();
            } else if line.eq_ignore_ascii_case("Requirements:") {
                continue; // cabeçalho da secção
            } else if is_req_section {
                // Linha de requisito: "Level: 65", "Str: 40 (augmented)", etc.
                requirements.push(line.trim().to_string());
            } else if let Some(raw) = line.strip_prefix("Sockets:") {
                // "Sockets: R-G-B W-B W" → grupos por espaço, links por "-".
                let raw = raw.trim();
                socket_groups = raw
                    .split_whitespace()
                    .map(|group| group.split('-').map(|s| s.to_string()).collect::<Vec<_>>())
                    .collect();
                socket_count = socket_groups.iter().map(|g| g.len() as u32).sum();
                link_count = socket_groups.iter().map(|g| g.len() as u32).max().unwrap_or(0);
            } else if line.starts_with('{') {
                // Cabeçalho de affix → começa um grupo novo p/ as linhas seguintes.
                // "{ Implicit Modifier }" marca o grupo como implicit.
                group_counter += 1;
                current_group = Some(group_counter);
                current_is_implicit = line.to_lowercase().contains("implicit");
                continue;
            } else {
                // Propriedades de arma: extrair para campos estruturados MAS
                // manter a linha em `mods` (a UI mostra o texto cru).
                if let Some(rest) = strip_labeled(line, "Physical Damage") {
                    physical_damage = parse_range(&rest);
                } else if let Some(rest) = strip_labeled(line, "Elemental Damage") {
                    // "17-26 (fire), 7-13 (cold), 1-29 (lightning)"
                    for part in rest.split(',') {
                        // corta o "(element)" e fica só com o range "a-b".
                        let range = part.split('(').next().unwrap_or("").trim();
                        if let Some(pair) = parse_range(range) {
                            elemental_damage.push(pair);
                        }
                    }
                } else if let Some(rest) = strip_labeled(line, "Attacks per Second") {
                    attacks_per_second = rest.trim().parse().ok();
                } else if let Some(rest) = strip_labeled(line, "Critical Hit Chance")
                    .or_else(|| strip_labeled(line, "Critical Strike Chance"))
                {
                    crit_chance = rest.trim_end_matches('%').trim().parse().ok();
                } else if let Some(rest) = strip_labeled(line, "Quality") {
                    // "+11% (augmented)" → fica com o número antes do '%'.
                    quality = rest
                        .split('%')
                        .next()
                        .map(|s| s.trim().trim_start_matches('+').trim())
                        .and_then(|s| s.parse().ok());
                }

                // Texto de ajuda/fluff universal (não é mod) — ex. viscera
                // "Take this to the Wickerman…", "Right click to remove…", e as
                // linhas entre parênteses que explicam um mod (ex. leech: só
                // aparecem com Alt no jogo) — começam por "(".
                if line.starts_with('(')
                    || line.starts_with("Take this to")
                    || line.starts_with("Right click")
                    || line.starts_with("Place into an item socket")
                {
                    continue;
                }
                // Linha-categoria da arma (ex. "Rune Dagger") — 1ª linha da secção
                // de props da arma, sem ':'/dígito/'%' → não é mod, é o tipo.
                if weapon_section
                    && !line.contains(':')
                    && !line.contains('%')
                    && !line.chars().any(|c| c.is_ascii_digit())
                {
                    continue;
                }

                let matched = stats_db::match_mod_line(line, game, &item_class)
                    .or_else(|| stats_db::match_property_line(line));
                // Mostra sem o sufixo " (augmented)" (ruído visual; o match usa a
                // linha crua). Ex. "Armour: 342 (augmented)" → "Armour: 342".
                let text = line.replace(" (augmented)", "");
                // O dataset só tem ids `explicit.`; numa secção implicit a trade
                // precisa de `implicit.stat_…` (mesmo número). Troca o prefixo
                // (ex. Viscera: AoE implicit). Só mexe em ids `explicit.`.
                let stat_id = matched.as_ref().map(|m| {
                    if current_is_implicit {
                        if let Some(rest) = m.stat_id.strip_prefix("explicit.") {
                            return format!("implicit.{rest}");
                        }
                    }
                    m.stat_id.clone()
                });
                mods.push(ModLine {
                    text,
                    stat_id,
                    value: matched.and_then(|m| m.value),
                    group: current_group,
                    is_implicit: current_is_implicit,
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
        requirements,
        socket_groups,
        socket_count,
        link_count,
        physical_damage,
        elemental_damage,
        attacks_per_second,
        crit_chance,
        quality,
        gem_tags,
        gem_level,
        corrupted,
        imbued,
        gem_properties,
        gem_description,
        gem_stat_lines,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_gem_into_structured_fields() {
        let text = "Item Class: Skill Gems\n\
Rarity: Gem\n\
Barrage\n\
--------\n\
Attack, Projectile, Bow\n\
Level: 1\n\
Cost: 5 Mana\n\
Attack Speed: 115% of base\n\
Quality: +11% (augmented)\n\
--------\n\
Requirements:\n\
Level: 12\n\
Dex: 33\n\
--------\n\
After a short preparation time, you fire individual projectiles, then unleash them in a sequence.\n\
--------\n\
Fires 6 Projectiles\n\
Fires Projectiles sequentially\n\
--------\n\
Experience: 1/15,249\n\
--------\n\
Supported by Level 1 Taxation\n\
--------\n\
Place into an item socket of the right colour to gain this skill.\n\
--------\n\
Corrupted\n\
--------\n\
Imbued\n";

        let p = parse_item_text(text, "poe2").unwrap();
        assert!(is_gem(&p.item_class));
        assert_eq!(p.name, "Barrage");
        assert_eq!(p.gem_tags, vec!["Attack", "Projectile", "Bow"]);
        assert_eq!(p.gem_level, Some(1));
        assert_eq!(p.quality, Some(11.0));
        assert!(p.corrupted);
        assert!(p.imbued);
        assert!(p.requirements.iter().any(|r| r == "Dex: 33"));
        assert_eq!(
            p.gem_description.as_deref(),
            Some("After a short preparation time, you fire individual projectiles, then unleash them in a sequence.")
        );
        assert_eq!(
            p.gem_stat_lines,
            vec!["Fires 6 Projectiles", "Fires Projectiles sequentially"]
        );
        // Cost/Attack Speed vão para gem_properties; noise (Experience, Supported
        // by, Place into) fica de fora; mods não polui.
        assert!(p.gem_properties.iter().any(|(k, _)| k == "Cost"));
        assert!(p.gem_properties.iter().any(|(k, _)| k == "Attack Speed"));
        assert!(p.mods.is_empty());
    }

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

        let parsed = parse_item_text(text, "poe2").unwrap();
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

        let parsed = parse_item_text(text, "poe2").unwrap();
        assert_eq!(parsed.rarity, "Normal");
        assert_eq!(parsed.name, "Small Life Flask");
        assert_eq!(parsed.base_type, None);
    }

    #[test]
    fn rejects_non_item_clipboard_text() {
        let result = parse_item_text("just some random text I copied", "poe2");
        assert!(result.is_err());
    }

    #[test]
    fn parses_poe1_viscera_2026_11_25() {
        // Item real (user): Viscera do Wickerman (PoE1). Sem linha Rarity; o
        // nome ("Goatman's Horn") é a base pesquisável, "Head" é a parte do
        // corpo. O AoE é IMPLICIT → stat_id tem de vir com prefixo `implicit.`.
        let text = "Item Class: Viscera\n\
Goatman's Horn\n\
Head\n\
--------\n\
Item Level: 71\n\
--------\n\
{ Implicit Modifier }\n\
20(15-20)% increased Area of Effect\n\
--------\n\
Take this to the Wickerman in a town or hideout to attach it.\n";

        let p = parse_item_text(text, "poe1").unwrap();
        assert_eq!(p.item_class, "Viscera");
        assert_eq!(p.rarity, "Normal");
        assert_eq!(p.name, "Goatman's Horn");
        assert_eq!(p.base_type.as_deref(), Some("Head"));
        // A linha de AoE: implicit, e o id trocado p/ implicit.* (não explicit.*).
        let aoe = p.mods.iter().find(|m| m.text.contains("Area of Effect")).expect("linha AoE");
        assert!(aoe.is_implicit, "AoE devia ser implicit");
        assert_eq!(aoe.stat_id.as_deref(), Some("implicit.stat_280731498"));
        assert_eq!(aoe.value, Some(20.0));
        // O fluff do Wickerman não entra como mod.
        assert!(!p.mods.iter().any(|m| m.text.starts_with("Take this")));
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

        let parsed = parse_item_text(text, "poe2").unwrap();
        assert_eq!(parsed.item_class, "Bows");
        assert_eq!(parsed.rarity, "Rare");
        assert_eq!(parsed.name, "Damnation Thirst");
        assert_eq!(parsed.base_type.as_deref(), Some("Artillery Bow"));

        // Campos de arma estruturados (Stage B).
        assert_eq!(parsed.physical_damage, Some((39.0, 72.0)));
        assert_eq!(
            parsed.elemental_damage,
            vec![(17.0, 26.0), (7.0, 13.0), (1.0, 29.0)]
        );
        assert_eq!(parsed.attacks_per_second, Some(1.10));
        assert_eq!(parsed.crit_chance, Some(5.0));
        // As linhas de propriedade continuam em `mods` (UI mostra o texto cru).
        assert!(parsed.mods.iter().any(|m| m.text == "Physical Damage: 39-72"));
        assert!(parsed
            .mods
            .iter()
            .any(|m| m.text == "Attacks per Second: 1.10"));
    }

    #[test]
    fn parses_weapon_quality_field() {
        let text = "Item Class: Wands\n\
Rarity: Rare\n\
Doom Whisper\n\
Siphoning Wand\n\
--------\n\
Quality: +20%\n\
Physical Damage: 10-20\n\
Critical Strike Chance: 7.50%\n\
Attacks per Second: 1.40\n";

        let parsed = parse_item_text(text, "poe2").unwrap();
        assert_eq!(parsed.quality, Some(20.0));
        assert_eq!(parsed.physical_damage, Some((10.0, 20.0)));
        assert_eq!(parsed.crit_chance, Some(7.5));
        assert_eq!(parsed.attacks_per_second, Some(1.40));
        assert!(parsed.elemental_damage.is_empty());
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

        let parsed = parse_item_text(text, "poe2").unwrap();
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
