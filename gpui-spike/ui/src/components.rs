//! Reusable UI component library for ExilePanel (component-based design system).
//! Each component takes `&Theme` and returns `impl IntoElement`.
//! Single source of styling tokens and zero duplicated markup across screens.

use gpui::{
    div, prelude::*, px, AnyElement, Div, Hsla, IntoElement, ParentElement, SharedString, Styled,
};

use crate::theme::{Theme, FONT};

// ============================================================================
// Primitives
// ============================================================================

/// Moldura de painel estilo jogo (ouro escuro / translúcido).
pub fn panel(theme: &Theme, content: impl IntoElement) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .bg(theme.panel_bg)
        .border_2()
        .border_color(theme.line_2)
        .rounded_md()
        .p_3()
        .font_family(FONT)
        .shadow_lg()
        .child(content)
}

/// Content container with panel aesthetics and custom flex layout.
pub fn panel_container(theme: &Theme) -> Div {
    div()
        .flex()
        .flex_col()
        .bg(theme.panel_bg)
        .border_2()
        .border_color(theme.line_2)
        .rounded_md()
        .p_3()
        .font_family(FONT)
}

/// Botão com visual PoE (moldura de jogo, hover e estado selecionado).
pub fn button(
    theme: &Theme,
    label: impl Into<SharedString>,
    selected: bool,
) -> impl IntoElement {
    let bg_color = if selected {
        theme.bg_3
    } else {
        theme.bg_1
    };
    let border_color = if selected {
        theme.focus
    } else {
        theme.line_1
    };
    let text_color = if selected {
        theme.focus
    } else {
        theme.fg_0
    };

    div()
        .flex()
        .items_center()
        .justify_center()
        .px_3()
        .py_1()
        .rounded_sm()
        .border_1()
        .border_color(border_color)
        .bg(bg_color)
        .text_color(text_color)
        .font_family(FONT)
        .text_size(px(13.0))
        .cursor_pointer()
        .hover(|s| s.bg(theme.surface_hover).border_color(theme.line_2))
        .child(label.into())
}

/// Botão compacto com ícone ou glifo centralizado.
pub fn icon_button(
    theme: &Theme,
    icon: impl Into<SharedString>,
) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .justify_center()
        .w(px(26.0))
        .h(px(26.0))
        .rounded_sm()
        .border_1()
        .border_color(theme.line_1)
        .bg(theme.bg_1)
        .text_color(theme.ramp_1)
        .font_family(FONT)
        .text_size(px(13.0))
        .cursor_pointer()
        .hover(|s| s.bg(theme.surface_hover).border_color(theme.line_2).text_color(theme.fg_0))
        .child(icon.into())
}

/// Checkbox estilo PoE com caixa dourada e visto.
pub fn checkbox(
    theme: &Theme,
    checked: bool,
    label: Option<impl Into<SharedString>>,
) -> impl IntoElement {
    let box_bg = if checked { theme.bg_3 } else { theme.bg_0 };
    let border_color = if checked { theme.focus } else { theme.line_1 };

    let check_box = div()
        .flex()
        .items_center()
        .justify_center()
        .w(px(15.0))
        .h(px(15.0))
        .rounded_xs()
        .border_1()
        .border_color(border_color)
        .bg(box_bg)
        .child(if checked {
            div()
                .text_color(theme.focus)
                .text_size(px(11.0))
                .child("✓")
        } else {
            div()
        });

    let mut row = div().flex().items_center().gap_2().cursor_pointer().child(check_box);
    if let Some(lbl) = label {
        row = row.child(
            div()
                .font_family(FONT)
                .text_size(px(13.0))
                .text_color(if checked { theme.fg_0 } else { theme.ramp_2 })
                .child(lbl.into()),
        );
    }
    row
}

