//! Preview de troca num `ui::Select` (item / jewel / support).
//!
//! Parte pura: chave de cache, comparação lado-a-lado de mods, e ordenação /
//! extracção das linhas de delta a mostrar no hover. O cálculo pesado
//! (item_delta / jewel savepoint / score_swap) vive nos callers (app-gpui /
//! gem_edit / jewel_edit).

use crate::calc::StatDelta;

/// Contexto do select (parte da chave de cache).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PreviewContext {
    /// Slot de equipamento (`Items › Equipar`).
    Slot,
    /// Socket de jewel da árvore (`Jewel#x`).
    Jewel,
    /// Troca de support (`group:position`).
    GemSwap,
    /// Adição de support (`group`).
    GemAdd,
}

impl PreviewContext {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Slot => "slot",
            Self::Jewel => "jewel",
            Self::GemSwap => "gem_swap",
            Self::GemAdd => "gem_add",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "slot" => Some(Self::Slot),
            "jewel" => Some(Self::Jewel),
            "gem_swap" | "gem" => Some(Self::GemSwap),
            "gem_add" => Some(Self::GemAdd),
            _ => None,
        }
    }
}

/// Chave estável da cache de preview: `(contexto, slot/socket/grupo, option_id, versão)`.
///
/// `version` sobe quando a build / personagem / edit muda — invalida entradas
/// antigas sem limpar o HashMap à mão em todos os sitios.
pub fn cache_key(ctx: PreviewContext, scope: &str, option_id: &str, version: u64) -> String {
    format!(
        "{}:{}:{}:v{version}",
        ctx.as_str(),
        scope,
        option_id,
    )
}

/// Stats prioritários a mostrar no cabeçalho do preview (resto fica abaixo).
pub const HEADLINE_STATS: &[&str] = &[
    "CombinedDPS",
    "EffectiveDPS",
    "DPS",
    "AverageDamage",
    "TotalDPS",
    "TotalDot",
    "Life",
    "EnergyShield",
    "EHP",
    "TotalEHP",
    "Armour",
    "Evasion",
    "FireResist",
    "ColdResist",
    "LightningResist",
    "ChaosResist",
];

/// Reordena deltas: headlines primeiro (na ordem de [`HEADLINE_STATS`]), depois
/// o resto por `|pct|` / `|delta|` descendente. Mutates in place.
pub fn sort_preview_deltas(deltas: &mut [StatDelta]) {
    deltas.sort_by(|a, b| {
        let ia = headline_rank(&a.stat);
        let ib = headline_rank(&b.stat);
        match (ia, ib) {
            (Some(x), Some(y)) => x.cmp(&y),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => {
                let ka = if a.base.abs() > 1e-9 {
                    a.pct.abs()
                } else {
                    a.delta.abs()
                };
                let kb = if b.base.abs() > 1e-9 {
                    b.pct.abs()
                } else {
                    b.delta.abs()
                };
                kb.total_cmp(&ka)
            }
        }
    });
}

fn headline_rank(stat: &str) -> Option<usize> {
    HEADLINE_STATS.iter().position(|s| *s == stat)
}

/// Uma linha da comparação lado-a-lado de mods.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModCompareRow {
    pub current: Option<String>,
    pub option: Option<String>,
}

impl ModCompareRow {
    pub fn only_current(&self) -> bool {
        self.current.is_some() && self.option.is_none()
    }

    pub fn only_option(&self) -> bool {
        self.option.is_some() && self.current.is_none()
    }
}

/// Emparelha mods do item/gem actual com os da opção.
///
/// 1. Linhas com texto exactamente igual → lado a lado.
/// 2. Restantes do actual → só esquerda.
/// 3. Restantes da opção → só direita.
pub fn compare_mod_lines(current: &[String], option: &[String]) -> Vec<ModCompareRow> {
    let mut used_opt = vec![false; option.len()];
    let mut rows = Vec::with_capacity(current.len() + option.len());

    for cur in current {
        if let Some(j) = option.iter().position(|o| o == cur) {
            if !used_opt[j] {
                used_opt[j] = true;
                rows.push(ModCompareRow {
                    current: Some(cur.clone()),
                    option: Some(option[j].clone()),
                });
                continue;
            }
        }
        rows.push(ModCompareRow {
            current: Some(cur.clone()),
            option: None,
        });
    }
    for (j, opt) in option.iter().enumerate() {
        if !used_opt[j] {
            rows.push(ModCompareRow {
                current: None,
                option: Some(opt.clone()),
            });
        }
    }
    rows
}

/// Normaliza id vazio / sentinela «Vazio».
pub fn normalize_choice_id<'a>(id: &'a str, empty_id: &str) -> &'a str {
    let t = id.trim();
    if t.is_empty() || t == empty_id {
        ""
    } else {
        t
    }
}

/// `true` se a opção hovered é a mesma escolha já no slot/socket.
pub fn is_same_choice(current_id: &str, option_id: &str, empty_id: &str) -> bool {
    normalize_choice_id(current_id, empty_id) == normalize_choice_id(option_id, empty_id)
}

/// Quando o nome coincide mas os ids diferem, acrescenta um sufixo curto do id
/// para o utilizador distinguir «Ancient Prism» socketed vs stash.
pub fn disambiguate_labels(
    current_id: &str,
    current_label: &str,
    option_id: &str,
    option_label: &str,
    empty_id: &str,
) -> (String, String) {
    let cur_n = normalize_choice_id(current_id, empty_id);
    let opt_n = normalize_choice_id(option_id, empty_id);
    if cur_n.is_empty()
        || opt_n.is_empty()
        || cur_n == opt_n
        || current_label.trim() != option_label.trim()
    {
        return (current_label.to_string(), option_label.to_string());
    }
    (
        format!("{} [{}]", current_label.trim(), short_id(cur_n)),
        format!("{} [{}]", option_label.trim(), short_id(opt_n)),
    )
}

