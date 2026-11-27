//! ExilePanel GPUI Spike Application (Fase 1 — ui crate + R4/R5).
//!
//! Validates:
//! - R1: Transparent, borderless, always-on-top overlay window
//! - R2: Linux/Wayland GPUI Vulkan runtime + Fontin SmallCaps font
//! - R4: Passive skill tree drawing ~1,500 nodes + connecting lines with pan/zoom
//! - R5: Real .webp game asset decoding and rendering via GPUI `img()`
//! - Design system: Reusable component library from `ui` crate (zero duplicated markup)

mod passive_tree;

use std::{borrow::Cow, sync::Arc};

use gpui::{
    div, img, prelude::*, px, size, App, Bounds, Context, Image, ImageFormat,
    IntoElement, ParentElement, Render, Styled, Window,
    WindowBackgroundAppearance, WindowBounds, WindowDecorations, WindowKind, WindowOptions,
};
use gpui_platform::application;

use passive_tree::PassiveTree;
use ui::{components::*, theme::Theme, FONT};

// Embedded game font
const FONTIN: &[u8] = include_bytes!("../../../src/fonts/fontin-smallcaps.ttf");

// R5: Real game WebP assets embedded from resources
const BOOTS_WEBP: &[u8] = include_bytes!("../../resources/boots.webp");
const GEM_WEBP: &[u8] = include_bytes!("../../resources/gem.webp");

struct SpikeApp {
    theme: Theme,
    active_tab: usize,
    boots_img: Arc<Image>,
    gem_img: Arc<Image>,
    passive_tree: PassiveTree,
    trade_open: bool,
    active_mode_idx: usize,
    sample_checked: bool,
}

impl SpikeApp {
    fn new() -> Self {
        let boots_img = Arc::new(Image::from_bytes(ImageFormat::Webp, BOOTS_WEBP.to_vec()));
        let gem_img = Arc::new(Image::from_bytes(ImageFormat::Webp, GEM_WEBP.to_vec()));

        Self {
            theme: Theme::dark(),
            active_tab: 0,
            boots_img,
            gem_img,
            passive_tree: PassiveTree::new(),
            trade_open: true,
            active_mode_idx: 0,
            sample_checked: true,
        }
    }

