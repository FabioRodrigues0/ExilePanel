//! Modal de edição de item (ecrã Items): mods por afixo, troca do mod (lista
//! de mods válidos — um `Select` por afixo, criado pelo host), roll com
//! steppers dentro do intervalo do tier, corromper com um implicit de
//! corrupção, e Gravar/Cancelar. Só desenha: o estado e as acções vêm do host.

use std::rc::Rc;

use gpui::prelude::*;
use gpui::{div, px, AnyElement, App, Entity, SharedString, Window};

use crate::components::button;
use crate::i18n::t;
use crate::select::Select;
use crate::theme::{Theme, FONT};

/// Um valor do roll: actual, intervalo e passo.
#[derive(Clone, Debug, PartialEq)]
pub struct RollView {
    pub value: f64,
    pub lo: f64,
    pub hi: f64,
    pub step: f64,
}

/// Uma linha de mod.
#[derive(Clone, Debug)]
pub struct EditorLineView {
    pub text: String,
    /// Valores editáveis (vazio = roll fixo / desconhecido).
    pub rolls: Vec<RollView>,
}

/// Um afixo (uma ou mais linhas do mesmo mod).
#[derive(Clone)]
pub struct EditorAffixView {
    /// «Prefix · T1», «Implicit», «Rune», …
    pub tag: String,
    pub lines: Vec<EditorLineView>,
    /// Select dos mods válidos (só afixos que podem mudar).
    pub mod_select: Option<Entity<Select>>,
}

/// Tudo o que o modal mostra.
#[derive(Clone)]
pub struct ItemEditorView {
    pub title: String,
    pub base: String,
    pub rarity_color: gpui::Hsla,
    pub corrupted: bool,
    pub affixes: Vec<EditorAffixView>,
    /// Select dos implicits de corrupção válidos para a base.
    pub corrupt_select: Option<Entity<Select>>,
    pub error: Option<String>,
}

/// Acções do modal. `on_roll(afixo, linha, valor_idx, novo_valor)`.
#[derive(Clone)]
pub struct ItemEditorActions {
    pub on_roll: Rc<dyn Fn(usize, usize, usize, f64, &mut Window, &mut App)>,
    pub on_save: Rc<dyn Fn(&mut Window, &mut App)>,
    pub on_cancel: Rc<dyn Fn(&mut Window, &mut App)>,
}

fn fmt_roll(v: f64, step: f64) -> String {
    if step >= 1.0 {
        format!("{}", v.round() as i64)
    } else {
        let d = (-step.log10()).round().max(0.0) as usize;
        format!("{v:.d$}")
    }
}

fn small_btn(theme: &Theme, id: String, label: &'static str, on: impl Fn(&mut Window, &mut App) + 'static) -> AnyElement {
    div()
        .id(SharedString::from(id))
        .px_1p5()
        .bg(theme.bg_2)
        .border_1()
        .border_color(theme.line_1)
        .rounded_xs()
        .cursor_pointer()
        .hover(|s| s.bg(theme.surface_hover))
        .text_color(theme.fg_0)
        .text_size(px(12.0))
        .child(label)
        .on_click(move |_, w, cx| on(w, cx))
        .into_any_element()
}

/// Steppers dum valor: «min − valor + max» e o intervalo.
fn roll_controls(theme: &Theme, ids: (usize, usize, usize), r: &RollView, actions: &ItemEditorActions) -> AnyElement {
    let (a, l, s) = ids;
    let key = format!("ie-roll-{a}-{l}-{s}");
    let mk = |suffix: &str, label: &'static str, target: f64| {
        let f = actions.on_roll.clone();
        small_btn(theme, format!("{key}-{suffix}"), label, move |w, cx| f(a, l, s, target, w, cx))
    };
    div()
        .flex()
        .items_center()
        .gap_1()
        .child(mk("min", "«", r.lo))
        .child(mk("dec", "−", r.value - r.step))
        .child(
            div()
                .min_w(px(38.0))
                .text_center()
                .text_color(theme.c_gem)
                .text_size(px(12.0))
                .child(SharedString::from(fmt_roll(r.value, r.step))),
        )
        .child(mk("inc", "+", r.value + r.step))
        .child(mk("max", "»", r.hi))
        .child(
            div()
                .text_color(theme.ramp_3)
                .text_size(px(10.5))
                .child(SharedString::from(format!("({}–{})", fmt_roll(r.lo, r.step), fmt_roll(r.hi, r.step)))),
        )
        .into_any_element()
}

