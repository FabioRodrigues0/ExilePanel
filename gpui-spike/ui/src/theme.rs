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

    // ── Camadas de superfície (derivadas de `bg_*`/`line_*` em `layered`) ──
    // Do mais fundo para o mais à frente: page < input < panel < card <
    // hover < elevated. Os ecrãs usam estes nomes em vez de escolher `bg_N`.
    /// Fundo da janela (o mais escuro do chrome).
    pub surface_page: Hsla,
    /// Painéis grandes (sidebar, colunas).
    pub surface_panel: Hsla,
    /// Cards dentro de painéis — mais claros que a página para saltarem.
    pub surface_card: Hsla,
    /// Cabeçalho de card (faixa ligeiramente mais clara que o card).
    pub surface_card_header: Hsla,
    /// Campos de texto/valor (afundados, abaixo do painel).
    pub surface_input: Hsla,
    /// Hover de linhas/botões.
    pub surface_hover: Hsla,
    /// Popups, tooltips de chrome e menus (acima de tudo).
    pub surface_elevated: Hsla,
    /// Borda 1px subtil (cards, painéis).
    pub border_subtle: Hsla,
    /// Borda 1px mais marcada (popups, card seleccionado sem foco).
    pub border_strong: Hsla,

    // ── Delta (painel «Se equipado / Se removido / Este nó») ──
    /// Fundo quase preto do painel de delta.
    pub delta_bg: Hsla,
    /// Faixa alternada das linhas do painel de delta.
    pub delta_stripe: Hsla,
    /// Ganho (valor) e a sua % (mais apagada).
    pub delta_pos: Hsla,
    pub delta_pos_dim: Hsla,
    /// Perda (valor) e a sua %.
    pub delta_neg: Hsla,
    pub delta_neg_dim: Hsla,

    /// Cores de item estilo jogo (tipos de mod, sockets) — iguais em todos
    /// os presets.
    pub items: crate::item_colors::ItemColors,
}

impl gpui::Global for Theme {}

/// Muda a luminosidade de uma cor (`dl` em 0..1, positivo = mais clara).
fn shade(c: Hsla, dl: f32) -> Hsla {
    Hsla { l: (c.l + dl).clamp(0.0, 1.0), ..c }
}

/// Mesma cor com outra opacidade.
fn alpha(c: Hsla, a: f32) -> Hsla {
    Hsla { a, ..c }
}

impl Theme {
    pub fn dark() -> Self {
        Self::base_dark().layered()
    }

    /// Paleta base (só cores cruas); `layered` deriva as superfícies.
    fn base_dark() -> Self {
        let c = |h: u32| -> Hsla { rgb(h).into() };
        let z: Hsla = rgb(0x000000).into();
        Self {
            // Escuro = cinzentos escuros NEUTROS (R≈G≈B, um nadinha frios),
            // não quase preto — o quase-preto é só do preset Contraste.
            bg_0: c(0x1a1a1b),
            bg_1: c(0x1f1f20),
            bg_2: c(0x262627),
            bg_3: c(0x2c2c2e),
            bg_hover: c(0x343436),
            line_0: c(0x303032),
            line_1: c(0x3a3a3d),
            line_2: c(0x515155),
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
            panel_bg: rgba(0x1c1c1df2).into(),
            surface_page: z,
            surface_panel: z,
            surface_card: z,
            surface_card_header: z,
            surface_input: z,
            surface_hover: z,
            surface_elevated: z,
            border_subtle: z,
            border_strong: z,
            delta_bg: z,
            delta_stripe: z,
            delta_pos: z,
            delta_pos_dim: z,
            delta_neg: z,
            delta_neg_dim: z,
            items: crate::item_colors::ItemColors::game(),
        }
    }

    /// Deriva as camadas de superfície e as cores de delta a partir da paleta
    /// base — um só sítio, igual para todos os presets. Os degraus são
    /// maiores que os de `bg_0..bg_3` para os cards se destacarem da página.
    fn layered(mut self) -> Self {
        // A página é o próprio bg_0 do preset (o tom de cada tema vem da
        // paleta base, não daqui); inputs um passo abaixo.
        self.surface_page = self.bg_0;
        self.surface_input = shade(self.bg_0, -0.03);
        // Sidebar/painéis: só um passo subtil acima da página (os cards é que
        // se destacam).
        self.surface_panel = shade(self.surface_page, 0.012);
        self.surface_card = shade(self.bg_2, 0.012);
        self.surface_card_header = shade(self.bg_2, 0.03);
        self.surface_hover = shade(self.bg_hover, 0.015);
        self.surface_elevated = shade(self.bg_3, 0.035);
        self.border_subtle = self.line_1;
        self.border_strong = self.line_2;
        // Painel de delta sempre quase preto, em qualquer preset.
        self.delta_bg = Hsla { l: (self.bg_0.l - 0.045).clamp(0.0, 0.025), ..self.bg_0 };
        self.delta_stripe = alpha(self.fg_0, 0.035);
        self.delta_pos = self.ok;
        self.delta_pos_dim = alpha(self.ok, 0.7);
        self.delta_neg = self.bad;
        self.delta_neg_dim = alpha(self.bad, 0.7);
        self
    }