    fn render_price_check(&self, _cx: &Context<Self>) -> impl IntoElement {
        let th = &self.theme;

        // 1. Header do item
        let hdr = item_header(
            th,
            "Rage Hoof",
            "Serpentscale Boots",
            Some("Armour & Evasion"),
            "Rare",
        );

        // 2. Imagem WebP do item (R5) centralizada
        let item_image_row = div()
            .flex()
            .justify_center()
            .items_center()
            .py_2()
            .bg(th.bg_0)
            .border_b_1()
            .border_color(th.line_1)
            .child(
                div()
                    .w(px(72.0))
                    .h(px(72.0))
                    .child(img(self.boots_img.clone()).size_full()),
            );

        // 3. Requirements numa só linha
        let reqs = requirements_line(
            th,
            &[("Level", "55"), ("Str", "40"), ("Dex", "40")],
        );

        // 4. Sockets W-B-R com links
        let socks = socket_display(
            th,
            &[
                &[SocketColor::Red, SocketColor::Green, SocketColor::Blue],
                &[SocketColor::White],
            ],
        );

        // 5. Implicits
        let implicits = vec![
            stat_row(
                th,
                true,
                "30% increased Movement Speed",
                "30%",
                Some(5),
                None,
                None,
            )
            .into_any_element(),
        ];

        // 6. Explicits com deltas inline vs equipado (+15 / +8% / -4%)
        let explicits = vec![
            stat_row(
                th,
                true,
                "+86 to maximum Life",
                "86",
                Some(15),
                Some("P1"),
                Some("MIN"),
            )
            .into_any_element(),
            stat_row(
                th,
                false,
                "58% increased Armour and Evasion",
                "58%",
                None,
                Some("P3"),
                None,
            )
            .into_any_element(),
            stat_row(
                th,
                true,
                "+34% to Cold Resistance",
                "34%",
                Some(8),
                Some("S2"),
                Some("MIN"),
            )
            .into_any_element(),
            stat_row(
                th,
                true,
                "+28% to Lightning Resistance",
                "28%",
                Some(-4),
                Some("S3"),
                None,
            )
            .into_any_element(),
        ];

        // 7. Footer
        let footer = div()
            .flex()
            .justify_between()
            .items_center()
            .px_2()
            .py_1p5()
            .child(
                div()
                    .text_color(th.c_life)
                    .font_family(FONT)
                    .text_size(px(11.0))
                    .child("● Equipado: Stride of the Falcon (-15 Life, -8% Cold)"),
            )
            .child(badge(th, "NOT CORRUPTED", Some(th.ok)));

        let left_card = item_card(
            th,
            div().child(hdr).child(item_image_row),
            Some(reqs),
            Some(socks),
            implicits,
            explicits,
            Some(footer),
        );

        // Painel direito: resultados do Trade + Valuation
        let trade_listings = div()
            .flex()
            .flex_col()
            .gap_1()
            .child(price_row(
                th,
                currency_amount(th, 45.0, "Chaos Orb"),
                83,
                Some(20),
                "@ExileTrader",
                "10m atrás",
            ))
            .child(price_row(
                th,
                currency_amount(th, 50.0, "Chaos Orb"),
                84,
                None,
                "@ShadowStalker",
                "22m atrás",
            ))
            .child(price_row(
                th,
                currency_amount(th, 1.2, "Divine Orb"),
                85,
                Some(20),
                "@PathMaster",
                "1h atrás",
            ))
            .child(price_row(
                th,
                currency_amount(th, 1.5, "Divine Orb"),
                86,
                Some(20),
                "@WraeclastKing",
                "3h atrás",
            ));

        let trade_collapsible = collapsible(
            th,
            "Resultados Trade (4 listados online)",
            self.trade_open,
            Some(4),
            trade_listings,
        );

        let valuation_panel = div()
            .flex()
            .flex_col()
            .gap_2()
            .p_2()
            .bg(th.bg_1)
            .border_1()
            .border_color(th.line_1)
            .rounded_sm()
            .child(
                div()
                    .flex()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .font_family(FONT)
                            .text_size(px(12.0))
                            .text_color(th.ramp_2)
                            .child("Preço Estimado:"),
                    )
                    .child(badge(th, "Confiança Alta (PoE Overlay II)", Some(th.ok))),
            )
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .gap_2()
                    .child(currency_amount(th, 48.0, "Chaos Orb"))
                    .child(
                        div()
                            .text_color(th.ramp_3)
                            .font_family(FONT)
                            .text_size(px(11.0))
                            .child("(~0.3 Divine)"),
                    ),
            );

        let right_col = div()
            .flex()
            .flex_col()
            .gap_3()
            .w(px(340.0))
            .child(valuation_panel)
            .child(trade_collapsible)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(button(th, "Abrir no Trade PoE", false))
                    .child(icon_button(th, "📋")),
            );

        div()
            .flex()
            .gap_4()
            .p_3()
            .child(left_card)
            .child(right_col)
    }

    fn render_showcase(&self, _cx: &Context<Self>) -> impl IntoElement {
        let th = &self.theme;

        let primitives_col = div()
            .flex()
            .flex_col()
            .gap_3()
            .w(px(380.0))
            .child(
                div()
                    .text_color(th.c_rare)
                    .font_family(FONT)
                    .text_size(px(15.0))
                    .border_b_1()
                    .border_color(th.line_1)
                    .pb_1()
                    .child("Primitivos do Sistema de Design"),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(button(th, "Botão Normal", false))
                    .child(button(th, "Selecionado", true))
                    .child(icon_button(th, "⚙"))
                    .child(icon_button(th, "✕")),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(checkbox(th, self.sample_checked, Some("Filtro Ativo")))
                    .child(checkbox(th, false, Some("Inativo"))),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(mode_button(th, &["MIN", "MAX"], self.active_mode_idx))
                    .child(mode_button(th, &["EXACT", "RANGE"], 1)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(badge(th, "CORRUPTED", Some(th.bad)))
                    .child(badge(th, "HUNTER", Some(th.ok)))
                    .child(badge(th, "T1", Some(th.c_rare)))
                    .child(badge(th, "P2", Some(th.c_cold)))
                    .child(badge(th, "S1", Some(th.warn))),
            )
            .child(tabs(th, &["Geral", "Preços", "Filtros", "Avançado"], 1))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(text_input(th, "Pesquisar mod...", "+to maximum Life"))
                    .child(dropdown(th, "Chaos Orb", Some("Moeda"))),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_4()
                    .child(spinner(th, Some("A sincronizar stash...")))
                    .child(delta_chip(th, 25, Some(" Life")))
                    .child(delta_chip(th, -12, Some("% Res"))),
            )
            .child(
                table(
                    th,
                    &["Stat", "Roll", "Tier"],
                    vec![
                        vec![
                            div().text_color(th.fg_0).child("+75 to Life").into_any_element(),
                            div().text_color(th.ramp_1).child("70-79").into_any_element(),
                            badge(th, "T1", Some(th.c_rare)).into_any_element(),
                        ],
                        vec![
                            div().text_color(th.fg_0).child("+42% Fire Res").into_any_element(),
                            div().text_color(th.ramp_1).child("42-45").into_any_element(),
                            badge(th, "T1", Some(th.c_fire)).into_any_element(),
                        ],
                        vec![
                            div().text_color(th.fg_0).child("+30% Cold Res").into_any_element(),
                            div().text_color(th.ramp_1).child("30-35").into_any_element(),
                            badge(th, "T3", Some(th.c_cold)).into_any_element(),
                        ],
                    ],
                ),
            );

        // PoE Domain Showcase: Gem Tooltip com arte real WebP (R5)
        let gem_art_card = div()
            .flex()
            .flex_col()
            .items_center()
            .bg(th.bg_0)
            .p_2()
            .border_1()
            .border_color(th.line_1)
            .rounded_sm()
            .child(
                div()
                    .w(px(54.0))
                    .h(px(54.0))
                    .mb_2()
                    .child(img(self.gem_img.clone()).size_full()),
            )
            .child(gem_tooltip(
                th,
                "Barrier Invocation",
                &["Spell", "AoE", "Duration", "Chaos"],
                20,
                20,
                "Creates a warding glyph that mitigates incoming damage and repels attackers.",
                &[
                    "Deals 642 to 964 Chaos Damage",
                    "Base duration is 6.00 seconds",
                    "Gain 45% of Damage as Ward",
                    "+2 to Level of all Chaos Skill Gems",
                ],
            ));

        let domain_col = div()
            .flex()
            .flex_col()
            .gap_3()
            .w(px(360.0))
            .child(
                div()
                    .text_color(th.c_rare)
                    .font_family(FONT)
                    .text_size(px(15.0))
                    .border_b_1()
                    .border_color(th.line_1)
                    .pb_1()
                    .child("Domínio PoE: Gem Tooltip + Arte WebP"),
            )
            .child(gem_art_card);

        div()
            .flex()
            .gap_4()
            .p_3()
            .child(primitives_col)
            .child(domain_col)
    }

    fn render_passive_tree(&self, _cx: &Context<Self>) -> impl IntoElement {
        let th = &self.theme;

        let controls = div()
            .flex()
            .items_center()
            .justify_between()
            .px_3()
            .py_1p5()
            .bg(th.bg_1)
            .border_b_1()
            .border_color(th.line_1)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .font_family(FONT)
                            .text_size(px(13.0))
                            .text_color(th.c_rare)
                            .child("R4: Passive Skill Tree Canvas Demo"),
                    )
                    .child(badge(
                        th,
                        format!("{} Nós", self.passive_tree.node_count()),
                        Some(th.ok),
                    ))
                    .child(badge(
                        th,
                        format!("{} Ligações", self.passive_tree.connection_count()),
                        Some(th.focus),
                    ))
                    .child(badge(th, "GPU Acelerado (Blade/Vulkan)", Some(th.ramp_2))),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .text_color(th.ramp_2)
                            .font_family(FONT)
                            .text_size(px(11.0))
                            .child(format!("Zoom: {:.1}x", self.passive_tree.zoom)),
                    ),
            );

        let canvas_view = self.passive_tree.render(th);

        div()
            .flex()
            .flex_col()
            .size_full()
            .child(controls)
            .child(div().flex_1().child(canvas_view))
    }
}

