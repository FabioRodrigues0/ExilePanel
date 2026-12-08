//! Grelha de stats em colunas lado a lado (ex. DAMAGE | AILMENT no ecrã Gems).
//!
//! Cada coluna tem um título e linhas de altura fixa — as linhas das colunas
//! ficam alinhadas entre si. Rótulo à esquerda, valor numa coluna à direita.
//! Uma linha com `rows` (breakdown) mostra de onde vem o valor num tooltip
//! ([`stat_breakdown_tooltip`]): base, flat, conversão, increased/more…
//!
//! Sem dependência do `core`: o chamador converte o cálculo em [`StatLine`].

use gpui::{div, prelude::*, px, AnyElement, Hsla, SharedString};

use crate::stat_breakdown::{stat_breakdown_tooltip, BreakdownRow};
use crate::theme::{Theme, FONT};

/// Altura de cada linha (igual em todas as colunas → linhas alinhadas).
const ROW_H: f32 = 20.0;

/// Uma linha: rótulo, valor (já formatado) e, opcionalmente, o breakdown.
#[derive(Clone, Debug)]
pub struct StatLine {
    pub label: SharedString,
    pub value: SharedString,
    pub color: Hsla,
    /// Linha de destaque (DPS/totais): valor um pouco maior.
    pub strong: bool,
    /// Título do tooltip (por omissão o rótulo).
    pub title: Option<SharedString>,
    pub rows: Vec<BreakdownRow>,
}

impl StatLine {
    pub fn new(label: impl Into<SharedString>, value: impl Into<SharedString>, color: Hsla) -> Self {
        Self { label: label.into(), value: value.into(), color, strong: false, title: None, rows: Vec::new() }
    }

    pub fn strong(mut self) -> Self {
        self.strong = true;
        self
    }

    pub fn breakdown(mut self, title: impl Into<SharedString>, rows: Vec<BreakdownRow>) -> Self {
        self.title = Some(title.into());
        self.rows = rows;
        self
    }
}

/// Uma coluna com título (DAMAGE, AILMENT…) e as suas linhas.
#[derive(Clone, Debug)]
pub struct StatColumn {
    pub title: SharedString,
    pub lines: Vec<StatLine>,
}

impl StatColumn {
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self { title: title.into(), lines: Vec::new() }
    }

    pub fn push(&mut self, line: StatLine) {
        self.lines.push(line);
    }

    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }
}

fn line_el(th: &Theme, id: String, l: &StatLine) -> AnyElement {
    let has_bd = !l.rows.is_empty();
    let label = div()
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .text_color(th.ramp_2)
        .font_family(FONT)
        .text_size(px(12.0))
        .child(l.label.clone());
    let value = div()
        .flex_none()
        .text_right()
        .whitespace_nowrap()
        .text_color(l.color)
        .font_family(FONT)
        .text_size(px(if l.strong { 13.0 } else { 12.0 }))
        // Marca discreta: este valor tem "de onde vem" no tooltip.
        .when(has_bd, |d| d.border_b_1().border_color(th.line_1))
        .child(l.value.clone());
    let el = div()
        .flex()
        .items_center()
        .justify_between()
        .gap_3()
        .h(px(ROW_H))
        .px_1()
        .rounded_sm()
        .child(label)
        .child(value);
    if !has_bd {
        return el.into_any_element();
    }
    let title = l.title.clone().unwrap_or_else(|| l.label.clone()).to_string();
    el.id(SharedString::from(id))
        .cursor_default()
        .hover(|s| s.bg(th.surface_hover))
        .tooltip(stat_breakdown_tooltip(th.clone(), title, l.value.to_string(), l.color, l.rows.clone()))
        .into_any_element()
}

/// Largura mínima de uma coluna antes de passar à linha seguinte.
const COL_MIN_W: f32 = 190.0;

fn column_el(th: &Theme, id_prefix: &str, ci: usize, c: &StatColumn) -> AnyElement {
    let mut col = div().flex().flex_col().flex_1().min_w(px(COL_MIN_W)).child(
        div()
            .pt_1()
            .pb_0p5()
            .mb_0p5()
            .border_b_1()
            .border_color(th.line_0)
            .text_color(th.ramp_3)
            .font_family(FONT)
            .text_size(px(10.0))
            .child(c.title.to_uppercase()),
    );
    for (li, l) in c.lines.iter().enumerate() {
        col = col.child(line_el(th, format!("{id_prefix}-{ci}-{li}"), l));
    }
    col.into_any_element()
}

/// Colunas lado a lado (as vazias são omitidas). Quando o espaço não chega
/// para todas com [`COL_MIN_W`], as que não cabem passam à linha seguinte
/// (em vez de cortar valores no bordo). `id_prefix` tem de ser único no ecrã
/// (ids dos tooltips).
pub fn stat_columns(th: &Theme, id_prefix: &str, cols: &[StatColumn]) -> AnyElement {
    let mut row = div().flex().flex_wrap().items_start().gap_x_5().gap_y_2().mt_2().min_w_0();
    for (ci, c) in cols.iter().enumerate().filter(|(_, c)| !c.is_empty()) {
        row = row.child(column_el(th, id_prefix, ci, c));
    }
    row.into_any_element()
}