/// Botão de alternância / seletor segmentado (ex: MIN / MAX).
pub fn mode_button(
    theme: &Theme,
    options: &[&str],
    selected_idx: usize,
) -> impl IntoElement {
    let mut segment = div()
        .flex()
        .items_center()
        .rounded_xs()
        .border_1()
        .border_color(theme.line_1)
        .bg(theme.bg_0);

    for (idx, opt) in options.iter().enumerate() {
        let is_selected = idx == selected_idx;
        let opt_bg = if is_selected { theme.bg_3 } else { theme.bg_0 };
        let opt_fg = if is_selected { theme.focus } else { theme.ramp_3 };

        segment = segment.child(
            div()
                .px_2()
                .py_0p5()
                .bg(opt_bg)
                .text_color(opt_fg)
                .font_family(FONT)
                .text_size(px(10.0))
                .cursor_pointer()
                .hover(|s| s.text_color(theme.fg_0))
                .child(opt.to_string()),
        );
    }

    segment
}

/// Badge / Chip informativo (ex: "CORRUPTED", "HUNTER", "T1", "S2").
pub fn badge(
    theme: &Theme,
    text: impl Into<SharedString>,
    color: Option<Hsla>,
) -> impl IntoElement {
    let c = color.unwrap_or(theme.ramp_2);
    div()
        .flex()
        .items_center()
        .px_1p5()
        .py_0p5()
        .rounded_xs()
        .border_1()
        .border_color(theme.line_1)
        .bg(theme.bg_2)
        .text_color(c)
        .font_family(FONT)
        .text_size(px(10.0))
        .child(text.into())
}

/// Linha de abas horizontais com destaque na ativa.
pub fn tabs(theme: &Theme, items: &[&str], active_idx: usize) -> impl IntoElement {
    let mut row = div()
        .flex()
        .items_center()
        .gap_1()
        .border_b_1()
        .border_color(theme.line_1)
        .w_full();

    for (idx, tab_name) in items.iter().enumerate() {
        let is_active = idx == active_idx;
        let border_bottom = if is_active { theme.focus } else { theme.line_0 };
        let text_color = if is_active { theme.fg_0 } else { theme.ramp_2 };

        row = row.child(
            div()
                .px_3()
                .py_1p5()
                .border_b_2()
                .border_color(border_bottom)
                .text_color(text_color)
                .font_family(FONT)
                .text_size(px(13.0))
                .cursor_pointer()
                .hover(|s| s.text_color(theme.fg_0))
                .child(tab_name.to_string()),
        );
    }

    row
}

/// Bloco colapsável com cabeçalho ("▼" / "▶"), contagem e conteúdo.
pub fn collapsible(
    theme: &Theme,
    title: impl Into<SharedString>,
    is_open: bool,
    count: Option<usize>,
    content: impl IntoElement,
) -> impl IntoElement {
    let arrow = if is_open { "▼" } else { "▶" };

    let mut header_right = div().flex().items_center().gap_2();
    if let Some(cnt) = count {
        header_right = header_right.child(badge(theme, format!("{cnt}"), Some(theme.ramp_2)));
    }

    let header = div()
        .flex()
        .items_center()
        .justify_between()
        .px_2()
        .py_1()
        .bg(theme.bg_2)
        .border_1()
        .border_color(theme.line_1)
        .rounded_xs()
        .cursor_pointer()
        .hover(|s| s.bg(theme.surface_hover))
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(div().text_color(theme.ramp_2).text_size(px(10.0)).child(arrow))
                .child(
                    div()
                        .font_family(FONT)
                        .text_size(px(12.0))
                        .text_color(theme.fg_0)
                        .child(title.into()),
                ),
        )
        .child(header_right);

    let mut container = div().flex().flex_col().gap_1().child(header);
    if is_open {
        container = container.child(
            div()
                .flex()
                .flex_col()
                .pl_3()
                .pt_1()
                .border_l_1()
                .border_color(theme.line_0)
                .child(content),
        );
    }
    container
}

/// Tabela reutilizável com cabeçalhos dourados e linhas alternadas.
pub fn table(
    theme: &Theme,
    headers: &[&str],
    rows: Vec<Vec<AnyElement>>,
) -> impl IntoElement {
    let mut header_row = div()
        .flex()
        .items_center()
        .bg(theme.bg_2)
        .border_b_1()
        .border_color(theme.line_2)
        .py_1()
        .px_2();

    for h in headers {
        header_row = header_row.child(
            div()
                .flex_1()
                .font_family(FONT)
                .text_size(px(11.0))
                .text_color(theme.ramp_2)
                .child(h.to_string()),
        );
    }

    let mut table_container = div()
        .flex()
        .flex_col()
        .border_1()
        .border_color(theme.line_1)
        .rounded_xs()
        .child(header_row);

    for (i, row_cells) in rows.into_iter().enumerate() {
        let row_bg = if i % 2 == 0 { theme.bg_0 } else { theme.bg_1 };
        let mut r = div()
            .flex()
            .items_center()
            .bg(row_bg)
            .border_b_1()
            .border_color(theme.line_0)
            .py_1()
            .px_2()
            .hover(|s| s.bg(theme.surface_hover));

        for cell in row_cells {
            r = r.child(div().flex_1().child(cell));
        }

        table_container = table_container.child(r);
    }

    table_container
}

