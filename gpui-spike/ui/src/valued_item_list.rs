//! Lista de items com valor (+ fonte opcional) — wealth breakdown / sell-finder.

use std::path::PathBuf;
use std::sync::Arc;

use gpui::{
    div, prelude::*, px, AnyView, App, Div, IntoElement, SharedString, Window,
};

use crate::components::badge;
use crate::item_icon::item_icon;
use crate::theme::{Theme, FONT};

/// Builder de tooltip por linha (corre fora do render do ecrã).
pub type ValuedItemTooltip =
    Arc<dyn Fn(&mut Window, &mut App) -> AnyView + Send + Sync>;

/// Uma linha / cartão: nome, subtítulo opcional, badge de fonte, valor.
#[derive(Clone)]
pub struct ValuedItem {
    pub name: SharedString,
    pub subtitle: Option<SharedString>,
    /// Fonte do preço (`stored` / `ninja`) — mostrada como badge na lista.
    pub source: Option<SharedString>,
    pub value_label: SharedString,
    /// Tooltip opcional (ex. card completo do item no sell-finder).
    pub tooltip: Option<ValuedItemTooltip>,
    /// Raridade para `Theme::rarity` (nome colorido). `None` → `fg_0`.
    pub rarity: Option<SharedString>,
    /// Arte local em cache; `None` → placeholder.
    pub icon_path: Option<PathBuf>,
}

fn source_badge(theme: &Theme, source: &str) -> impl IntoElement {
    let color = match source {
        "stored" => theme.ok,
        "ninja" => theme.focus,
        _ => theme.ramp_2,
    };
    badge(theme, source.to_string(), Some(color))
}

/// Linha única reutilizável. `row_id` é obrigatório se houver tooltip
/// (GPUI: `InteractiveElement::tooltip` exige elemento com id).
pub fn valued_item_row(
    theme: &Theme,
    item: &ValuedItem,
    row_id: impl Into<SharedString>,
) -> impl IntoElement {
    let name_color = item
        .rarity
        .as_ref()
        .map(|r| theme.rarity(r.as_ref()))
        .unwrap_or(theme.fg_0);

    let mut text_col = div().flex().flex_col().gap_0p5().child(
        div()
            .text_color(name_color)
            .font_family(FONT)
            .text_size(px(12.0))
            .child(item.name.clone()),
    );
    if item.subtitle.is_some() || item.source.is_some() {
        let mut meta = div().flex().items_center().gap_1();
        if let Some(src) = &item.source {
            meta = meta.child(source_badge(theme, src.as_ref()));
        }
        if let Some(sub) = &item.subtitle {
            meta = meta.child(
                div()
                    .text_color(theme.ramp_3)
                    .font_family(FONT)
                    .text_size(px(10.0))
                    .child(sub.clone()),
            );
        }
        text_col = text_col.child(meta);
    }

    let left = div()
        .flex()
        .items_center()
        .gap_2()
        .child(item_icon(
            theme,
            item.icon_path.as_deref(),
            28.0,
            28.0,
        ))
        .child(text_col);

    let mut row = div()
        .id(row_id.into())
        .flex()
        .items_center()
        .justify_between()
        .px_1()
        .py_0p5()
        .border_b_1()
        .border_color(theme.line_0)
        .child(left)
        .child(
            div()
                .text_color(theme.c_currency)
                .font_family(FONT)
                .text_size(px(12.0))
                .child(item.value_label.clone()),
        );

    if item.tooltip.is_some() {
        row = row.cursor_pointer().hover(|s| s.bg(theme.surface_hover));
    }
    if let Some(tip) = item.tooltip.clone() {
        row = row.tooltip(move |window, app| (tip)(window, app));
    }
    row
}

/// Lista scrollável de `ValuedItem`. Precisa de `id` para `overflow_y_scroll`.
pub fn valued_item_list(
    theme: &Theme,
    id: impl Into<SharedString>,
    items: &[ValuedItem],
    max_h: f32,
) -> impl IntoElement {
    let mut list = div()
        .id(id.into())
        .flex()
        .flex_col()
        .gap_0p5()
        .max_h(px(max_h))
        .overflow_y_scroll();
    for (i, it) in items.iter().enumerate() {
        list = list.child(valued_item_row(
            theme,
            it,
            SharedString::from(format!("valued-row-{i}")),
        ));
    }
    list
}

/// Linha seleccionável (tabs da stash, etc.) — devolve `Div` para o caller
/// encadear `.id(...)` / `.on_click(...)`.
pub fn selectable_row(theme: &Theme, selected: bool) -> Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .px_2()
        .py_1()
        .rounded_xs()
        .cursor_pointer()
        .bg(if selected { theme.bg_2 } else { theme.bg_1 })
        .hover(|s| s.bg(theme.bg_2))
        .border_b_1()
        .border_color(theme.line_0)
}

/// Conteúdo esquerdo/direito típico duma `selectable_row`.
pub fn selectable_row_labels(
    theme: &Theme,
    primary: impl Into<SharedString>,
    secondary: impl Into<SharedString>,
    selected: bool,
) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .justify_between()
        .w_full()
        .gap_1()
        .child(
            div()
                .text_color(if selected {
                    theme.c_rare
                } else {
                    theme.fg_0
                })
                .font_family(FONT)
                .text_size(px(12.0))
                .overflow_hidden()
                .child(primary.into()),
        )
        .child(
            div()
                .text_color(theme.ramp_3)
                .font_family(FONT)
                .text_size(px(10.0))
                .overflow_hidden()
                .child(secondary.into()),
        )
}
