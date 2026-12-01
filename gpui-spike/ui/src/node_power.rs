//! Resumo do caminho / âncora no hover da árvore («N pts · X/pt»).

use gpui::prelude::*;
use gpui::{div, px, IntoElement, SharedString};

use crate::theme::{Theme, FONT};

/// Linha de resumo sob o bloco de contribuição do caminho.
pub fn path_summary_line(
    theme: &Theme,
    allocated_node: bool,
    count: usize,
    head_delta: Option<(String, f64)>,
) -> impl IntoElement {
    if count <= 1 {
        return div().into_any_element();
    }
    let label = if allocated_node {
        crate::i18n::tf("Anchored ({} pts)", &[&count])
    } else {
        crate::i18n::tf("Path ({} pts)", &[&count])
    };
    let (text, color) = match head_delta {
        Some((stat, delta)) => {
            let pos = delta >= 0.0;
            let sign = if pos { "+" } else { "" };
            let abs = delta.abs();
            let num = if abs >= 100.0 {
                format!("{}", abs.round() as i64)
            } else {
                format!("{:.1}", (abs * 10.0).round() / 10.0).replace('.', ",")
            };
            let per = if abs >= 100.0 {
                format!("{}", (abs / count as f64).round() as i64)
            } else {
                format!("{:.1}", ((abs / count as f64) * 10.0).round() / 10.0).replace('.', ",")
            };
            let t = format!("{label}: {sign}{num} {stat} ({sign}{per}/pt)");
            let c = if pos { theme.ok } else { theme.bad };
            (t, c)
        }
        None => (label, theme.ramp_3),
    };
    div()
        .mt_1()
        .text_color(color)
        .font_family(FONT)
        .text_size(px(11.0))
        .child(SharedString::from(text))
        .into_any_element()
}
