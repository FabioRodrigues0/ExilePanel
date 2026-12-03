//! Peças de UI da pré-visualização de uma árvore passiva ainda não lançada
//! (seletor segmentado, cartão de hover de um nó e lista lateral de nós
//! conhecidos sem posição). Sem estado: o ecrã que as usa liga os cliques.

use gpui::{div, prelude::*, px, Div, SharedString, Stateful};

use crate::i18n::{t, tf, tr};
use crate::theme::{Theme, FONT};

/// Um segmento de um seletor (o chamador liga `on_mouse_down`).
pub fn segment_pill(
    th: &Theme,
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    selected: bool,
) -> Stateful<Div> {
    div()
        .id(id.into())
        .px_2()
        .py_1()
        .bg(if selected { th.bg_3 } else { th.bg_2 })
        .text_sm()
        .text_color(if selected { th.focus } else { th.fg_0 })
        .font_family(FONT)
        .cursor_pointer()
        .hover(|s| s.bg(th.bg_3))
        .child(label.into())
}

/// Contentor de um grupo de `segment_pill` (cantos e borda comuns).
pub fn segment_group(th: &Theme) -> Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .rounded_md()
        .overflow_hidden()
        .border_1()
        .border_color(th.line_1)
}

/// Dados do cartão de hover de um nó da pré-visualização.
pub struct PreviewNodeCard<'a> {
    /// `None` = nó ainda não revelado.
    pub name: Option<&'a str>,
    pub stats: &'a [String],
    /// Opções de um nó de escolha (cada opção = linhas de stats).
    pub choices: &'a [Vec<String>],
    /// Descrição do aspeto do nó (tamanho / moldura), já traduzida.
    pub kind_label: String,
    pub allocated: bool,
    /// Número do nó no grafo do planner (árvore principal), p/ identificação.
    pub number: Option<usize>,
}

/// Cartão de hover (o chamador posiciona-o com `absolute`/`left`/`top`).
pub fn preview_node_card(th: &Theme, c: &PreviewNodeCard) -> Div {
    let mut panel = div()
        .w(px(300.0))
        .p_3()
        .bg(th.bg_1)
        .border_1()
        .border_color(th.line_1)
        .rounded_md()
        .font_family(FONT);
    match c.name {
        Some(name) => {
            panel = panel.child(
                div()
                    .text_color(th.c_rare)
                    .text_size(px(14.0))
                    .child(name.to_string()),
            );
        }
        None => {
            panel = panel.child(
                div()
                    .text_color(th.ramp_2)
                    .text_size(px(13.0))
                    .child(t("Not revealed yet")),
            );
        }
    }
    let kind = match c.number {
        Some(n) => format!("{} · {}", tf("Node {}", &[&n]), c.kind_label),
        None => c.kind_label.clone(),
    };
    panel = panel.child(
        div()
            .mt_0p5()
            .text_color(th.ramp_3)
            .text_size(px(10.0))
            .child(kind),
    );
    for s in c.stats {
        panel = panel.child(
            div()
                .mt_1()
                .text_color(th.c_magic)
                .text_size(px(11.0))
                .child(s.clone()),
        );
    }
    if !c.choices.is_empty() {
        panel = panel.child(
            div()
                .mt_2()
                .text_color(th.ramp_2)
                .text_size(px(10.0))
                .child(t("Select one option to allocate")),
        );
        for (i, opt) in c.choices.iter().enumerate() {
            let mut row = div()
                .mt_1()
                .flex()
                .flex_row()
                .gap_2()
                .child(
                    div()
                        .text_color(th.ramp_2)
                        .text_size(px(11.0))
                        .child(format!("{}", i + 1)),
                );
            let mut lines = div().flex().flex_col();
            for l in opt {
                lines = lines.child(
                    div()
                        .text_color(th.c_magic)
                        .text_size(px(11.0))
                        .child(l.clone()),
                );
            }
            row = row.child(lines);
            panel = panel.child(row);
        }
    }
    if c.name.is_none() {
        panel = panel.child(
            div()
                .mt_1()
                .text_color(th.ramp_3)
                .text_size(px(10.0))
                .child(t("Name and stats not known yet.")),
        );
    }
    if c.allocated {
        panel = panel.child(
            div()
                .mt_1()
                .text_color(th.ok)
                .text_size(px(10.0))
                .child(t("Allocated (plan only, not saved)")),
        );
    }
    panel
}

/// Entrada da lista lateral (nome + stats, se conhecidos).
pub struct UnplacedEntry<'a> {
    pub name: &'a str,
    pub stats: &'a [String],
}

/// Lista lateral «conhecidos, posição desconhecida», por grupos.
/// `groups`: (título do grupo em inglês — traduzido aqui com `tr`, entradas).
pub fn unplaced_list(th: &Theme, groups: &[(&str, Vec<UnplacedEntry>)]) -> Div {
    let total: usize = groups.iter().map(|(_, e)| e.len()).sum();
    let mut body = div()
        .flex()
        .flex_col()
        .p_2()
        .bg(th.bg_1)
        .border_1()
        .border_color(th.line_1)
        .rounded_md()
        .font_family(FONT)
        .child(
            div()
                .text_color(th.c_rare)
                .text_size(px(12.0))
                .child(tf("Known, position unknown ({})", &[&total])),
        )
        .child(
            div()
                .mt_0p5()
                .text_color(th.ramp_3)
                .text_size(px(10.0))
                .child(t("Revealed but not placed on the tree.")),
        );
    for (title, entries) in groups {
        if entries.is_empty() {
            continue;
        }
        if !title.is_empty() {
            body = body.child(
                div()
                    .mt_2()
                    .text_color(th.ramp_2)
                    .text_size(px(11.0))
                    .child(tr(title)),
            );
        }
        for e in entries {
            body = body.child(
                div()
                    .mt_0p5()
                    .text_color(th.fg_0)
                    .text_size(px(11.0))
                    .child(e.name.to_string()),
            );
            for s in e.stats {
                body = body.child(
                    div()
                        .pl_2()
                        .text_color(th.c_magic)
                        .text_size(px(10.0))
                        .child(s.clone()),
                );
            }
        }
    }
    body
}