/// Modal por cima do ecrã (fundo escurecido, clique fora não fecha).
pub fn item_editor_modal(theme: &Theme, view: &ItemEditorView, actions: &ItemEditorActions) -> AnyElement {
    let mut body = div().flex().flex_col().gap_2();
    for (ai, a) in view.affixes.iter().enumerate() {
        let mut card = div()
            .flex()
            .flex_col()
            .gap_1()
            .p_2()
            .bg(theme.bg_1)
            .border_1()
            .border_color(theme.line_0)
            .rounded_xs()
            .child(
                div()
                    .text_color(theme.ramp_3)
                    .text_size(px(10.5))
                    .child(SharedString::from(a.tag.clone())),
            );
        if let Some(sel) = &a.mod_select {
            card = card.child(sel.clone());
        }
        for (li, line) in a.lines.iter().enumerate() {
            let mut row = div().flex().flex_wrap().items_center().justify_between().gap_2().child(
                div()
                    .text_color(theme.c_magic)
                    .text_size(px(12.5))
                    .child(SharedString::from(line.text.clone())),
            );
            let mut rolls = div().flex().flex_col().gap_0p5();
            for (si, r) in line.rolls.iter().enumerate() {
                if r.hi > r.lo {
                    rolls = rolls.child(roll_controls(theme, (ai, li, si), r, actions));
                }
            }
            row = row.child(rolls);
            card = card.child(row);
        }
        body = body.child(card);
    }

    // Corromper: o select dos implicits de corrupção válidos.
    let mut corrupt = div().flex().flex_col().gap_1().p_2().border_1().border_color(theme.line_0).rounded_xs();
    corrupt = corrupt.child(
        div()
            .text_color(if view.corrupted { theme.bad } else { theme.ramp_2 })
            .text_size(px(11.5))
            .child(if view.corrupted { t("Corrupted") } else { t("Corrupt — add a corrupted implicit:") }),
    );
    match &view.corrupt_select {
        Some(sel) => corrupt = corrupt.child(sel.clone()),
        None => {
            corrupt = corrupt.child(
                div()
                    .text_color(theme.ramp_3)
                    .text_size(px(11.0))
                    .child(t("No corrupted implicit for this base.")),
            )
        }
    }
    body = body.child(corrupt);

    if let Some(err) = &view.error {
        body = body.child(div().text_color(theme.bad).text_size(px(11.5)).child(SharedString::from(err.clone())));
    }

    let save = actions.on_save.clone();
    let cancel = actions.on_cancel.clone();
    let footer = div()
        .flex()
        .justify_end()
        .gap_2()
        .pt_2()
        .child(
            div()
                .id("ie-cancel")
                .on_click(move |_, w, cx| cancel(w, cx))
                .child(button(theme, t("Cancel"), false)),
        )
        .child(
            div()
                .id("ie-save")
                .on_click(move |_, w, cx| save(w, cx))
                .child(button(theme, t("Save as copy"), true)),
        );

    let head = div()
        .flex()
        .flex_col()
        .pb_2()
        .border_b_1()
        .border_color(theme.line_1)
        .child(
            div()
                .text_color(view.rarity_color)
                .text_size(px(16.0))
                .child(SharedString::from(view.title.clone())),
        )
        .child(
            div()
                .text_color(theme.ramp_2)
                .text_size(px(11.5))
                .child(SharedString::from(view.base.clone())),
        )
        .child(
            div()
                .text_color(theme.ramp_3)
                .text_size(px(10.5))
                .child(t("Saving creates a copy; the equipped item stays as it is.")),
        );

    let card = div()
        .id("item-editor-card")
        .flex()
        .flex_col()
        .gap_2()
        .w(px(620.0))
        .max_h(px(720.0))
        .p_3()
        .bg(theme.bg_0)
        .border_1()
        .border_color(theme.line_2)
        .rounded_sm()
        .shadow_lg()
        .font_family(FONT)
        .child(head)
        .child(div().id("item-editor-body").flex_1().min_h_0().overflow_y_scroll().child(body))
        .child(footer);

    div()
        .id("item-editor-overlay")
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .bg(gpui::rgba(0x000000aa))
        .occlude()
        .child(card)
        .into_any_element()
}
