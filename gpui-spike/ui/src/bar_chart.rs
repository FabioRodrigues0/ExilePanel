//! Gráfico de barras horizontal simples (só `div`s — sem crates de charts).

use gpui::{div, prelude::*, px, IntoElement, SharedString};

use crate::theme::{Theme, FONT};

/// Uma barra: rótulo à esquerda, barra proporcional, valor à direita.
#[derive(Clone)]
pub struct BarDatum {
    pub label: SharedString,
    pub value: f64,
    pub value_label: SharedString,
}

/// Lista de barras horizontais. `max_bar_px` = largura da barra a 100%.
pub fn bar_chart(theme: &Theme, bars: &[BarDatum], max_bar_px: f32) -> impl IntoElement {
    let max_v = bars
        .iter()
        .map(|b| b.value)
        .fold(0.0_f64, f64::max)
        .max(1.0);

    let mut col = div().flex().flex_col().gap_1();
    for b in bars {
        let frac = (b.value / max_v).clamp(0.0, 1.0) as f32;
        col = col.child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .w(px(110.0))
                        .text_color(theme.ramp_3)
                        .font_family(FONT)
                        .text_size(px(10.0))
                        .child(b.label.clone()),
                )
                .child(
                    div()
                        .flex_1()
                        .h(px(10.0))
                        .rounded_xs()
                        .bg(theme.bg_0)
                        .child(
                            div()
                                .h_full()
                                .w(px(frac * max_bar_px))
                                .rounded_xs()
                                .bg(theme.focus),
                        ),
                )
                .child(
                    div()
                        .text_color(theme.fg_0)
                        .font_family(FONT)
                        .text_size(px(11.0))
                        .child(b.value_label.clone()),
                ),
        );
    }
    col
}