/// Tooltip visual estilo PoE com moldura de jogo.
pub fn tooltip(theme: &Theme, text: impl Into<SharedString>) -> impl IntoElement {
    div()
        .bg(theme.surface_elevated)
        .border_1()
        .border_color(theme.line_2)
        .rounded_xs()
        .px_2()
        .py_1()
        .text_size(px(11.0))
        .text_color(theme.fg_0)
        .font_family(FONT)
        .shadow_md()
        .child(text.into())
}

pub fn tooltip_box(theme: &Theme, text: impl Into<SharedString>) -> impl IntoElement {
    tooltip(theme, text)
}

/// Campo de texto / input estilo PoE com fundo escuro.
pub fn text_input(
    theme: &Theme,
    placeholder: impl Into<SharedString>,
    value: impl Into<SharedString>,
) -> impl IntoElement {
    let val_str = value.into();
    let is_empty = val_str.is_empty();

    div()
        .flex()
        .items_center()
        .px_2()
        .py_1()
        .rounded_xs()
        .border_1()
        .border_color(theme.line_1)
        .bg(theme.surface_input)
        .font_family(FONT)
        .text_size(px(13.0))
        .child(if is_empty {
            div().text_color(theme.ramp_3).child(placeholder.into())
        } else {
            div().text_color(theme.fg_0).child(val_str)
        })
}

/// Dropdown selector visual estilo PoE ("Opção ▼").
pub fn dropdown(
    theme: &Theme,
    selected: impl Into<SharedString>,
    label: Option<impl Into<SharedString>>,
) -> impl IntoElement {
    let mut btn = div()
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .px_2()
        .py_1()
        .rounded_xs()
        .border_1()
        .border_color(theme.line_1)
        .bg(theme.surface_input)
        .font_family(FONT)
        .text_size(px(12.0))
        .cursor_pointer()
        .hover(|s| s.border_color(theme.line_2));

    let mut left = div().flex().items_center().gap_1();
    if let Some(lbl) = label {
        left = left.child(
            div()
                .text_color(theme.ramp_2)
                .child(format!("{}: ", lbl.into())),
        );
    }
    left = left.child(div().text_color(theme.fg_0).child(selected.into()));

    btn = btn
        .child(left)
        .child(div().text_color(theme.ramp_2).text_size(px(10.0)).child("▼"));

    btn
}

/// Spinner / Indicador de carregamento discreto.
pub fn spinner(theme: &Theme, label: Option<&str>) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .gap_2()
        .child(
            div()
                .text_color(theme.focus)
                .font_family(FONT)
                .text_size(px(12.0))
                .child("⟳"),
        )
        .child(
            div()
                .font_family(FONT)
                .text_size(px(11.0))
                .text_color(theme.ramp_2)
                .child(label.unwrap_or(crate::i18n::t("Loading...")).to_string()),
        )
}

// ============================================================================
// PoE Domain Components
// ============================================================================

/// Cabeçalho de item: nome com cor por raridade + tipo de base + classe do item.
pub fn item_header(
    theme: &Theme,
    name: impl Into<SharedString>,
    base_type: impl Into<SharedString>,
    item_class: Option<impl Into<SharedString>>,
    rarity: &str,
) -> impl IntoElement {
    let name_color = theme.rarity(rarity);

    let mut subtitle = div().flex().items_center().gap_1();
    subtitle = subtitle.child(
        div()
            .text_color(theme.ramp_1)
            .text_size(px(12.0))
            .child(base_type.into()),
    );

    if let Some(cls) = item_class {
        subtitle = subtitle
            .child(div().text_color(theme.ramp_3).text_size(px(11.0)).child("·"))
            .child(
                div()
                    .text_color(theme.ramp_2)
                    .text_size(px(11.0))
                    .child(cls.into()),
            );
    }

    div()
        .flex()
        .flex_col()
        .items_center()
        .py_2()
        .border_b_1()
        .border_color(theme.line_2)
        .w_full()
        .child(
            div()
                .text_color(name_color)
                .font_family(FONT)
                .text_size(px(16.0))
                .child(name.into()),
        )
        .child(subtitle)
}

