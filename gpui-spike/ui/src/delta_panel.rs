//! Painel de delta separado do tooltip («Se equipado em Botas:», «Se
//! escolhida:», «Este nó» / «Com o caminho»).
//!
//! - [`DeltaPanel`]: cabeçalho de contexto + uma ou mais secções, cada uma com
//!   um [`ContribState`] (a calcular / pronto / sem dados).
//! - [`delta_panel`]: a caixa própria (fundo quase preto, borda 1px, linhas
//!   label à esquerda / valor à direita, verde ganho, vermelho perda, % entre
//!   parênteses mais apagada, «Sem alterações» quando nada muda).
//! - [`delta_panel_body`]: o mesmo conteúdo sem moldura, para embutir num
//!   tooltip que já tem a sua (ex.: nó da árvore).
//! - [`with_delta_panel`]: cola o painel ao lado do tooltip — à direita, ou à
//!   esquerda quando não cabe no ecrã (ver [`delta_side`]).
//!
//! Genérico: recebe as entradas já calculadas; a formatação das linhas é a de
//! [`crate::delta_view::delta_rows`] (a mesma em toda a app).

use gpui::prelude::*;
use gpui::{div, px, AnyElement, SharedString, Window};

use crate::contrib::ContribState;
use crate::delta_view::{delta_rows, DeltaRow};
use crate::i18n::{t, tf};
use crate::theme::{Theme, FONT};

/// Largura fixa do painel (alinha as colunas entre hovers).
pub const DELTA_PANEL_W: f32 = 260.0;
/// Espaço entre o tooltip e o painel.
pub const DELTA_PANEL_GAP: f32 = 6.0;
/// Linhas por secção antes de «+N mais».
const MAX_ROWS: usize = 14;

/// Uma secção do painel (título opcional + estado do cálculo).
#[derive(Clone, Debug)]
pub struct DeltaPanelSection {
    pub title: Option<SharedString>,
    pub state: ContribState,
}

/// Conteúdo do painel de delta.
#[derive(Clone, Debug)]
pub struct DeltaPanel {
    /// Contexto («Se equipado em Botas:», «Se escolhida:», …).
    pub header: SharedString,
    pub sections: Vec<DeltaPanelSection>,
}

impl DeltaPanel {
    pub fn new(header: impl Into<SharedString>) -> Self {
        Self { header: header.into(), sections: Vec::new() }
    }

    /// Acrescenta uma secção (ignorada se o estado é `None`).
    pub fn section(mut self, title: Option<SharedString>, state: ContribState) -> Self {
        if !matches!(state, ContribState::None) {
            self.sections.push(DeltaPanelSection { title, state });
        }
        self
    }

    /// Painel de uma só secção sem título.
    pub fn single(header: impl Into<SharedString>, state: ContribState) -> Self {
        Self::new(header).section(None, state)
    }

    /// Nada para mostrar (todas as secções sem dados).
    pub fn is_empty(&self) -> bool {
        self.sections.is_empty()
    }
}

/// Lado onde o painel fica em relação ao tooltip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeltaSide {
    Right,
    Left,
}

/// O gpui abre o tooltip à direita do rato e, se não couber, vira-o para a
/// esquerda. Com o painel colado, o conjunto ocupa `tip_w + gap + panel_w`:
/// se cabe à direita do rato o painel fica à direita do tooltip; senão o
/// conjunto vai para a esquerda do rato e o painel passa para o lado de fora
/// (esquerda), para o tooltip continuar junto ao cursor.
pub fn delta_side(mouse_x: f32, viewport_w: f32, tip_w: f32, panel_w: f32) -> DeltaSide {
    let total = tip_w + DELTA_PANEL_GAP + panel_w;
    if mouse_x + 1.0 + total <= viewport_w {
        DeltaSide::Right
    } else {
        DeltaSide::Left
    }
}

/// Separa «+12,3 (+4%)» em («+12,3», Some(«(+4%)»)).
pub fn split_value(value: &str) -> (&str, Option<&str>) {
    match value.rfind(" (") {
        Some(i) if value.ends_with(')') => (&value[..i], Some(&value[i + 1..])),
        _ => (value, None),
    }
}

fn row_el(theme: &Theme, r: &DeltaRow, stripe: bool) -> AnyElement {
    let (main, pct) = split_value(&r.value);
    let (strong, dim) = if r.good {
        (theme.delta_pos, theme.delta_pos_dim)
    } else {
        (theme.delta_neg, theme.delta_neg_dim)
    };
    div()
        .flex()
        .items_baseline()
        .justify_between()
        .gap_2()
        .px_2()
        .py(px(2.0))
        .when(stripe, |d| d.bg(theme.delta_stripe))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_color(theme.ramp_1)
                .text_size(px(11.5))
                .child(SharedString::from(r.label.clone())),
        )
        .child(
            div()
                .flex()
                .flex_none()
                .items_baseline()
                .gap_1()
                .child(
                    div()
                        .text_color(strong)
                        .text_size(px(12.5))
                        .child(SharedString::from(main.to_string())),
                )
                .children(pct.map(|p| {
                    div()
                        .text_color(dim)
                        .text_size(px(10.5))
                        .child(SharedString::from(p.to_string()))
                })),
        )
        .into_any_element()
}

