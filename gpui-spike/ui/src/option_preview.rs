//! Painel de preview ao hover duma opção num [`crate::Select`].
//!
//! Mostra cabeçalho «Se trocares A por B», linhas de delta verde/vermelho, e
//! comparação lado-a-lado de mods (estilo `ItemTip`). Dados puros vêm do
//! caller (`core::select_preview`); este ficheiro só renderiza.

use gpui::{div, prelude::*, px, IntoElement, SharedString};

use crate::contrib::{ContribEntry, ContribState, contrib_block};
use crate::theme::{Theme, FONT};

/// Uma linha da comparação de mods (actual | opção).
#[derive(Clone, Debug)]
pub struct PreviewModRow {
    pub current: Option<String>,
    pub option: Option<String>,
}

/// Dados prontos para o painel (sem I/O).
#[derive(Clone, Debug)]
pub struct OptionPreviewData {
    pub header: String,
    pub deltas: ContribState,
    pub current_label: String,
    pub option_label: String,
    pub mod_rows: Vec<PreviewModRow>,
}

/// Painel compacto ao lado do menu do Select.
pub fn option_preview(theme: &Theme, data: &OptionPreviewData) -> impl IntoElement {
    let th = theme.clone();
    let mut root = div()
        .id("select-option-preview")
        .flex()
        .flex_col()
        .gap_1()
        .min_w(px(260.0))
        .max_w(px(420.0))
        .max_h(px(360.0))
        .overflow_y_scroll()
        .px_2()
        .py_1p5()
        .rounded_xs()
        .border_1()
        .border_color(th.line_1)
        .bg(th.bg_0)
        .occlude()
        .shadow_md()
        .font_family(FONT);

    root = root.child(
        div()
            .text_color(th.fg_0)
            .text_size(px(12.0))
            .child(SharedString::from(data.header.clone())),
    );

    match &data.deltas {
        ContribState::Pending => {
            root = root.child(
                div()
                    .text_color(th.ramp_3)
                    .text_size(px(11.5))
                    .child(SharedString::from("A calcular…")),
            );
        }
        ContribState::None => {}
        ContribState::Ready(_) => {
            root = root.child(contrib_block(&th, "Delta na build", &data.deltas));
        }
    }

    if !data.mod_rows.is_empty() {
        root = root.child(mod_compare_block(&th, data));
    }

    root
}

fn mod_compare_block(theme: &Theme, data: &OptionPreviewData) -> impl IntoElement {
    let th = theme.clone();
    let mut block = div()
        .flex()
        .flex_col()
        .gap_0p5()
        .mt_1()
        .pt_1()
        .border_t_1()
        .border_color(th.line_0);

    block = block.child(
        div()
            .flex()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .text_color(th.ramp_3)
                    .text_size(px(10.5))
                    .child(SharedString::from(truncate_label(&data.current_label))),
            )
            .child(
                div()
                    .flex_1()
                    .text_color(th.ramp_3)
                    .text_size(px(10.5))
                    .child(SharedString::from(truncate_label(&data.option_label))),
            ),
    );

    for row in &data.mod_rows {
        let only_cur = row.current.is_some() && row.option.is_none();
        let only_opt = row.option.is_some() && row.current.is_none();
        let cur_color = if only_cur { th.bad } else { th.ramp_2 };
        let opt_color = if only_opt { th.ok } else { th.ramp_2 };
        block = block.child(
            div()
                .flex()
                .gap_2()
                .items_start()
                .child(
                    div()
                        .flex_1()
                        .text_color(cur_color)
                        .text_size(px(11.0))
                        .child(SharedString::from(
                            row.current.clone().unwrap_or_default(),
                        )),
                )
                .child(
                    div()
                        .flex_1()
                        .text_color(opt_color)
                        .text_size(px(11.0))
                        .child(SharedString::from(
                            row.option.clone().unwrap_or_default(),
                        )),
                ),
        );
    }

    block
}

fn truncate_label(s: &str) -> String {
    let t = s.trim();
    if t.chars().count() <= 28 {
        t.to_string()
    } else {
        let mut out: String = t.chars().take(27).collect();
        out.push('…');
        out
    }
}

/// Atalho: estado Pending com cabeçalho já conhecido.
pub fn pending_preview(header: impl Into<String>, current: &str, option: &str) -> OptionPreviewData {
    OptionPreviewData {
        header: header.into(),
        deltas: ContribState::Pending,
        current_label: current.to_string(),
        option_label: option.to_string(),
        mod_rows: Vec::new(),
    }
}

/// Converte entradas de contrib já calculadas.
pub fn ready_from_entries(
    header: impl Into<String>,
    current: &str,
    option: &str,
    entries: Vec<ContribEntry>,
    mod_rows: Vec<PreviewModRow>,
) -> OptionPreviewData {
    OptionPreviewData {
        header: header.into(),
        deltas: ContribState::Ready(entries),
        current_label: current.to_string(),
        option_label: option.to_string(),
        mod_rows,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncate_short_and_long() {
        assert_eq!(truncate_label("abc"), "abc");
        let long = "abcdefghijklmnopqrstuvwxyz0123456789";
        let t = truncate_label(long);
        assert!(t.ends_with('…'));
        assert!(t.chars().count() <= 28);
    }
}
