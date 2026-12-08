//! Sockets de um item: fila de círculos estilo jogo.
//!
//! PoE1: cor do socket (R/G/B/W/A) e ligações entre sockets do mesmo grupo.
//! PoE2: socket vazio (aro escuro) vs ocupado (cor/arte da runa, soul core…).
//! Com `interactive`, o hover num socket ocupado mostra o nome e os mods do
//! item encaixado (o socket bloqueia o hover do que está por baixo, para não
//! abrir os dois tooltips).

use std::path::PathBuf;

use gpui::{div, img, prelude::*, px, AnyElement, Context, ElementId, ObjectFit, SharedString};

use crate::theme::{Theme, FONT};

/// Uma linha de mod do item encaixado.
#[derive(Clone, Debug)]
pub struct SocketedLine {
    pub text: String,
    /// Parte «Bonded» (PoE2).
    pub bonded: bool,
}

/// O que está encaixado num socket.
#[derive(Clone, Debug, Default)]
pub struct SocketedSpec {
    pub name: String,
    /// "rune" | "soul_core" | "gem" | "support" | "jewel" | "other".
    pub kind: String,
    /// Arte já em cache (opcional).
    pub icon: Option<PathBuf>,
    pub mods: Vec<SocketedLine>,
}

/// Um socket.
#[derive(Clone, Debug, Default)]
pub struct SocketSpec {
    /// Cor PoE1 (`sColour`); `None` = socket PoE2.
    pub colour: Option<String>,
    /// Ligado ao socket seguinte (PoE1).
    pub linked_next: bool,
    pub item: Option<SocketedSpec>,
}

/// Fila de sockets. `id_prefix` tem de ser único no ecrã quando
/// `interactive` (os tooltips precisam de id). Vazio → elemento vazio.
pub fn item_sockets(
    th: &Theme,
    id_prefix: &str,
    sockets: &[SocketSpec],
    size: f32,
    interactive: bool,
) -> AnyElement {
    let ic = &th.items;
    let mut row = div().flex().flex_row().items_center().flex_wrap();
    for (i, s) in sockets.iter().enumerate() {
        let occupied = s.item.is_some();
        let mut dot = div()
            .size(px(size))
            .flex_shrink_0()
            .rounded_full()
            .border_1()
            .flex()
            .items_center()
            .justify_center()
            .overflow_hidden();
        dot = match (&s.colour, &s.item) {
            // PoE1: a cor é do socket; ocupado = cheio, vazio = só o aro.
            (Some(c), item) => {
                let col = ic.socket_colour(c);
                let d = dot.border_color(col);
                if item.is_some() {
                    d.bg(col)
                } else {
                    d.bg(ic.socket_empty)
                }
            }
            // PoE2: vazio = aro escuro; ocupado = arte ou cor do tipo.
            (None, None) => dot.bg(ic.socket_empty).border_color(ic.socket_rim),
            (None, Some(it)) => {
                let col = ic.socketed(&it.kind);
                let d = dot.border_color(col).bg(ic.socket_empty);
                match &it.icon {
                    Some(p) => d.child(
                        img(p.clone())
                            .size(px(size - 2.0))
                            .object_fit(ObjectFit::Contain),
                    ),
                    None => d.child(div().size(px(size * 0.55)).rounded_full().bg(col)),
                }
            }
        };
        let cell: AnyElement = match (&s.item, interactive && occupied) {
            (Some(it), true) => {
                let it = it.clone();
                let th2 = th.clone();
                div()
                    .id(ElementId::named_usize(SharedString::from(id_prefix.to_string()), i))
                    .block_mouse_except_scroll()
                    .child(dot)
                    .tooltip(move |_w, app| {
                        let it = it.clone();
                        let th = th2.clone();
                        app.new(|_| SocketTip { th, item: it }).into()
                    })
                    .into_any_element()
            }
            _ => dot.into_any_element(),
        };
        row = row.child(cell);
        if i + 1 < sockets.len() {
            row = row.child(if s.linked_next {
                div().w(px(size * 0.45)).h(px((size * 0.28).max(2.0))).bg(ic.socket_link)
            } else {
                div().w(px((size * 0.25).max(2.0)))
            });
        }
    }
    row.into_any_element()
}

/// Tooltip de um socket ocupado: nome + mods do item encaixado.
pub struct SocketTip {
    pub th: Theme,
    pub item: SocketedSpec,
}

impl gpui::Render for SocketTip {
    fn render(&mut self, _w: &mut gpui::Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let ic = &self.th.items;
        let name_col = match self.item.kind.as_str() {
            "gem" | "support" => self.th.c_gem,
            k => ic.socketed(k),
        };
        let mut col = div()
            .flex()
            .flex_col()
            .gap_0p5()
            .max_w(px(320.0))
            .px_2()
            .py_1p5()
            .bg(self.th.surface_elevated)
            .border_1()
            .border_color(self.th.border_strong)
            .rounded_sm()
            .font_family(FONT)
            .text_size(px(12.0))
            .child(
                div()
                    .text_color(name_col)
                    .text_size(px(13.0))
                    .child(SharedString::from(self.item.name.clone())),
            );
        for m in &self.item.mods {
            let (c, text) = if m.bonded {
                (ic.mod_bonded, crate::tf("Bonded: {}", &[&m.text]))
            } else {
                (ic.mod_rune, m.text.clone())
            };
            col = col.child(div().text_color(c).child(SharedString::from(text)));
        }
        col
    }
}