/// Requirements numa linha só (pedido explícito do user):
/// "Requirements: Level 55 · Str 40 · Dex 40".
pub fn requirements_line(theme: &Theme, reqs: &[(&str, &str)]) -> impl IntoElement {
    let mut row = div()
        .flex()
        .items_center()
        .gap_1()
        .px_2()
        .py_1()
        .font_family(FONT)
        .text_size(px(12.0))
        .text_color(theme.ramp_2)
        .child(div().child("Requirements:"));

    for (idx, (k, v)) in reqs.iter().enumerate() {
        if idx > 0 {
            row = row.child(div().text_color(theme.ramp_3).child("·"));
        }
        row = row.child(
            div()
                .flex()
                .gap_1()
                .child(div().child(k.to_string()))
                .child(div().text_color(theme.fg_0).child(v.to_string())),
        );
    }

    row
}

/// Cores de socket do PoE.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SocketColor {
    Red,
    Green,
    Blue,
    White,
    Abyss,
}

impl SocketColor {
    pub fn hsla(&self, theme: &Theme) -> Hsla {
        match self {
            SocketColor::Red => theme.c_life,
            SocketColor::Green => theme.ok,
            SocketColor::Blue => theme.c_mana,
            SocketColor::White => theme.c_normal,
            SocketColor::Abyss => theme.c_chaos,
        }
    }

    pub fn letter(&self) -> &'static str {
        match self {
            SocketColor::Red => "R",
            SocketColor::Green => "G",
            SocketColor::Blue => "B",
            SocketColor::White => "W",
            SocketColor::Abyss => "A",
        }
    }
}

/// Visualizador de sockets com ligações (W-B-R links).
pub fn socket_display(theme: &Theme, link_groups: &[&[SocketColor]]) -> impl IntoElement {
    let mut row = div().flex().items_center().gap_2().px_2().py_1();

    for (group_idx, group) in link_groups.iter().enumerate() {
        if group_idx > 0 {
            row = row.child(
                div()
                    .text_color(theme.ramp_3)
                    .font_family(FONT)
                    .text_size(px(11.0))
                    .child(" "),
            );
        }

        let mut group_el = div().flex().items_center().gap_0p5();
        for (i, sock) in group.iter().enumerate() {
            if i > 0 {
                group_el = group_el.child(
                    div()
                        .text_color(theme.line_2)
                        .font_family(FONT)
                        .text_size(px(11.0))
                        .child("-"),
                );
            }
            group_el = group_el.child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(px(16.0))
                    .h(px(16.0))
                    .rounded_full()
                    .border_1()
                    .border_color(theme.line_2)
                    .bg(theme.bg_0)
                    .text_color(sock.hsla(theme))
                    .font_family(FONT)
                    .text_size(px(10.0))
                    .child(sock.letter()),
            );
        }
        row = row.child(group_el);
    }

    row
}

/// Chip de ganho/perda (+15 em verde / -8 em vermelho) vs equipado.
pub fn delta_chip(theme: &Theme, delta: i32, unit: Option<&str>) -> impl IntoElement {
    let is_pos = delta > 0;
    let color = if is_pos { theme.ok } else { theme.bad };
    let sign = if is_pos { "+" } else { "" };
    let u = unit.unwrap_or("");

    div()
        .flex()
        .items_center()
        .px_1p5()
        .py_0p5()
        .rounded_xs()
        .border_1()
        .border_color(color)
        .bg(theme.bg_0)
        .text_color(color)
        .font_family(FONT)
        .text_size(px(11.0))
        .child(format!("{sign}{delta}{u}"))
}

