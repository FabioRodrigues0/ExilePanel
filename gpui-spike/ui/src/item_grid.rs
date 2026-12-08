//! Grelha de cartões de item (ícone + nome por raridade + valor).
//!
//! Reutiliza [`ValuedItem`] / tooltip do `valued_item_list` — o ecrã só preenche dados.

use gpui::{div, prelude::*, px, IntoElement, SharedString};

use crate::item_icon::item_icon;
use crate::theme::{Theme, FONT};
use crate::valued_item_list::ValuedItem;

/// Cartão compacto: ícone + nome (cor da raridade) + valor / «sem valor».
pub fn valued_item_card(
    theme: &Theme,
    item: &ValuedItem,
    card_id: impl Into<SharedString>,
) -> impl IntoElement {
    let name_color = item
        .rarity
        .as_ref()
        .map(|r| theme.rarity(r.as_ref()))
        .unwrap_or(theme.fg_0);

    let mut body = div()
        .flex()
        .flex_col()
        .gap_0p5()
        .min_w(px(0.0))
        .child(
            div()
                .text_color(name_color)
                .font_family(FONT)
                .text_size(px(12.0))
                .overflow_hidden()
                .child(item.name.clone()),
        )
        .child(
            div()
                .text_color(if item.value_label.as_ref() == "sem valor" {
                    theme.ramp_3
                } else {
                    theme.c_currency
                })
                .font_family(FONT)
                .text_size(px(11.0))
                .child(item.value_label.clone()),
        );
    if let Some(sub) = &item.subtitle {
        body = body.child(
            div()
                .text_color(theme.ramp_3)
                .font_family(FONT)
                .text_size(px(10.0))
                .child(sub.clone()),
        );
    }

    let mut card = div()
        .id(card_id.into())
        .flex()
        .items_start()
        .gap_2()
        .px_2()
        .py_1p5()
        .rounded_xs()
        .border_1()
        .border_color(theme.line_0)
        .bg(theme.surface_card)
        .w(px(200.0))
        .child(item_icon(
            theme,
            item.icon_path.as_deref(),
            40.0,
            40.0,
        ))
        .child(body);

    if item.tooltip.is_some() {
        card = card.cursor_pointer().hover(|s| s.bg(theme.surface_hover));
    }
    if let Some(tip) = item.tooltip.clone() {
        card = card.tooltip(move |window, app| (tip)(window, app));
    }
    card
}

/// Grelha ~3 colunas (flex-wrap; em janela estreita cai para 2).
pub fn valued_item_grid(
    theme: &Theme,
    id: impl Into<SharedString>,
    items: &[ValuedItem],
    max_h: f32,
) -> impl IntoElement {
    let mut grid = div()
        .id(id.into())
        .flex()
        .flex_wrap()
        .gap_2()
        .max_h(px(max_h))
        .overflow_y_scroll();
    for (i, it) in items.iter().enumerate() {
        grid = grid.child(valued_item_card(
            theme,
            it,
            SharedString::from(format!("valued-card-{i}")),
        ));
    }
    grid
}