fn short_id(id: &str) -> String {
    let t = id.trim();
    if t.chars().count() <= 6 {
        t.to_string()
    } else {
        t.chars().rev().take(6).collect::<String>().chars().rev().collect()
    }
}

/// Cabeçalho «Se trocares X por Y» / «Se removeres X» / «Se equipares Y».
///
/// `same_choice`: opção hovered = já seleccionado no select (não calcular delta).
pub fn preview_header(
    current_label: &str,
    option_label: &str,
    removing: bool,
) -> String {
    preview_header_ex(current_label, option_label, removing, false)
}

/// Como [`preview_header`], com flag `same_choice`.
/// Rótulo de "sem item" vindo da UI (em qualquer língua do i18n).
fn is_empty_label(s: &str) -> bool {
    s.is_empty() || s == "—" || s.eq_ignore_ascii_case("vazio") || s.eq_ignore_ascii_case("empty")
}

pub fn preview_header_ex(
    current_label: &str,
    option_label: &str,
    removing: bool,
    same_choice: bool,
) -> String {
    let cur = current_label.trim();
    let opt = option_label.trim();
    if same_choice {
        if is_empty_label(cur) {
            return "Already empty".into();
        }
        return format!("Already in this slot: {cur}");
    }
    if removing || is_empty_label(opt) {
        if is_empty_label(cur) {
            return "No item in this slot".into();
        }
        return format!("If you remove {cur} you lose:");
    }
    if is_empty_label(cur) {
        return format!("If you equip {opt}:");
    }
    format!("If you swap {cur} for {opt}:")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_key_includes_all_parts() {
        let k = cache_key(PreviewContext::Jewel, "Jewel#3", "abc", 7);
        assert_eq!(k, "jewel:Jewel#3:abc:v7");
        assert_eq!(PreviewContext::parse("jewel"), Some(PreviewContext::Jewel));
        assert_eq!(PreviewContext::parse("slot"), Some(PreviewContext::Slot));
        assert!(PreviewContext::parse("tema").is_none());
    }

    #[test]
    fn compare_mods_pairs_equals_and_highlights_uniques() {
        let cur = vec!["+10 Life".into(), "+5 Str".into(), "Unique A".into()];
        let opt = vec!["+10 Life".into(), "+8 Dex".into(), "Unique B".into()];
        let rows = compare_mod_lines(&cur, &opt);
        assert_eq!(
            rows,
            vec![
                ModCompareRow {
                    current: Some("+10 Life".into()),
                    option: Some("+10 Life".into()),
                },
                ModCompareRow {
                    current: Some("+5 Str".into()),
                    option: None,
                },
                ModCompareRow {
                    current: Some("Unique A".into()),
                    option: None,
                },
                ModCompareRow {
                    current: None,
                    option: Some("+8 Dex".into()),
                },
                ModCompareRow {
                    current: None,
                    option: Some("Unique B".into()),
                },
            ]
        );
        assert!(rows[1].only_current());
        assert!(rows[3].only_option());
    }

    #[test]
    fn sort_preview_puts_headlines_first() {
        let mut d = vec![
            StatDelta {
                stat: "Armour".into(),
                base: 100.0,
                delta: 50.0,
                pct: 50.0,
            },
            StatDelta {
                stat: "CombinedDPS".into(),
                base: 1000.0,
                delta: 10.0,
                pct: 1.0,
            },
            StatDelta {
                stat: "Life".into(),
                base: 200.0,
                delta: -5.0,
                pct: -2.5,
            },
            StatDelta {
                stat: "FooStat".into(),
                base: 1.0,
                delta: 100.0,
                pct: 100.0,
            },
        ];
        sort_preview_deltas(&mut d);
        assert_eq!(d[0].stat, "CombinedDPS");
        assert_eq!(d[1].stat, "Life");
        assert_eq!(d[2].stat, "Armour");
        assert_eq!(d[3].stat, "FooStat");
    }

    #[test]
    fn preview_header_variants() {
        assert_eq!(
            preview_header("Ring A", "Ring B", false),
            "If you swap Ring A for Ring B:"
        );
        assert_eq!(
            preview_header("Jewel X", "Vazio", false),
            "If you remove Jewel X you lose:"
        );
        assert_eq!(
            preview_header("—", "New Item", false),
            "If you equip New Item:"
        );
        assert_eq!(
            preview_header("", "", true),
            "No item in this slot"
        );
        assert_eq!(
            preview_header_ex("Ancient Prism", "Ancient Prism", false, true),
            "Already in this slot: Ancient Prism"
        );
    }

    #[test]
    fn same_choice_and_disambiguate() {
        let empty = "__empty__";
        assert!(is_same_choice("abc", "abc", empty));
        assert!(is_same_choice("", empty, empty));
        assert!(!is_same_choice("a", "b", empty));
        let (c, o) = disambiguate_labels(
            "id-aaaaaa",
            "Ancient Prism",
            "id-bbbbbb",
            "Ancient Prism",
            empty,
        );
        assert_ne!(c, o);
        assert!(c.contains('['));
        assert!(o.contains('['));
        let (c2, o2) =
            disambiguate_labels("x", "Ring A", "y", "Ring B", empty);
        assert_eq!(c2, "Ring A");
        assert_eq!(o2, "Ring B");
    }
}