fn muted(theme: &Theme, text: impl Into<SharedString>) -> AnyElement {
    div()
        .px_2()
        .py_1()
        .text_color(theme.ramp_3)
        .text_size(px(11.5))
        .child(text.into())
        .into_any_element()
}

fn section_el(theme: &Theme, s: &DeltaPanelSection, first: bool) -> AnyElement {
    let mut col = div().flex().flex_col();
    if let Some(title) = &s.title {
        col = col.child(
            div()
                .px_2()
                .pt(px(if first { 2.0 } else { 8.0 }))
                .pb_0p5()
                .text_color(theme.ramp_2)
                .text_size(px(11.0))
                .child(title.clone()),
        );
    }
    match &s.state {
        ContribState::None => {}
        ContribState::Pending => col = col.child(muted(theme, t("Calculating…"))),
        ContribState::Ready(entries) => {
            let rows = delta_rows(entries);
            if rows.is_empty() {
                col = col.child(muted(theme, t("No changes")));
            } else {
                for (i, r) in rows.iter().take(MAX_ROWS).enumerate() {
                    col = col.child(row_el(theme, r, i % 2 == 1));
                }
                if rows.len() > MAX_ROWS {
                    col = col.child(muted(theme, tf("+{} more", &[&(rows.len() - MAX_ROWS)])));
                }
            }
        }
    }
    col.into_any_element()
}

/// Conteúdo do painel sem moldura (para embutir num tooltip).
pub fn delta_panel_body(theme: &Theme, panel: &DeltaPanel) -> AnyElement {
    let mut col = div().flex().flex_col().font_family(FONT).child(
        div()
            .px_2()
            .pb_1()
            .text_color(theme.fg_0)
            .text_size(px(12.0))
            .child(panel.header.clone()),
    );
    for (i, s) in panel.sections.iter().enumerate() {
        col = col.child(section_el(theme, s, i == 0));
    }
    col.into_any_element()
}

/// O painel com a sua caixa (fundo quase preto, borda 1px).
pub fn delta_panel(theme: &Theme, panel: &DeltaPanel) -> AnyElement {
    div()
        .w(px(DELTA_PANEL_W))
        .flex()
        .flex_col()
        .py_1p5()
        .bg(theme.delta_bg)
        .border_1()
        .border_color(theme.border_strong)
        .rounded_sm()
        .shadow_lg()
        .child(delta_panel_body(theme, panel))
        .into_any_element()
}

/// Tooltip + painel de delta lado a lado (topos alinhados). Sem painel (ou
/// vazio) devolve só o tooltip. `tip_w` = largura fixa do tooltip.
pub fn with_delta_panel(
    theme: &Theme,
    tip: AnyElement,
    tip_w: f32,
    panel: Option<&DeltaPanel>,
    window: &Window,
) -> AnyElement {
    let Some(panel) = panel.filter(|p| !p.is_empty()) else {
        return tip;
    };
    let mouse_x = f32::from(window.mouse_position().x);
    let vw = f32::from(window.viewport_size().width);
    let side = delta_side(mouse_x, vw, tip_w, DELTA_PANEL_W);
    // Nenhum dos dois encolhe: o tooltip mantém a sua largura e o painel
    // fica encostado à borda dele, nunca por cima.
    let panel_el = div().flex_none().child(delta_panel(theme, panel));
    let tip = div().flex_none().w(px(tip_w)).child(tip);
    let row = div().flex().flex_none().items_start().gap(px(DELTA_PANEL_GAP));
    match side {
        DeltaSide::Right => row.child(tip).child(panel_el),
        DeltaSide::Left => row.child(panel_el).child(tip),
    }
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contrib::ContribEntry;

    #[test]
    fn side_flips_when_it_does_not_fit() {
        assert_eq!(delta_side(100.0, 1920.0, 340.0, DELTA_PANEL_W), DeltaSide::Right);
        assert_eq!(delta_side(1500.0, 1920.0, 340.0, DELTA_PANEL_W), DeltaSide::Left);
        // Limite exacto: cabe.
        let w = 340.0 + DELTA_PANEL_GAP + DELTA_PANEL_W;
        assert_eq!(delta_side(0.0, w + 1.0, 340.0, DELTA_PANEL_W), DeltaSide::Right);
        assert_eq!(delta_side(1.0, w + 1.0, 340.0, DELTA_PANEL_W), DeltaSide::Left);
    }

    #[test]
    fn split_value_parts() {
        assert_eq!(split_value("+12,3 (+4%)"), ("+12,3", Some("(+4%)")));
        assert_eq!(split_value("1 - 2 (+5%)"), ("1 - 2", Some("(+5%)")));
        assert_eq!(split_value("+7"), ("+7", None));
        assert_eq!(split_value("−3% · overcap −5%"), ("−3% · overcap −5%", None));
    }

    #[test]
    fn none_sections_are_skipped() {
        let p = DeltaPanel::new("h").section(None, ContribState::None);
        assert!(p.is_empty());
        let e = ContribEntry { stat: "Life".into(), base: 100.0, delta: 10.0, pct: 10.0 };
        let p = DeltaPanel::single("h", ContribState::Ready(vec![e]))
            .section(Some("x".into()), ContribState::Pending);
        assert_eq!(p.sections.len(), 2);
    }
}
