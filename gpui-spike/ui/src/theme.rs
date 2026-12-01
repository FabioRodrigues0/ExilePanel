//! Design tokens portados de `src/css/theme.css` (oklch → hex sRGB aprox.).
//! Fonte única da paleta — mudar aqui muda toda a UI (pedido do user:
//! component-based, alterar num sítio altera em todo o lado).

use gpui::{rgb, rgba, Hsla};

/// Fonte do jogo (mesma de theme.css). Carregada em `App` via add_fonts.
pub const FONT: &str = "Fontin SmallCaps";

#[derive(Clone)]
pub struct Theme {
    pub bg_0: Hsla,
    pub bg_1: Hsla,
    pub bg_2: Hsla,
    pub bg_3: Hsla,
    pub bg_hover: Hsla,
    pub line_0: Hsla,
    pub line_1: Hsla,
    pub line_2: Hsla,
    pub fg_0: Hsla,
    pub ramp_1: Hsla,
    pub ramp_2: Hsla,
    pub ramp_3: Hsla,
    pub focus: Hsla,
    pub ok: Hsla,
    pub warn: Hsla,
    pub bad: Hsla,
    pub c_life: Hsla,
    pub c_mana: Hsla,
    pub c_es: Hsla,
    pub c_fire: Hsla,
    pub c_cold: Hsla,
    pub c_lightning: Hsla,
    pub c_chaos: Hsla,
    pub c_physical: Hsla,
    pub c_unique: Hsla,
    pub c_rare: Hsla,
    pub c_magic: Hsla,
    pub c_normal: Hsla,
    pub c_gem: Hsla,
    /// Atributos (cor das gems no PoE): STR vermelho, DEX verde, INT azul.
    pub c_str: Hsla,
    pub c_dex: Hsla,
    pub c_int: Hsla,
    pub c_currency: Hsla,
    /// Fundo translúcido do painel de overlay (sobre o jogo).
    pub panel_bg: Hsla,
}

impl Theme {
    pub fn dark() -> Self {
        let c = |h: u32| -> Hsla { rgb(h).into() };
        Self {
            bg_0: c(0x121010),
            bg_1: c(0x171513),
            bg_2: c(0x1c1a18),
            bg_3: c(0x222018),
            bg_hover: c(0x272420),
            line_0: c(0x2a2620),
            line_1: c(0x332f27),
            line_2: c(0x4a4336),
            fg_0: c(0xf3efe8),
            ramp_1: c(0xc4bcac),
            ramp_2: c(0x9a9183),
            ramp_3: c(0x8b8275),
            focus: c(0x6ea8ff),
            ok: c(0x5fbf5f),
            warn: c(0xd9b24a),
            bad: c(0xd26b6b),
            c_life: c(0xe0585b),
            c_mana: c(0x7aa0e8),
            c_es: c(0x7fc4d6),
            c_physical: c(0xd4a574), // Physical: gold/bronze like PoE
            c_fire: c(0xe08a4a),
            c_cold: c(0x7fb8e0),
            c_lightning: c(0xf2e04a),
            c_chaos: c(0xc06fd0),
            c_unique: c(0xaf6025),
            c_rare: c(0xdcc56e),
            c_magic: c(0x8a8aff),
            c_normal: c(0xe0ddd6),
            c_gem: c(0x1ba29b),
            c_str: c(0xc94a4a),
            c_dex: c(0x5fb14d),
            c_int: c(0x5b8bd9),
            c_currency: c(0xc9a86a),
            panel_bg: rgba(0x1c1a18f2).into(),
        }
    }

    /// Variante mais fria/escura (azul).
    pub fn midnight() -> Self {
        let c = |h: u32| -> Hsla { rgb(h).into() };
        let mut t = Self::dark();
        t.bg_0 = c(0x0b0e16);
        t.bg_1 = c(0x111522);
        t.bg_2 = c(0x161b2b);
        t.bg_3 = c(0x1c2333);
        t.bg_hover = c(0x232c40);
        t.line_0 = c(0x1e2740);
        t.line_1 = c(0x2a3350);
        t.line_2 = c(0x3d4a73);
        t.focus = c(0x7aa2ff);
        t.panel_bg = rgba(0x161b2bf2).into();
        t
    }

    /// Variante quente (âmbar/dourado), estilo PoE clássico.
    pub fn amber() -> Self {
        let c = |h: u32| -> Hsla { rgb(h).into() };
        let mut t = Self::dark();
        t.bg_0 = c(0x15110a);
        t.bg_1 = c(0x1c1710);
        t.bg_2 = c(0x241d12);
        t.bg_3 = c(0x2c2416);
        t.bg_hover = c(0x342a1a);
        t.line_1 = c(0x3d3320);
        t.line_2 = c(0x5e4e2c);
        t.focus = c(0xd9a94a);
        t.fg_0 = c(0xf5ead2);
        t.panel_bg = rgba(0x241d12f2).into();
        t
    }

    /// Alto contraste (fundo quase preto, texto e linhas mais fortes).
    pub fn contrast() -> Self {
        let c = |h: u32| -> Hsla { rgb(h).into() };
        let mut t = Self::dark();
        t.bg_0 = c(0x050505);
        t.bg_1 = c(0x0c0c0c);
        t.bg_2 = c(0x141414);
        t.bg_3 = c(0x1c1c1c);
        t.bg_hover = c(0x262626);
        t.line_0 = c(0x333333);
        t.line_1 = c(0x454545);
        t.line_2 = c(0x6a6a6a);
        t.fg_0 = c(0xffffff);
        t.ramp_1 = c(0xdcdcdc);
        t.focus = c(0x9cc3ff);
        t.panel_bg = rgba(0x0c0c0cf7).into();
        t
    }

    /// Lista de temas por nome (p/ o seletor nas Settings).
    pub fn presets() -> Vec<(&'static str, Theme)> {
        vec![
            ("Escuro", Self::dark()),
            ("Meia-noite", Self::midnight()),
            ("Âmbar", Self::amber()),
            ("Contraste", Self::contrast()),
        ]
    }

    /// Tema por nome (fallback = Escuro).
    pub fn by_name(name: &str) -> Theme {
        Self::presets()
            .into_iter()
            .find(|(n, _)| *n == name)
            .map(|(_, t)| t)
            .unwrap_or_else(Self::dark)
    }

    /// Cor do nome do item pela raridade (texto cru do jogo, case-insensitive).
    pub fn rarity(&self, rarity: &str) -> Hsla {
        let r = rarity.to_lowercase();
        if r.contains("gem") {
            self.c_gem
        } else if r.contains("unique") {
            self.c_unique
        } else if r.contains("rare") {
            self.c_rare
        } else if r.contains("magic") {
            self.c_magic
        } else {
            self.c_normal
        }
    }
}
