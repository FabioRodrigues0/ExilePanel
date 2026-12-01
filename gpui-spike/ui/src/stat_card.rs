//! Cartão de totais / stats reutilizável (wealth, snapshot, KPIs).

use gpui::{div, prelude::*, px, IntoElement, SharedString};

use crate::components::currency_amount;
use crate::theme::{Theme, FONT};

/// Cabeçalho de secção curto (label muted).
pub fn section_label(theme: &Theme, title: impl Into<SharedString>) -> impl IntoElement {
    div()
        .text_color(theme.ramp_2)
        .font_family(FONT)
        .text_size(px(12.0))
        .child(title.into())
}

/// Texto de ajuda / empty-state muted.
pub fn muted_hint(theme: &Theme, text: impl Into<SharedString>) -> impl IntoElement {
    div()
        .text_color(theme.ramp_3)
        .font_family(FONT)
        .text_size(px(12.0))
        .child(text.into())
}

/// Erro visível na UI (sem panic).
pub fn error_text(theme: &Theme, text: impl Into<SharedString>) -> impl IntoElement {
    div()
        .text_color(theme.bad)
        .font_family(FONT)
        .text_size(px(12.0))
        .child(crate::i18n::tr(&text.into()))
}

/// Totais de wealth: primary grande + secondary ≈ + caption opcional
/// (ex. data do snapshot).
pub fn wealth_totals(
    theme: &Theme,
    primary: f64,
    primary_currency: &str,
    secondary: f64,
    secondary_currency: &str,
    caption: Option<SharedString>,
) -> impl IntoElement {
    let mut col = div().flex().flex_col().gap_1().child(
        div()
            .flex()
            .items_baseline()
            .gap_3()
            .child(currency_amount(theme, primary, primary_currency))
            .child(
                div()
                    .text_color(theme.ramp_2)
                    .font_family(FONT)
                    .text_size(px(13.0))
                    .child(format!(
                        "≈ {:.2} {}",
                        secondary, secondary_currency
                    )),
            ),
    );
    if let Some(cap) = caption {
        col = col.child(
            div()
                .text_color(theme.ramp_3)
                .font_family(FONT)
                .text_size(px(11.0))
                .child(cap),
        );
    }
    col
}

/// Linha label ↔ valor (breakdown por tab, KPI simples).
pub fn kv_row(
    theme: &Theme,
    label: impl Into<SharedString>,
    value: impl Into<SharedString>,
) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .justify_between()
        .px_1()
        .py_0p5()
        .border_b_1()
        .border_color(theme.line_0)
        .child(
            div()
                .text_color(theme.fg_0)
                .font_family(FONT)
                .text_size(px(12.0))
                .child(label.into()),
        )
        .child(
            div()
                .text_color(theme.ramp_2)
                .font_family(FONT)
                .text_size(px(11.0))
                .child(value.into()),
        )
}