/// Linha de stat com checkbox + texto + valor + DELTA INLINE vs equipado + MIN/MAX.
pub fn stat_row(
    theme: &Theme,
    checked: bool,
    text: impl Into<SharedString>,
    value: impl Into<SharedString>,
    delta: Option<i32>,
    tier: Option<&str>,
    mode: Option<&str>,
) -> impl IntoElement {
    let mut left = div().flex().items_center().gap_2();

    // Checkbox opcional de filtro
    left = left.child(checkbox(theme, checked, None::<SharedString>));

    // Badge de tier (ex: P1, S2)
    if let Some(t) = tier {
        let is_prefix = t.starts_with('P');
        let color = if is_prefix { theme.c_cold } else { theme.warn };
        left = left.child(badge(theme, t.to_string(), Some(color)));
    }

    left = left.child(
        div()
            .font_family(FONT)
            .text_size(px(13.0))
            .text_color(if checked { theme.fg_0 } else { theme.ramp_2 })
            .child(text.into()),
    );

    let mut right = div().flex().items_center().gap_2();

    // Valor cru
    right = right.child(
        div()
            .font_family(FONT)
            .text_size(px(13.0))
            .text_color(theme.fg_0)
            .child(value.into()),
    );

    // Delta INLINE vs equipado (verde / vermelho)
    if let Some(d) = delta {
        right = right.child(delta_chip(theme, d, None));
    }

    // Toggle MIN/MAX
    if let Some(m) = mode {
        right = right.child(badge(theme, m.to_string(), Some(theme.ramp_3)));
    }

    div()
        .flex()
        .justify_between()
        .items_center()
        .px_2()
        .py_1()
        .rounded_xs()
        .hover(|s| s.bg(theme.surface_hover))
        .child(left)
        .child(right)
}

/// Quantia de moeda com cor de currency (ex: "45.5 x Divine Orb").
pub fn currency_amount(
    theme: &Theme,
    amount: f64,
    currency_name: &str,
) -> impl IntoElement {
    let formatted = if (amount.fract() - 0.0).abs() < f64::EPSILON {
        format!("{amount:.0}")
    } else {
        format!("{amount:.1}")
    };

    div()
        .flex()
        .items_center()
        .gap_1()
        .font_family(FONT)
        .child(
            div()
                .text_color(theme.c_currency)
                .text_size(px(14.0))
                .child(formatted),
        )
        .child(
            div()
                .text_color(theme.ramp_2)
                .text_size(px(12.0))
                .child(format!("x {currency_name}")),
        )
}

/// Linha de resultado de pesquisa no trade (preço / iLvl / qualidade / conta / data).
pub fn price_row(
    theme: &Theme,
    currency_elem: impl IntoElement,
    ilvl: u32,
    quality: Option<u32>,
    account: &str,
    time_ago: &str,
) -> impl IntoElement {
    let mut details = div().flex().items_center().gap_2().text_size(px(11.0));

    details = details.child(
        div()
            .text_color(theme.ramp_2)
            .font_family(FONT)
            .child(format!("iLvl {ilvl}")),
    );

    if let Some(q) = quality {
        details = details.child(
            div()
                .text_color(theme.c_gem)
                .font_family(FONT)
                .child(format!("Q{q}%")),
        );
    }

    if !account.is_empty() {
        details = details.child(
            div()
                .text_color(theme.ramp_3)
                .font_family(FONT)
                .child(account.to_string()),
        );
    }

    details = details.child(
        div()
            .text_color(theme.ramp_3)
            .font_family(FONT)
            .child(time_ago.to_string()),
    );

    div()
        .flex()
        .items_center()
        .justify_between()
        .px_2()
        .py_1p5()
        .border_b_1()
        .border_color(theme.line_0)
        .bg(theme.bg_1)
        .hover(|s| s.bg(theme.surface_hover))
        .child(currency_elem)
        .child(details)
}