/// Linha de destaque (ex. no título de uma skill): os stats mais importantes
/// lado a lado, rótulo pequeno por cima e valor maior — com o mesmo tooltip de
/// breakdown das linhas normais. Vazios são omitidos.
pub fn stat_headline(th: &Theme, id_prefix: &str, lines: &[StatLine]) -> AnyElement {
    let mut row = div().flex().flex_wrap().items_end().gap_4();
    for (i, l) in lines.iter().enumerate() {
        let cell = div()
            .flex()
            .flex_col()
            .items_end()
            .px_1()
            .rounded_sm()
            .child(
                div()
                    .text_color(th.ramp_3)
                    .font_family(FONT)
                    .text_size(px(10.0))
                    .whitespace_nowrap()
                    .child(l.label.clone()),
            )
            .child(
                div()
                    .text_color(l.color)
                    .font_family(FONT)
                    .text_size(px(18.0))
                    .whitespace_nowrap()
                    .when(!l.rows.is_empty(), |d| d.border_b_1().border_color(th.line_1))
                    .child(l.value.clone()),
            );
        if l.rows.is_empty() {
            row = row.child(cell);
            continue;
        }
        let title = l.title.clone().unwrap_or_else(|| l.label.clone()).to_string();
        row = row.child(
            cell.id(SharedString::from(format!("{id_prefix}-h{i}")))
                .cursor_default()
                .hover(|s| s.bg(th.surface_hover))
                .tooltip(stat_breakdown_tooltip(th.clone(), title, l.value.to_string(), l.color, l.rows.clone())),
        );
    }
    row.into_any_element()
}

/// Linha de uma [`stat_table`]: rótulo + uma célula por coluna.
#[derive(Clone, Debug)]
pub struct TableRow {
    pub label: SharedString,
    pub cells: Vec<SharedString>,
    pub strong: bool,
    /// Breakdown por célula (mesmo índice que `cells`; vazio = sem tooltip):
    /// de onde vem o valor (ex. a origem de cada "Added Min").
    pub tips: Vec<Vec<BreakdownRow>>,
}

impl TableRow {
    pub fn new(label: impl Into<SharedString>, cells: Vec<SharedString>) -> Self {
        Self { label: label.into(), cells, strong: false, tips: Vec::new() }
    }

    pub fn strong(mut self) -> Self {
        self.strong = true;
        self
    }

    /// Breakdown de cada célula (tooltip como o das [`StatLine`]).
    pub fn tips(mut self, tips: Vec<Vec<BreakdownRow>>) -> Self {
        self.tips = tips;
        self
    }
}

/// Tabela compacta (ex. "Skill Hit Damage" por tipo de dano, como no PoB):
/// rótulo à esquerda, colunas de largura igual com valores à direita; o
/// cabeçalho de cada coluna leva a sua cor (tipo de dano). Células com
/// breakdown (`TableRow::tips`, mesmo com valor 0) mostram a origem num
/// tooltip; sem origem não há tooltip. `id_prefix` tem
/// de ser único no ecrã (ids dos tooltips).
pub fn stat_table(th: &Theme, id_prefix: &str, headers: &[(SharedString, Hsla)], rows: &[TableRow]) -> AnyElement {
    let cell = |txt: SharedString, color: Hsla, size: f32| {
        div()
            .flex_1()
            .min_w(px(52.0))
            .text_right()
            .whitespace_nowrap()
            .text_color(color)
            .font_family(FONT)
            .text_size(px(size))
            .child(txt)
    };
    let label = |txt: SharedString| {
        div()
            .w(px(140.0))
            .min_w(px(72.0))
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
            .text_color(th.ramp_2)
            .font_family(FONT)
            .text_size(px(12.0))
            .child(txt)
    };
    // Largura mínima = rótulo encolhido + colunas mínimas; abaixo disso a
    // tabela faz scroll horizontal dentro da sua caixa em vez de empurrar o
    // contentor para fora da janela.
    let mut table = div().flex().flex_col().min_w(px(72.0 + headers.len() as f32 * (52.0 + 8.0)));
    let mut head = div().flex().items_center().gap_2().h(px(20.0)).border_b_1().border_color(th.line_0).child(label("".into()));
    for (h, c) in headers {
        head = head.child(cell(h.clone(), *c, 11.0));
    }
    table = table.child(head);
    for (i, r) in rows.iter().enumerate() {
        let mut row = div()
            .flex()
            .items_center()
            .gap_2()
            .h(px(20.0))
            .when(i % 2 == 1, |d| d.bg(th.bg_2))
            .child(label(r.label.clone()));
        for (ci, c) in r.cells.iter().enumerate() {
            let color = if r.strong { th.c_rare } else { th.fg_0 };
            let el = cell(c.clone(), color, if r.strong { 12.5 } else { 12.0 });
            match r.tips.get(ci).filter(|t| !t.is_empty()) {
                Some(tip) => {
                    let head = headers.get(ci).map(|h| h.0.to_string()).unwrap_or_default();
                    let title = if head.is_empty() { r.label.to_string() } else { format!("{} ({head})", r.label) };
                    row = row.child(
                        el.border_b_1()
                            .border_color(th.line_1)
                            .id(SharedString::from(format!("{id_prefix}-{i}-{ci}")))
                            .cursor_default()
                            .hover(|s| s.bg(th.surface_hover))
                            .tooltip(stat_breakdown_tooltip(th.clone(), title, c.to_string(), color, tip.clone())),
                    );
                }
                None => row = row.child(el),
            }
        }
        table = table.child(row);
    }
    div()
        .id(SharedString::from(format!("{id_prefix}-scroll")))
        .w_full()
        .min_w_0()
        .overflow_x_scroll()
        .child(table)
        .into_any_element()
}
