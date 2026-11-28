//! Badge compacto de upgrades por slot («▲ 3»).

use gpui::{div, prelude::*, px, IntoElement, SharedString};

use crate::theme::{Theme, FONT};

/// Dados de apresentação do indicador por slot.
#[derive(Clone, Debug)]
pub struct UpgradeBadgeData {
    /// Quantos upgrades para este slot.
    pub count: usize,
    /// Melhor ganho legível (ex. `+120 CombinedDPS`).
    pub best_gain_label: SharedString,
    /// Linhas curtas p/ tooltip (nome + ganho).
    pub tip_lines: Vec<SharedString>,
}

/// Ponto/badge «▲ N» — o chamador posiciona (canto do slot) e liga o tooltip.
pub fn upgrade_badge(theme: &Theme, data: &UpgradeBadgeData) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .gap_0p5()
        .px_1()
        .py_0p5()
        .rounded_xs()
        .border_1()
        .border_color(theme.c_rare)
        .bg(theme.bg_0)
        .text_color(theme.c_rare)
        .font_family(FONT)
        .text_size(px(9.0))
        .child(SharedString::from(format!("▲ {}", data.count)))
}