impl Render for SpikeApp {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let th = &self.theme;

        let nav_items = [
            ("💰", "Price Check"),
            ("🧩", "Componentes"),
            ("🌳", "Árvore (R4)"),
        ];

        let mut sidebar = div()
            .flex()
            .flex_col()
            .gap_1()
            .w(px(170.0))
            .bg(th.bg_0)
            .border_r_1()
            .border_color(th.line_1)
            .p_2();

        sidebar = sidebar.child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .px_2()
                .py_2()
                .mb_2()
                .border_b_1()
                .border_color(th.line_2)
                .child(
                    div()
                        .text_color(th.c_rare)
                        .font_family(FONT)
                        .text_size(px(14.0))
                        .child("EXILEPANEL"),
                ),
        );

        for (idx, (icon, label)) in nav_items.iter().enumerate() {
            let is_active = idx == self.active_tab;
            let bg_color = if is_active { th.bg_2 } else { th.bg_0 };
            let border_color = if is_active { th.focus } else { th.line_0 };
            let text_color = if is_active { th.fg_0 } else { th.ramp_2 };

            let tab_idx = idx;
            sidebar = sidebar.child(
                div()
                    .id(format!("nav-tab-{}", idx))
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .py_1p5()
                    .rounded_xs()
                    .border_l_2()
                    .border_color(border_color)
                    .bg(bg_color)
                    .text_color(text_color)
                    .font_family(FONT)
                    .text_size(px(13.0))
                    .cursor_pointer()
                    .hover(|s| s.bg(th.bg_hover).text_color(th.fg_0))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.active_tab = tab_idx;
                        cx.notify();
                    }))
                    .child(div().w(px(16.0)).child(icon.to_string()))
                    .child(div().child(label.to_string())),
            );
        }

        // Rodapé da barra de navegação com status
        sidebar = sidebar.child(
            div()
                .mt_auto()
                .pt_2()
                .border_t_1()
                .border_color(th.line_0)
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .font_family(FONT)
                        .text_size(px(10.0))
                        .text_color(th.ok)
                        .child("● GPUI + Blade OK"),
                )
                .child(
                    div()
                        .font_family(FONT)
                        .text_size(px(10.0))
                        .text_color(th.ramp_3)
                        .child("R1-R5 Spike Demo"),
                ),
        );

        let content = match self.active_tab {
            0 => self.render_price_check(cx).into_any_element(),
            1 => self.render_showcase(cx).into_any_element(),
            2 => self.render_passive_tree(cx).into_any_element(),
            _ => self.render_price_check(cx).into_any_element(),
        };

        div()
            .flex()
            .size_full()
            .bg(th.panel_bg)
            .font_family(FONT)
            .child(sidebar)
            .child(div().flex_1().overflow_hidden().child(content))
    }
}

fn main() {
    application().run(|cx: &mut App| {
        if let Err(e) = cx.text_system().add_fonts(vec![Cow::Borrowed(FONTIN)]) {
            eprintln!("falha a carregar Fontin: {e:#}");
        }

        let bounds = Bounds::centered(None, size(px(940.0), px(660.0)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                // R1: borderless, transparente, PopUp
                window_decorations: Some(WindowDecorations::Client),
                window_background: WindowBackgroundAppearance::Transparent,
                kind: WindowKind::PopUp,
                focus: true,
                show: true,
                is_resizable: true,
                app_id: Some("exilepanel-gpui-spike".into()),
                ..Default::default()
            },
            |_, cx| cx.new(|_| SpikeApp::new()),
        )
        .unwrap();

        cx.activate(true);
    });
}
