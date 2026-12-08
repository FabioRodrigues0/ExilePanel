// Constantes do PoE2 1.0 (patch notes oficiais 1.0.0) que o motor tem
// hardcoded. Só PoE2: o PoE1 continua com os seus valores nos próprios
// caminhos (`game == "poe1"`).
//
// Estes valores são FALLBACKS: os da game data (`game_constants.misc` do
// Admin, reimportados do .data) ganham sempre. Lista do que falta confirmar
// em `briefs/poe2-1.0/TO-CONFIRM.md`.

/// Duração base do Poison (s). Antes 2.
// 1.0 official notes; confirm against .data
pub const POISON_DURATION_BASE: f64 = 4.;

/// Duração base do Bleeding em monstros (s). Antes 5.
// 1.0 official notes; confirm against .data
pub const BLEED_DURATION_BASE: f64 = 8.;

/// Magnitude base do Bleeding: fração do dano Physical pré-mitigação do Hit
/// por segundo. Antes 0,15.
// 1.0 official notes; confirm against .data
pub const BLEED_PERCENT_BASE: f64 = 0.30;

/// Duração base do Ignite (s). Antes 4.
// 1.0 official notes; confirm against .data
pub const IGNITE_DURATION_BASE: f64 = 5.;

/// Limite de quality dos items (%). Antes sem limite no editor (100).
// 1.0 official notes; confirm against .data
pub const ITEM_QUALITY_CAP: i64 = 50;

/// "Added Attack Time" (substitui o Total Attack Time em todas as skills):
/// soma-se ao tempo base do ataque ANTES da attack speed, e por isso escala com
/// ela. `true` = regra 1.0; o Total Attack Time antigo somava-se depois.
// 1.0 official notes; confirm against .data
pub const ADDED_ATTACK_TIME_SCALES_WITH_SPEED: bool = true;

/// Duração base do ailment com dano (fallback quando a game data não a tem).
pub fn ailment_duration_base(ail: &str) -> f64 {
    match ail {
        "Bleed" => BLEED_DURATION_BASE,
        "Poison" => POISON_DURATION_BASE,
        _ => IGNITE_DURATION_BASE,
    }
}

/// Limite de quality do item para o jogo (PoE1 mantém 100).
pub fn item_quality_cap(game: &str) -> i64 {
    if game == "poe2" {
        ITEM_QUALITY_CAP
    } else {
        100
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valores_1_0() {
        assert_eq!(ailment_duration_base("Poison"), 4.);
        assert_eq!(ailment_duration_base("Bleed"), 8.);
        assert_eq!(ailment_duration_base("Ignite"), 5.);
        assert_eq!(BLEED_PERCENT_BASE, 0.30);
        assert_eq!(item_quality_cap("poe2"), 50);
        assert_eq!(item_quality_cap("poe1"), 100);
    }
}
