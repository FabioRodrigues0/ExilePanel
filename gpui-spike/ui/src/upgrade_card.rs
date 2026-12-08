//! Cartão de upgrade do stash — nome/raridade, slot, substitui, deltas.

use std::path::PathBuf;
use std::sync::Arc;

use gpui::{
    div, prelude::*, px, AnyView, App, IntoElement, SharedString, Window,
};

use crate::components::badge;
use crate::item_icon::item_icon;
use crate::theme::{Theme, FONT};

/// Builder de tooltip do cartão (corre fora do render do ecrã).
pub type UpgradeCardTooltip = Arc<dyn Fn(&mut Window, &mut App) -> AnyView + Send + Sync>;

/// Uma linha de delta a mostrar no cartão (stat + valor já formatado, com
/// a mesma formatação dos outros deltas — ver `delta_view::delta_rows`).
#[derive(Clone, Debug)]
pub struct UpgradeDeltaLine {
    pub stat: SharedString,
    pub value: SharedString,
    /// `true` = ganho (verde).
    pub good: bool,
}

impl From<crate::delta_view::DeltaRow> for UpgradeDeltaLine {
    fn from(r: crate::delta_view::DeltaRow) -> Self {
        Self { stat: r.label.into(), value: r.value.into(), good: r.good }
    }
}

/// Dados de apresentação dum upgrade (sem dependência do core).
#[derive(Clone)]
pub struct UpgradeCardData {
    /// Id estável p/ o elemento GPUI (tooltip exige id único).
    pub id: SharedString,
    pub name: SharedString,
    pub rarity: SharedString,
    pub slot: Option<SharedString>,
    pub replaces: Option<SharedString>,
    pub deltas: Vec<UpgradeDeltaLine>,
    pub lines_matched: usize,
    pub lines_total: usize,
    /// Caminho local da arte (já em cache); `None` = placeholder.
    pub icon_path: Option<PathBuf>,
    /// Tooltip completo do item (ex. `ItemTip`).
    pub tooltip: Option<UpgradeCardTooltip>,
}

/// Cartão compacto: ícone + nome colorido, meta, deltas **uma por linha**, coverage.
pub fn upgrade_card(theme: &Theme, data: &UpgradeCardData) -> impl IntoElement {
    let rarity_color = theme.rarity(data.rarity.as_ref());

    let mut head_text = div().flex().flex_col().gap_0p5().child(
        div()
            .text_color(rarity_color)
            .font_family(FONT)
            .text_size(px(13.0))
            .child(data.name.clone()),
    );

    let mut meta = div().flex().items_center().gap_1().flex_wrap();
    if let Some(slot) = &data.slot {
        meta = meta.child(badge(theme, slot.clone(), Some(theme.ramp_2)));
    }
    if let Some(repl) = &data.replaces {
        meta = meta.child(
            div()
                .text_color(theme.ramp_3)
                .font_family(FONT)
                .text_size(px(10.0))
                .child(crate::i18n::tf("replaces: {}", &[&repl])),
        );
    }
    head_text = head_text.child(meta);

    let head = div()
        .flex()
        .items_start()
        .gap_2()
        .child(item_icon(
            theme,
            data.icon_path.as_deref(),
            36.0,
            36.0,
        ))
        .child(head_text);

    // Uma comparação por linha (não flex_wrap numa única row).
    let mut deltas_col = div().flex().flex_col().gap_0p5().mt_1();
    for d in data.deltas.iter().take(8) {
        deltas_col = deltas_col.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .text_color(theme.ramp_3)
                        .font_family(FONT)
                        .text_size(px(10.0))
                        .child(d.stat.clone()),
                )
                .child(
                    div()
                        .text_color(if d.good { theme.ok } else { theme.bad })
                        .font_family(FONT)
                        .text_size(px(10.5))
                        .child(d.value.clone()),
                ),
        );
    }

    let mut card = div()
        .flex()
        .flex_col()
        .gap_1()
        .px_2()
        .py_1p5()
        .rounded_xs()
        .border_b_1()
        .border_color(theme.line_0)
        .child(head)
        .child(deltas_col);

    if data.lines_total > 0 && data.lines_matched < data.lines_total {
        let pct = (100 * data.lines_matched) / data.lines_total;
        card = card.child(
            div()
                .text_color(theme.warn)
                .font_family(FONT)
                .text_size(px(10.0))
                .child(crate::i18n::tf("mods mapped {}/{} ({}%)", &[&data.lines_matched, &data.lines_total, &pct])),
        );
    }

    // Tooltip exige id no InteractiveElement.
    let mut wrap = div().id(data.id.clone());
    if data.tooltip.is_some() {
        wrap = wrap.cursor_pointer().hover(|s| s.bg(theme.surface_hover));
    }
    if let Some(tip) = data.tooltip.clone() {
        wrap = wrap.tooltip(move |window, app| (tip)(window, app));
    }
    wrap.child(card)
}