    /// Variante mais fria/escura (azul).
    pub fn midnight() -> Self {
        let c = |h: u32| -> Hsla { rgb(h).into() };
        let mut t = Self::base_dark();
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
        t.layered()
    }

    /// Variante quente (âmbar/dourado), estilo PoE clássico.
    pub fn amber() -> Self {
        let c = |h: u32| -> Hsla { rgb(h).into() };
        let mut t = Self::base_dark();
        t.bg_0 = c(0x15110a);
        t.bg_1 = c(0x1c1710);
        t.bg_2 = c(0x241d12);
        t.bg_3 = c(0x2c2416);
        t.bg_hover = c(0x342a1a);
        t.line_0 = c(0x2a2620);
        t.line_1 = c(0x3d3320);
        t.line_2 = c(0x5e4e2c);
        t.focus = c(0xd9a94a);
        t.fg_0 = c(0xf5ead2);
        t.panel_bg = rgba(0x241d12f2).into();
        t.layered()
    }

    /// Alto contraste (fundo quase preto, texto e linhas mais fortes).
    pub fn contrast() -> Self {
        let c = |h: u32| -> Hsla { rgb(h).into() };
        let mut t = Self::base_dark();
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
        t.layered()
    }

    /// Tema ativo da app, lido em runtime (global do gpui). Os componentes
    /// com estado (Select, NumberInput, TextEdit, …) leem-no em cada render:
    /// mudar de preset muda-os todos sem guardar cópias.
    pub fn current(cx: &gpui::App) -> Theme {
        cx.try_global::<Theme>().cloned().unwrap_or_else(Self::dark)
    }

    /// Instala `theme` como tema ativo e redesenha as janelas.
    pub fn install(theme: Theme, cx: &mut gpui::App) {
        cx.set_global(theme);
        cx.refresh_windows();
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

    /// Cor semântica de um stat pelo nome (Str/Dex/Int, resistências e
    /// danos por elemento, vida/mana/ES). Genérico por palavra-chave;
    /// `None` = stat neutro.
    pub fn stat_color(&self, stat: &str) -> Option<Hsla> {
        let s = stat.to_ascii_lowercase();
        let has = |k: &str| s.contains(k);
        Some(if has("str") && !has("strike") {
            self.c_str
        } else if has("dex") {
            self.c_dex
        } else if has("int") && !has("into") {
            self.c_int
        } else if has("fire") {
            self.c_fire
        } else if has("cold") {
            self.c_cold
        } else if has("lightning") {
            self.c_lightning
        } else if has("chaos") {
            self.c_chaos
        } else if has("energyshield") || has("energy shield") {
            self.c_es
        } else if has("mana") {
            self.c_mana
        } else if has("life") {
            self.c_life
        } else {
            return None;
        })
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn surfaces_are_layered() {
        for (_, t) in Theme::presets() {
            assert!(t.surface_input.l <= t.surface_page.l);
            assert!(t.surface_page.l < t.surface_card.l);
            assert!(t.surface_panel.l < t.surface_card.l);
            assert!(t.delta_bg.l <= 0.025, "painel de delta quase preto");
            let step = t.surface_panel.l - t.surface_page.l;
            assert!(step > 0.0 && step < 0.02, "sidebar só um passo acima da página");
            assert!(t.surface_card.l < t.surface_elevated.l);
            assert!(t.delta_bg.l <= t.surface_page.l);
            assert!(t.border_subtle.l > t.surface_card.l);
        }
    }

    #[test]
    fn dark_is_gray_contrast_is_near_black() {
        let d = Theme::dark();
        assert!(d.surface_page.l > 0.09 && d.surface_page.l < 0.2, "Escuro = cinzento escuro");
        assert!(Theme::contrast().surface_page.l < 0.04, "Contraste = quase preto");
    }

    #[test]
    fn dark_is_neutral_gray() {
        // Sem tom quente: canais quase iguais, azul nunca abaixo do vermelho.
        let d = Theme::dark();
        for c in [d.surface_page, d.surface_panel, d.surface_card, d.border_subtle] {
            let r = c.to_rgb();
            assert!((r.r - r.g).abs() < 0.01 && (r.g - r.b).abs() < 0.02, "{r:?}");
            assert!(r.b >= r.r - 1e-4, "{r:?}");
        }
    }

    #[test]
    fn stat_colors() {
        let t = Theme::dark();
        assert_eq!(t.stat_color("Str"), Some(t.c_str));
        assert_eq!(t.stat_color("FireResist"), Some(t.c_fire));
        assert_eq!(t.stat_color("EnergyShield"), Some(t.c_es));
        assert_eq!(t.stat_color("CritChance"), None);
    }
}
