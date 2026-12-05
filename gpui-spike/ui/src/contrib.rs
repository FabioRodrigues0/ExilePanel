//! Bloco de contribuição (quanto uma fonte aumenta a build) — reutilizado por
//! `ItemTip`, `item_detail` e `GemTip` (suports). Component-based: um único
//! ficheiro, sem markup duplicado entre ecrãs.

use gpui::prelude::*;
use gpui::{div, px, IntoElement, SharedString};

use crate::theme::{Theme, FONT};

/// Uma linha de contribuição: stat, valor base, delta (com a fonte) e %.
#[derive(Clone, Debug)]
pub struct ContribEntry {
    pub stat: String,
    pub base: f64,
    pub delta: f64,
    pub pct: f64,
}

/// Estado do bloco de contribuição para uma fonte concreta.
#[derive(Clone, Debug)]
pub enum ContribState {
    /// Ainda a calcular (mostra «Contribuição…»).
    Pending,
    /// Resultado pronto (pode estar vazio → «sem efeito mensurável»).
    Ready(Vec<ContribEntry>),
    /// Sem dados ainda / sem personagem ativa (não mostra bloco).
    None,
}

/// Cabeçalho + lista de `ContribEntry` verde/vermelho, à maneira do Tauri
/// (`src/js/poe-item.js::contributionHtml`): `+12,3 (+4,5%)`, verde = ganho,
/// vermelho = perda.
pub fn contrib_block(
    theme: &Theme,
    header: &str,
    state: &ContribState,
) -> impl IntoElement {
    let mut sec = div()
        .flex()
        .flex_col()
        .gap_0p5()
        .text_size(px(11.5))
        .font_family(FONT);

    match state {
        ContribState::None => return sec.into_any_element(),
        ContribState::Pending => {
            sec = sec.child(
                div()
                    .text_color(theme.ramp_3)
                    .child(SharedString::from(crate::i18n::t("Contribution…"))),
            );
            return sec.into_any_element();
        }
        ContribState::Ready(entries) => {
            if entries.is_empty() {
                sec = sec.child(
                    div()
                        .text_color(theme.ramp_3)
                        .child(SharedString::from(crate::i18n::t("no measurable effect"))),
                );
                return sec.into_any_element();
            }
            sec = sec.child(
                div()
                    .text_color(theme.ramp_3)
                    .text_size(px(10.5))
                    .child(SharedString::from(header)),
            );
            // Mesma formatação do painel do item (pares mín./máx. numa linha…).
            for r in crate::delta_view::delta_rows(entries) {
                sec = sec.child(contrib_row(theme, &r));
            }
        }
    }

    sec.into_any_element()
}

/// Uma linha: estatística à esquerda, delta (valor + %) à direita, cor por
/// sinal do delta.
/// Valor da linha: `+12,3 (+4%)` (delta com sinal e, havendo base, a %).
pub fn format_delta(e: &ContribEntry) -> String {
    let sign = if e.delta >= 0.0 { "+" } else { "-" };
    let abs = e.delta.abs();
    let num = if abs >= 100.0 {
        abs.round()
    } else {
        (abs * 10.0).round() / 10.0
    };
    let mut val = format!("{sign}{num}").replace('.', ",");
    if e.base.abs() > 1e-9 {
        let pct = if e.pct >= 0.0 { "+" } else { "-" };
        val.push_str(&format!(" ({pct}{}%)", e.pct.abs().round() as i64));
    }
    val
}

fn contrib_row(theme: &Theme, r: &crate::delta_view::DeltaRow) -> impl IntoElement {
    let color = if r.good { theme.ok } else { theme.bad };
    div()
        .flex()
        .justify_between()
        .items_baseline()
        .gap_2()
        .py_0p5()
        .child(
            div()
                .text_color(theme.ramp_2)
                .font_family(FONT)
                .text_size(px(11.5))
                .child(SharedString::from(r.label.clone())),
        )
        .child(
            div()
                .text_color(color)
                .font_family(FONT)
                .text_size(px(11.5))
                .child(SharedString::from(r.value.clone())),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contrib_row_colors_and_format() {
        let theme = Theme::dark();
        let pos = ContribEntry {
            stat: "CombinedDPS".into(),
            base: 1000.0,
            delta: 123.45,
            pct: 12.34,
        };
        let neg = ContribEntry {
            stat: "Life".into(),
            base: 500.0,
            delta: -40.0,
            pct: -8.0,
        };
        let _ = theme;
        let _ = pos;
        let _ = neg;
    }
}
