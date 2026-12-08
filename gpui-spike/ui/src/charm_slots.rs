//! Fila de charm slots (PoE2): os slots que a personagem tem, cada um com o
//! seu charm ou vazio, e os que faltam até ao máximo do jogo, bloqueados.
//! Cabeçalho «Charms N/M» com tooltip das fontes (cinto, quests, passivas…).
//!
//! Os charms equipados são células do chamador (arte, tooltip e clique de cada
//! ecrã); o componente só dispõe a fila e desenha os vazios e os bloqueados.

use crate::i18n::{t, tf, tr};
use crate::theme::{Theme, FONT};
use gpui::*;

/// Dados dos charm slots (vindos do cálculo).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CharmSlotsSpec {
    /// Slots disponíveis (já cortados pelo máximo).
    pub total: usize,
    /// Máximo do jogo.
    pub max: usize,
    /// Soma das fontes antes do corte.
    pub uncapped: f64,
    /// Origem de cada slot disponível (`None` = sem origem conhecida).
    pub slot_sources: Vec<Option<String>>,
    /// Fontes (origem, nº de slots), para o tooltip do cabeçalho.
    pub sources: Vec<(String, f64)>,
}

/// O que cada posição da fila mostra.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CharmCell {
    /// Charm equipado (índice na lista do chamador).
    Charm(usize),
    /// Slot disponível sem charm (origem do slot).
    Empty(Option<String>),
    /// Acima dos slots disponíveis, até ao máximo.
    Locked,
}

/// Disposição da fila: os charms primeiro, depois os vazios e os bloqueados
/// até ao máximo. Charms a mais do que os slots (dados antigos) aparecem na
/// mesma, sem empurrar os bloqueados para fora.
pub fn charm_cells(spec: &CharmSlotsSpec, charms: usize) -> Vec<CharmCell> {
    let mut out: Vec<CharmCell> = (0..charms).map(CharmCell::Charm).collect();
    for i in charms..spec.total {
        out.push(CharmCell::Empty(spec.slot_sources.get(i).cloned().flatten()));
    }
    for _ in spec.total.max(charms)..spec.max {
        out.push(CharmCell::Locked);
    }
    out
}

/// Texto do tooltip do cabeçalho: fontes e máximo.
pub fn charm_sources_text(spec: &CharmSlotsSpec) -> String {
    let mut lines = vec![t("Charm slots").to_string()];
    if spec.sources.is_empty() {
        lines.push(t("No source of charm slots (belt, quests, passives…).").to_string());
    }
    for (src, n) in &spec.sources {
        lines.push(format!("+{} {}", fmt_n(*n), tr(src)));
    }
    lines.push(tf("Game maximum: {}", &[&spec.max]));
    if spec.uncapped > spec.max as f64 {
        lines.push(tf("Sources add up to {}; only {} count.", &[&fmt_n(spec.uncapped), &spec.max]));
    }
    lines.join("\n")
}

fn fmt_n(n: f64) -> String {
    if n.fract() == 0. { format!("{}", n as i64) } else { format!("{n:.1}") }
}

struct TextTip {
    th: Theme,
    text: SharedString,
}

impl Render for TextTip {
    fn render(&mut self, _w: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        crate::components::tooltip(&self.th, self.text.clone())
    }
}

fn with_tip(el: Stateful<Div>, th: &Theme, text: String) -> Stateful<Div> {
    let th = th.clone();
    let text = SharedString::from(text);
    el.tooltip(move |_w, app| {
        let (th, text) = (th.clone(), text.clone());
        app.new(|_| TextTip { th, text }).into()
    })
}

