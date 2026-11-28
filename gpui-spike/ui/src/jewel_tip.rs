//! Cabeçalho de tooltip de jewel no socket da árvore.
//!
//! O tooltip completo vive no `app-gpui` (reutiliza o padrão visual de
//! `ItemTip` / raridade). Aqui só exponemos a cor de raridade partilhada
//! para o canvas / overlays não dependerem do ecrã Items.

use gpui::Hsla;

use crate::theme::Theme;

/// Cor do nome da jewel conforme raridade (GGG / ItemTip).
pub fn jewel_rarity_color(th: &Theme, rarity: &str) -> Hsla {
    match rarity.to_ascii_lowercase().as_str() {
        "unique" => th.c_unique,
        "rare" => th.c_rare,
        "magic" => th.c_magic,
        "currency" => th.c_currency,
        _ => th.fg_0,
    }
}