/// ItemCard completo montando cabeçalho, requisitos, sockets e listas de mods.
pub fn item_card(
    theme: &Theme,
    header: impl IntoElement,
    requirements: Option<impl IntoElement>,
    sockets: Option<impl IntoElement>,
    implicits: Vec<impl IntoElement>,
    explicits: Vec<impl IntoElement>,
    footer: Option<impl IntoElement>,
) -> impl IntoElement {
    let mut card = div()
        .flex()
        .flex_col()
        .w(px(380.0))
        .bg(theme.panel_bg)
        .border_2()
        .border_color(theme.line_2)
        .rounded_md()
        .shadow_lg()
        .font_family(FONT)
        .child(header);

    if let Some(reqs) = requirements {
        card = card.child(reqs);
    }

    if let Some(socks) = sockets {
        card = card.child(socks);
    }

    if !implicits.is_empty() {
        let mut imp_sec = div()
            .flex()
            .flex_col()
            .py_1()
            .border_b_1()
            .border_color(theme.line_1);
        for m in implicits {
            imp_sec = imp_sec.child(m);
        }
        card = card.child(imp_sec);
    }

    if !explicits.is_empty() {
        let mut exp_sec = div().flex().flex_col().py_1();
        for m in explicits {
            exp_sec = exp_sec.child(m);
        }
        card = card.child(exp_sec);
    }

    if let Some(f) = footer {
        card = card
            .child(div().border_t_1().border_color(theme.line_2).w_full())
            .child(f);
    }

    card
}

/// Gem tooltip completo no estilo do jogo.
pub fn gem_tooltip(
    theme: &Theme,
    name: &str,
    tags: &[&str],
    level: u32,
    quality: u32,
    description: &str,
    stats: &[&str],
) -> impl IntoElement {
    let mut tag_row = div().flex().items_center().gap_1().py_1();
    for t in tags {
        tag_row = tag_row.child(badge(theme, t.to_string(), Some(theme.ramp_2)));
    }

    let reqs = requirements_line(
        theme,
        &[("Level", &level.to_string()), ("Quality", &format!("{quality}%"))],
    );

    let mut stat_sec = div()
        .flex()
        .flex_col()
        .py_1()
        .border_t_1()
        .border_color(theme.line_1);

    for s in stats {
        stat_sec = stat_sec.child(
            div()
                .px_2()
                .py_0p5()
                .text_color(theme.c_magic)
                .font_family(FONT)
                .text_size(px(12.0))
                .child(s.to_string()),
        );
    }

    div()
        .flex()
        .flex_col()
        .w(px(340.0))
        .bg(theme.panel_bg)
        .border_2()
        .border_color(theme.line_2)
        .rounded_md()
        .p_2()
        .font_family(FONT)
        .child(
            div()
                .flex()
                .justify_center()
                .text_color(theme.c_gem)
                .font_family(FONT)
                .text_size(px(15.0))
                .child(name.to_string()),
        )
        .child(tag_row)
        .child(reqs)
        .child(
            div()
                .px_2()
                .py_1()
                .text_color(theme.ramp_1)
                .text_size(px(11.0))
                .child(description.to_string()),
        )
        .child(stat_sec)
}

/// Barra lateral de navegação com ícone/label e indicação de página ativa.
pub fn sidebar_nav(
    theme: &Theme,
    items: &[(&str, &str)],
    active_idx: usize,
) -> impl IntoElement {
    let mut col = div()
        .flex()
        .flex_col()
        .gap_1()
        .w(px(180.0))
        .bg(theme.bg_0)
        .border_r_1()
        .border_color(theme.line_1)
        .p_2();

    col = col.child(
        div()
            .flex()
            .items_center()
            .gap_2()
            .px_2()
            .py_2()
            .mb_2()
            .border_b_1()
            .border_color(theme.line_2)
            .child(
                div()
                    .text_color(theme.c_rare)
                    .font_family(FONT)
                    .text_size(px(15.0))
                    .child("EXILEPANEL"),
            ),
    );

    for (idx, (icon, label)) in items.iter().enumerate() {
        let is_active = idx == active_idx;
        let bg_color = if is_active { theme.bg_2 } else { theme.bg_0 };
        let border_color = if is_active { theme.focus } else { theme.line_0 };
        let text_color = if is_active { theme.fg_0 } else { theme.ramp_2 };

        col = col.child(
            div()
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
                .hover(|s| s.bg(theme.surface_hover).text_color(theme.fg_0))
                .child(div().w(px(16.0)).child(icon.to_string()))
                .child(div().child(label.to_string())),
        );
    }

    col
}
