//! Cores de item estilo jogo (tipos de mod e sockets).
//!
//! Ficam no `Theme` (`th.items`) para os ecrãs não usarem cores soltas, mas
//! são as mesmas em todos os presets: replicam a caixa de item do jogo.

use gpui::{rgb, Hsla};

#[derive(Clone, Debug)]
pub struct ItemColors {
    // ── Tipos de mod ──
    pub mod_enchant: Hsla,
    /// Mods dados por runas / soul cores / idols encaixados.
    pub mod_rune: Hsla,
    /// Parte «Bonded» das runas (PoE2).
    pub mod_bonded: Hsla,
    pub mod_implicit: Hsla,
    pub mod_explicit: Hsla,
    pub mod_crafted: Hsla,
    pub mod_fractured: Hsla,
    pub mod_desecrated: Hsla,
    pub mod_corrupted: Hsla,

    // ── Sockets ──
    pub socket_r: Hsla,
    pub socket_g: Hsla,
    pub socket_b: Hsla,
    pub socket_w: Hsla,
    /// Abyssal (PoE1 «A»).
    pub socket_a: Hsla,
    /// Delve / resonator (PoE1 «DV») e outros.
    pub socket_other: Hsla,
    /// Ligação entre sockets (PoE1).
    pub socket_link: Hsla,
    /// Fundo e borda de um socket vazio.
    pub socket_empty: Hsla,
    pub socket_rim: Hsla,
    /// Socket ocupado no PoE2 por tipo de item encaixado.
    pub socketed_rune: Hsla,
    pub socketed_soul_core: Hsla,
    pub socketed_other: Hsla,
}

impl ItemColors {
    pub fn game() -> Self {
        let c = |h: u32| -> Hsla { rgb(h).into() };
        Self {
            mod_enchant: c(0xb8daf1),
            mod_rune: c(0x8fc3e6),
            mod_bonded: c(0x7cc9a4),
            mod_implicit: c(0x8888ff),
            mod_explicit: c(0x8888ff),
            mod_crafted: c(0xb4c9ff),
            mod_fractured: c(0xa29162),
            mod_desecrated: c(0xc08ee0),
            mod_corrupted: c(0xd20000),
            socket_r: c(0xd04a40),
            socket_g: c(0x6fbf4f),
            socket_b: c(0x5a8ee0),
            socket_w: c(0xe8e6e0),
            socket_a: c(0x6b6b80),
            socket_other: c(0x9a7fc8),
            socket_link: c(0xc8b083),
            socket_empty: c(0x15130f),
            socket_rim: c(0x5c5240),
            socketed_rune: c(0x8fc3e6),
            socketed_soul_core: c(0xd9a94a),
            socketed_other: c(0xc08ee0),
        }
    }

    /// Cor do socket PoE1 pela letra `sColour`.
    pub fn socket_colour(&self, s: &str) -> Hsla {
        match s.to_ascii_uppercase().as_str() {
            "R" => self.socket_r,
            "G" => self.socket_g,
            "B" => self.socket_b,
            "W" => self.socket_w,
            "A" => self.socket_a,
            _ => self.socket_other,
        }
    }

    /// Cor do item encaixado (PoE2) pelo tipo ("rune", "soul_core", …).
    pub fn socketed(&self, kind: &str) -> Hsla {
        match kind {
            "rune" => self.socketed_rune,
            "soul_core" => self.socketed_soul_core,
            _ => self.socketed_other,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn socket_colours_by_letter_and_kind() {
        let c = ItemColors::game();
        assert_eq!(c.socket_colour("r"), c.socket_r);
        assert_eq!(c.socket_colour("G"), c.socket_g);
        assert_eq!(c.socket_colour("B"), c.socket_b);
        assert_eq!(c.socket_colour("W"), c.socket_w);
        assert_eq!(c.socket_colour("A"), c.socket_a);
        assert_eq!(c.socket_colour("DV"), c.socket_other);
        assert_eq!(c.socketed("rune"), c.socketed_rune);
        assert_eq!(c.socketed("soul_core"), c.socketed_soul_core);
        assert_eq!(c.socketed("idol"), c.socketed_other);
        // Tipos de mod distinguíveis entre si (o explicit pode igualar o implicit).
        let kinds = [c.mod_enchant, c.mod_rune, c.mod_bonded, c.mod_explicit, c.mod_crafted, c.mod_fractured, c.mod_desecrated, c.mod_corrupted];
        for (i, a) in kinds.iter().enumerate() {
            for b in &kinds[i + 1..] {
                assert_ne!(a, b);
            }
        }
    }

    /// Mesmas cores de item em todos os presets do tema.
    #[test]
    fn same_item_colours_in_every_preset() {
        let g = ItemColors::game();
        for (_, t) in crate::theme::Theme::presets() {
            assert_eq!(t.items.mod_rune, g.mod_rune);
            assert_eq!(t.items.socket_r, g.socket_r);
        }
    }
}