/// Fila completa: cabeçalho + células. `charms` = células dos charms
/// equipados (do chamador); `w`/`h` = tamanho de cada célula.
pub fn charm_slots_row(th: &Theme, id: &str, spec: &CharmSlotsSpec, charms: Vec<AnyElement>, w: f32, h: f32) -> AnyElement {
    let n_charms = charms.len();
    let mut charms: Vec<Option<AnyElement>> = charms.into_iter().map(Some).collect();
    let header = with_tip(
        div()
            .id(SharedString::from(format!("{id}-head")))
            .pt_1()
            .w_full()
            .flex()
            .justify_center()
            .gap_1()
            .text_color(th.ramp_3)
            .font_family(FONT)
            .text_size(px(10.0))
            .child(SharedString::from(t("Charms")))
            .child(
                div()
                    .text_color(if n_charms < spec.total { th.ok } else { th.ramp_2 })
                    .child(SharedString::from(format!("{n_charms}/{}", spec.total))),
            ),
        th,
        charm_sources_text(spec),
    );
    let mut row = div().flex().flex_wrap().justify_center().w_full().gap_1();
    for (i, cell) in charm_cells(spec, n_charms).into_iter().enumerate() {
        let frame = || {
            div()
                .id(SharedString::from(format!("{id}-{i}")))
                .w(px(w))
                .h(px(h))
                .flex_shrink_0()
                .rounded_sm()
                .border_1()
                .flex()
                .items_center()
                .justify_center()
                .font_family(FONT)
                .text_size(px(9.0))
        };
        row = row.child(match cell {
            CharmCell::Charm(k) => charms[k].take().unwrap_or_else(|| div().into_any_element()),
            CharmCell::Empty(src) => with_tip(
                frame()
                    .border_color(th.line_1)
                    .bg(th.surface_card)
                    .text_color(th.ramp_3)
                    .child(SharedString::from(t("Empty"))),
                th,
                match src {
                    Some(s) => tf("Empty charm slot — from {}", &[&tr(&s)]),
                    None => t("Empty charm slot").to_string(),
                },
            )
            .into_any_element(),
            CharmCell::Locked => with_tip(
                frame()
                    .border_color(th.line_0)
                    .bg(th.bg_0)
                    .opacity(0.45)
                    .text_color(th.ramp_3)
                    .child(SharedString::from("✕")),
                th,
                t("Locked charm slot: the character doesn't have it (more slots come from the belt, quests or passives).").to_string(),
            )
            .into_any_element(),
        });
    }
    div()
        .flex()
        .flex_col()
        .w_full()
        .gap_1()
        .child(header)
        .child(row)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{charm_cells, charm_sources_text, CharmCell, CharmSlotsSpec};

    fn spec(total: usize, max: usize) -> CharmSlotsSpec {
        CharmSlotsSpec {
            total,
            max,
            uncapped: total as f64,
            slot_sources: (0..total).map(|i| Some(if i < 2 { "Belt".into() } else { "Quest rewards".into() })).collect(),
            sources: vec![],
        }
    }

    #[test]
    fn empty_and_locked_up_to_max() {
        let c = charm_cells(&spec(3, 6), 1);
        assert_eq!(
            c,
            vec![
                CharmCell::Charm(0),
                CharmCell::Empty(Some("Belt".into())),
                CharmCell::Empty(Some("Quest rewards".into())),
                CharmCell::Locked,
                CharmCell::Locked,
                CharmCell::Locked,
            ]
        );
    }

    #[test]
    fn no_slots() {
        assert_eq!(charm_cells(&spec(0, 6), 0), vec![CharmCell::Locked; 6]);
    }

    #[test]
    fn more_charms_than_slots() {
        let c = charm_cells(&spec(1, 3), 2);
        assert_eq!(c, vec![CharmCell::Charm(0), CharmCell::Charm(1), CharmCell::Locked]);
    }

    #[test]
    fn sources_text_mentions_cap() {
        let mut s = spec(6, 6);
        s.uncapped = 8.;
        s.sources = vec![("Belt".into(), 3.), ("Quest rewards".into(), 1.), ("Passive: X".into(), 4.)];
        let txt = charm_sources_text(&s);
        assert!(txt.contains("+3 Belt"));
        assert!(txt.contains("8"));
    }
}
