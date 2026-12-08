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
    /// O cálculo não a conta (Bonded sem o nó que a desbloqueia).
    pub inactive: bool,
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

/// O círculo de um socket (sem interacção).
fn socket_dot(th: &Theme, s: &SocketSpec, size: f32) -> gpui::Div {
    let ic = &th.items;
    let border = if size >= 18.0 { 2.0 } else { 1.0 };
    let dot = div()
        .size(px(size))
        .flex_shrink_0()
        .rounded_full()
        .border(px(border))
        .flex()
        .items_center()
        .justify_center()
        .overflow_hidden();
    match (&s.colour, &s.item) {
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
                        .size(px(size - 2.0 * border))
                        .rounded_full()
                        .object_fit(ObjectFit::Cover),
                ),
                None => d.child(div().size(px(size * 0.55)).rounded_full().bg(col)),
            }
        }
    }
}

/// Socket pronto a pôr no ecrã: com `interactive` e ocupado, hover → tooltip
/// com o nome e os mods do item encaixado.
fn socket_cell(th: &Theme, id_prefix: &str, i: usize, s: &SocketSpec, size: f32, interactive: bool) -> AnyElement {
    let dot = socket_dot(th, s, size);
    match (&s.item, interactive) {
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
    }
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
        row = row.child(socket_cell(th, id_prefix, i, s, size, interactive));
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

/// Geometria dos sockets por cima da arte do item (como no inventário do
/// jogo): 1 centrado, 2 lado a lado, 3+ em duas colunas (2×2, 3×2…). Nos
/// sockets com links (PoE1) a ordem é em serpentina, para cada socket ficar
/// encostado ao seguinte; sem links a última linha ímpar fica centrada.
#[derive(Clone, Debug, PartialEq)]
pub struct SocketLayout {
    pub size: f32,
    /// Canto superior esquerdo de cada socket, dentro de `w × h`.
    pub pos: Vec<(f32, f32)>,
}

/// Espaço entre sockets, em fracção do tamanho.
const SOCKET_GAP: f32 = 0.3;

pub fn socket_layout(n: usize, w: f32, h: f32, snake: bool, max_size: f32) -> SocketLayout {
    if n == 0 {
        return SocketLayout { size: 0.0, pos: vec![] };
    }
    // Itens estreitos (1 de largura no jogo) levam uma só coluna.
    let narrow = w < h * 0.5;
    let cols = if n == 1 || narrow { 1 } else { 2 };
    let rows = n.div_ceil(cols);
    let span = |k: usize| k as f32 + (k as f32 - 1.0) * SOCKET_GAP;
    let size = (w * 0.86 / span(cols)).min(h * 0.86 / span(rows)).min(max_size).max(6.0);
    let step = size * (1.0 + SOCKET_GAP);
    let grid_w = size * span(cols);
    let grid_h = size * span(rows);
    let (x0, y0) = ((w - grid_w) / 2.0, (h - grid_h) / 2.0);
    let pos = (0..n)
        .map(|i| {
            let r = i / cols;
            let mut c = i % cols;
            if snake && cols == 2 && r % 2 == 1 {
                c = 1 - c;
            }
            let last_alone = !snake && cols == 2 && r == rows - 1 && n % 2 == 1;
            let x = if last_alone { (w - size) / 2.0 } else { x0 + c as f32 * step };
            (x, y0 + r as f32 * step)
        })
        .collect();
    SocketLayout { size, pos }
}

/// Sockets grandes por cima da arte do item (célula `w × h`), estilo
/// inventário do jogo. Devolve um elemento do tamanho da célula, para pôr
/// em `absolute` por cima da arte.
pub fn item_sockets_overlay(
    th: &Theme,
    id_prefix: &str,
    sockets: &[SocketSpec],
    w: f32,
    h: f32,
    interactive: bool,
) -> AnyElement {
    let snake = sockets.iter().any(|s| s.colour.is_some());
    let lay = socket_layout(sockets.len(), w, h, snake, 34.0);
    let ic = &th.items;
    let mut root = div().relative().w(px(w)).h(px(h));
    // Ligações primeiro (ficam por baixo dos círculos).
    let thick = (lay.size * 0.3).max(2.0);
    for (i, s) in sockets.iter().enumerate() {
        let (Some(a), Some(b)) = (lay.pos.get(i), lay.pos.get(i + 1)) else { continue };
        if !s.linked_next {
            continue;
        }
        let half = lay.size / 2.0;
        let (ca, cb) = ((a.0 + half, a.1 + half), (b.0 + half, b.1 + half));
        let bar = if (ca.1 - cb.1).abs() < 0.5 {
            div().left(px(ca.0.min(cb.0))).top(px(ca.1 - thick / 2.0)).w(px((ca.0 - cb.0).abs())).h(px(thick))
        } else {
            div().left(px(ca.0 - thick / 2.0)).top(px(ca.1.min(cb.1))).w(px(thick)).h(px((ca.1 - cb.1).abs()))
        };
        root = root.child(bar.absolute().bg(ic.socket_link));
    }
    for (i, (s, p)) in sockets.iter().zip(&lay.pos).enumerate() {
        root = root.child(
            div()
                .absolute()
                .left(px(p.0))
                .top(px(p.1))
                .child(socket_cell(th, id_prefix, i, s, lay.size, interactive)),
        );
    }
    root.into_any_element()
}

/// Opacidade das linhas que o cálculo não conta.
pub const INACTIVE_ALPHA: f32 = 0.45;

/// Nota por baixo de linhas Bonded inactivas.
pub fn inactive_bonded_note(th: &Theme) -> gpui::Div {
    div()
        .pt_0p5()
        .text_color(th.ramp_3)
        .text_size(px(10.5))
        .italic()
        .child(crate::t("Bonded modifiers inactive: the passive that unlocks them is not allocated"))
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
            let c = if m.inactive { c.opacity(INACTIVE_ALPHA) } else { c };
            col = col.child(
                div().text_color(c).when(m.inactive, |d| d.line_through()).child(SharedString::from(text)),
            );
        }
        if self.item.mods.iter().any(|m| m.inactive) {
            col = col.child(inactive_bonded_note(&self.th));
        }
        col
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.01
    }

    #[test]
    fn one_socket_centred() {
        let l = socket_layout(1, 100.0, 100.0, false, 34.0);
        assert!(close(l.size, 34.0));
        assert!(close(l.pos[0].0, 33.0) && close(l.pos[0].1, 33.0));
    }

    #[test]
    fn two_side_by_side_same_row() {
        let l = socket_layout(2, 120.0, 160.0, false, 34.0);
        assert!(close(l.pos[0].1, l.pos[1].1));
        assert!(l.pos[1].0 > l.pos[0].0 + l.size);
        // Centrado na horizontal.
        let right = 120.0 - (l.pos[1].0 + l.size);
        assert!(close(l.pos[0].0, right));
    }

    #[test]
    fn four_in_2x2_grid_inside_cell() {
        let l = socket_layout(4, 92.0, 164.0, false, 34.0);
        assert!(close(l.pos[0].1, l.pos[1].1) && close(l.pos[2].1, l.pos[3].1));
        assert!(close(l.pos[0].0, l.pos[2].0) && close(l.pos[1].0, l.pos[3].0));
        for p in &l.pos {
            assert!(p.0 >= 0.0 && p.1 >= 0.0 && p.0 + l.size <= 92.0 && p.1 + l.size <= 164.0);
        }
    }

    #[test]
    fn three_without_links_centres_last_and_snake_turns() {
        let l = socket_layout(3, 100.0, 100.0, false, 34.0);
        assert!(close(l.pos[2].0, (100.0 - l.size) / 2.0));
        // PoE1 6 sockets: 0→1 na 1.ª linha, 2 por baixo do 1, 3 por baixo do 0.
        let l = socket_layout(6, 115.0, 164.0, true, 34.0);
        assert!(close(l.pos[2].0, l.pos[1].0) && l.pos[2].1 > l.pos[1].1);
        assert!(close(l.pos[3].0, l.pos[0].0) && close(l.pos[3].1, l.pos[2].1));
        assert!(close(l.pos[4].0, l.pos[0].0));
    }

    #[test]
    fn narrow_items_use_one_column() {
        let l = socket_layout(3, 40.0, 120.0, true, 34.0);
        assert!(l.pos.iter().all(|p| close(p.0, l.pos[0].0)));
    }
}
