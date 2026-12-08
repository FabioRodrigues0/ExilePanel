//! Ícone de ajuda (círculo com «i») ao lado de uma label; o texto aparece numa
//! tooltip ao passar o rato.
//!
//! A tooltip é a do GPUI (pintada por cima de tudo, junto ao rato). Tem uma
//! margem transparente em cima e em baixo para a caixa começar fora da linha
//! do ícone — por baixo dela, ou por cima quando não há espaço em baixo — e
//! nunca tapar o campo dessa linha. Largura máxima com quebra de linha.

use crate::theme::{Theme, FONT};
use gpui::{div, prelude::*, px, AnyView, App, Context, Div, SharedString, Stateful, Window};

/// Largura máxima da caixa da tooltip.
pub const INFO_TIP_MAX_W: f32 = 300.0;
/// Margem transparente acima/abaixo da caixa (afasta-a da linha do ícone).
const ROW_CLEARANCE: f32 = 18.0;
/// Acima disto (caracteres) a caixa fica na largura máxima e quebra linhas.
const WRAP_AT_CHARS: usize = 44;
const ICON: f32 = 13.0;

/// Ícone «i»; `id` tem de ser único no ecrã (o GPUI exige-o para tooltips).
pub fn info_tip(id: impl Into<SharedString>, theme: &Theme, text: impl Into<SharedString>) -> Stateful<Div> {
    let text: SharedString = text.into();
    let tip_theme = theme.clone();
    div()
        .id(id.into())
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .size(px(ICON))
        .rounded_full()
        .border_1()
        .border_color(theme.ramp_3)
        .text_color(theme.ramp_3)
        .font_family(FONT)
        .text_size(px(9.0))
        .line_height(px(ICON))
        .hover(|s| s.border_color(theme.focus).text_color(theme.focus))
        .child("i")
        .tooltip(info_tip_tooltip(tip_theme, text))
}

/// Builder para `.tooltip(...)` com o mesmo visual, para outros gatilhos.
pub fn info_tip_tooltip(
    theme: Theme,
    text: SharedString,
) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    move |_w, app| {
        let (theme, text) = (theme.clone(), text.clone());
        app.new(|_| InfoTipView { theme, text }).into()
    }
}

struct InfoTipView {
    theme: Theme,
    text: SharedString,
}

impl Render for InfoTipView {
    fn render(&mut self, _w: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let th = &self.theme;
        let mut card = div()
            .max_w(px(INFO_TIP_MAX_W))
            .px_2()
            .py_1p5()
            .bg(th.surface_elevated)
            .border_1()
            .border_color(th.border_strong)
            .rounded_sm()
            .shadow_md()
            .text_color(th.fg_0)
            .font_family(FONT)
            .text_size(px(11.0))
            .line_height(px(15.0))
            .child(self.text.clone());
        // A tooltip é medida em min-content: sem largura fixa o texto não quebra.
        if self.text.chars().count() > WRAP_AT_CHARS {
            card = card.w(px(INFO_TIP_MAX_W));
        }
        div().py(px(ROW_CLEARANCE)).child(card)
    }
}
