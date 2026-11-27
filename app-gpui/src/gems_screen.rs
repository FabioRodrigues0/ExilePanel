//! Ecrã Gems — master-detail (como se queria em Tauri, mas sem trocar de ecrã):
//! à ESQUERDA a pilha vertical de skills (socket groups, estilo jogo), à DIREITA
//! o detalhe de dano da skill selecionada. Lê do read-model
//! (`core::build_view::gems`) + do cálculo ativo (`CalcLoad`). Editar
//! nível/qualidade (steppers) muta o rascunho e recalcula — o detalhe acompanha.
use crate::{CalcLoad, ExileApp};
use core::build_view::GemGroup;
use core::calc::{skills::SkillOut, CalcResult};
use gpui::{div, img, prelude::*, px, AnyElement, Context, SharedString};
use std::collections::HashMap;
use ui::theme::Theme;
use ui::FONT;

fn load_groups(active: &Option<String>) -> Vec<GemGroup> {
    let Some(name) = active else {
        return Vec::new();
    };
    let Some(conn) = core::db::open_file(crate::auth::user_db_path()).ok() else {
        return Vec::new();
    };
    core::build_view::gems(&conn, &crate::auth::game(), name).unwrap_or_default()
}

/// Mapa nome-da-gem → URL do ícone, do snapshot (character_skills não guarda
/// ícone; vem do import, como no Tauri).
fn load_gem_icons(active: &Option<String>) -> HashMap<String, String> {
    let Some(name) = active else {
        return HashMap::new();
    };
    let Some(conn) = core::db::open_file(crate::auth::user_db_path()).ok() else {
        return HashMap::new();
    };
    core::account::character::load_character(&conn, &crate::auth::game(), name)
        .ok()
        .flatten()
        .map(|s| crate::icons::gem_icons(&s.data))
        .unwrap_or_default()
}

#[allow(dead_code)]
fn strip_support(name: &str) -> String {
    name.replace("Support", "")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Tooltip de gem — réplica da caixa do jogo/Tauri: cabeçalho a gradiente,
/// tags, nível/qualidade, custo/cooldown/crítico, requisito, e as linhas de
/// stat azuis/coloridas por tipo de dano. Dados lidos da BD de game-data uma vez
/// (em `load`, quando o hover abre), sem cálculo em runtime.
pub(crate) struct GemTip {
    name: String,
    level: i64,
    quality: i64,
    support: bool,
    corrupted: bool,
    tags: String,
    req_level: Option<i64>,
    req: [i64; 3], // str, dex, int
    description: Option<String>,
    props: Vec<[String; 2]>,
    lines: Vec<String>,
}

impl GemTip {
    fn load(game: String, name: String, level: i64, quality: i64, support: bool, corrupted: bool) -> Self {
        let mut g = GemTip {
            name,
            level,
            quality,
            support,
            corrupted,
            tags: String::new(),
            req_level: None,
            req: [0; 3],
            description: None,
            props: Vec::new(),
            lines: Vec::new(),
        };
        if let Ok(db) = core::db::open_file(crate::auth::game_db_path()) {
            let tip = core::calc::gem_tip_for(&db, &game, &g.name, g.level.max(1));
            g.tags = tip.tags;
            g.req_level = tip.req_level;
            g.req = [tip.req_str, tip.req_dex, tip.req_int];
            g.description = tip.description;
            g.props = tip.props;
            g.lines = tip.lines;
        }
        g
    }
}

/// Mistura uma cor RGB em direção ao preto por `f` (0=preto, 1=cor).
fn mix(c: u32, f: f32) -> u32 {
    let ch = |sh: u32| (((c >> sh) & 0xff) as f32 * f).round().clamp(0.0, 255.0) as u32;
    (ch(16) << 16) | (ch(8) << 8) | ch(0)
}

/// Cor da linha de stat por tipo de dano (cosmético, espelha `dmgClassOf` do
/// Tauri); sem tipo = azul dos mods.
fn line_color(text: &str) -> u32 {
    let s = text.to_ascii_lowercase();
    let has = |ks: &[&str]| ks.iter().any(|k| s.contains(k));
    if has(&["chaos", "poison"]) {
        0xd02090
    } else if has(&["fire", "ignite", "burn"]) {
        0xd35f4a
    } else if has(&["cold", "freeze", "chill"]) {
        0x5b9bd5
    } else if has(&["lightning", "shock"]) {
        0xe6c84a
    } else if has(&["physical", "bleed"]) {
        0xcfc6b8
    } else {
        0x8888ff
    }
}

impl gpui::Render for GemTip {
    fn render(&mut self, _w: &mut gpui::Window, _cx: &mut Context<Self>) -> impl IntoElement {
        use gpui::{linear_color_stop, linear_gradient, rgb};
        let gem = 0x1ba29bu32; // verde-água das gems
        let title = rgb(gem);
        let prop = rgb(0x7f7f7fu32);
        let white = rgb(0xffffffu32);
        let sep = |rc: u32| div().h(px(1.0)).w(px(220.0)).my_1().bg(rgb(mix(rc, 0.55)));

        // ── Cabeçalho a gradiente ──────────────────────────────────────────
        let header = div()
            .w_full()
            .px_3()
            .py_1p5()
            .bg(linear_gradient(
                180.0,
                linear_color_stop(rgb(mix(gem, 0.4)), 0.0),
                linear_color_stop(rgb(mix(gem, 0.12)), 1.0),
            ))
            .border_b_1()
            .border_color(rgb(mix(gem, 0.55)))
            .text_color(title)
            .text_center()
            .text_size(px(14.0))
            .child(SharedString::from(self.name.clone()))
            .when(self.corrupted, |d| {
                // Marca de corrompida (vermelho jogo) no cabeçalho do hover.
                d.child(
                    div()
                        .text_size(px(11.0))
                        .text_color(rgb(0xd20000u32))
                        .child("Corrompida"),
                )
            });

        // ── Corpo ──────────────────────────────────────────────────────────
        let mut body = div()
            .flex()
            .flex_col()
            .items_center()
            .w_full()
            .gap_0p5()
            .px_3()
            .py_2()
            .text_center();

        // Tags ("Chaos, Support") — senão o papel (Skill/Suporte).
        let tags = if self.tags.is_empty() {
            if self.support { "Suporte".to_string() } else { "Skill".to_string() }
        } else {
            self.tags.clone()
        };
        body = body.child(div().text_color(title).text_size(px(11.5)).child(SharedString::from(tags)));

        // Nível / qualidade.
        body = body.child(
            div()
                .flex()
                .gap_1()
                .text_size(px(12.0))
                .text_color(prop)
                .child("Nível:")
                .child(div().text_color(white).child(SharedString::from(self.level.to_string()))),
        );
        if self.quality > 0 {
            body = body.child(
                div()
                    .flex()
                    .gap_1()
                    .text_size(px(12.0))
                    .text_color(prop)
                    .child("Qualidade:")
                    .child(div().text_color(white).child(SharedString::from(format!("+{}%", self.quality)))),
            );
        }
        // Propriedades da BD (Custo / Multiplicador / Cooldown / Crítico / …).
        for [k, v] in &self.props {
            body = body.child(
                div()
                    .flex()
                    .gap_1()
                    .text_size(px(12.0))
                    .text_color(prop)
                    .child(SharedString::from(format!("{k}:")))
                    .child(div().text_color(white).child(SharedString::from(v.clone()))),
            );
        }
        // Requisitos: "Requer Nível X, 100 Str, …".
        let mut req_parts: Vec<String> = Vec::new();
        if let Some(rl) = self.req_level {
            req_parts.push(format!("Nível {rl}"));
        }
        for (v, lbl) in self.req.iter().zip(["Str", "Dex", "Int"]) {
            if *v > 0 {
                req_parts.push(format!("{v} {lbl}"));
            }
        }
        if !req_parts.is_empty() {
            body = body.child(
                div()
                    .text_size(px(12.0))
                    .text_color(prop)
                    .child(SharedString::from(format!("Requer {}", req_parts.join(", ")))),
            );
        }

        // Descrição da skill (teal itálico) — como no jogo.
        if let Some(d) = &self.description {
            body = body.child(sep(gem));
            body = body.child(
                div()
                    .w_full()
                    .text_size(px(12.0))
                    .italic()
                    .text_color(rgb(mix(gem, 0.85)))
                    .child(SharedString::from(d.clone())),
            );
        }

        // Linhas de stat (azuis/coloridas por dano).
        if !self.lines.is_empty() {
            body = body.child(sep(gem));
            for l in &self.lines {
                body = body.child(
                    div()
                        .w_full()
                        .text_size(px(12.5))
                        .text_color(rgb(line_color(l)))
                        .child(SharedString::from(l.clone())),
                );
            }
        }

        div()
            .flex()
            .flex_col()
            .w(px(340.0))
            .bg(rgb(0x0a0a0au32))
            .border_1()
            .border_color(rgb(mix(gem, 0.6)))
            .font_family(FONT)
            .child(header)
            .child(body)
    }
}

/// Envolve um elemento com o tooltip da gem. Precisa de `id` único (o tooltip
/// do gpui só existe em elementos stateful). `load` corre uma vez ao abrir o
/// hover (lê a BD de game-data).
fn with_gem_tip(
    id: String,
    el: AnyElement,
    game: String,
    name: String,
    level: i64,
    quality: i64,
    support: bool,
    corrupted: bool,
) -> AnyElement {
    div()
        .id(SharedString::from(id))
        .child(el)
        .tooltip(move |_w, app| {
            let (g, name) = (game.clone(), name.clone());
            app.new(|_| GemTip::load(g, name, level, quality, support, corrupted)).into()
        })
        .into_any_element()
}

/// Iniciais de um nome (até 2 letras) — placeholder do ícone.
fn mono(name: &str) -> String {
    name.split_whitespace()
        .filter_map(|w| w.chars().next())
        .take(2)
        .collect::<String>()
        .to_uppercase()
}

/// Ícone da gem: `img()` do ficheiro em cache (arte via snapshot/poe2db) ou um
/// quadrado com as iniciais enquanto não há arte.
fn gem_ico(th: &Theme, name: &str, url: Option<&str>, size: f32, border: gpui::Hsla) -> AnyElement {
    if let Some(path) = url
        .and_then(crate::icons::resolve)
        .and_then(|r| crate::icons::cached(&r))
    {
        return img(path)
            .w(px(size))
            .h(px(size))
            .rounded_sm()
            .into_any_element();
    }
    div()
        .flex()
        .items_center()
        .justify_center()
        .w(px(size))
        .h(px(size))
        .flex_shrink_0()
        .bg(th.bg_2)
        .border_1()
        .border_color(border)
        .rounded_sm()
        .text_color(th.ramp_2)
        .font_family(FONT)
        .text_size(px(size * 0.34))
        .child(SharedString::from(mono(name)))
        .into_any_element()
}

/// Formata um valor de stat (milhares com separador, decimais p/ pequenos).
fn fmt(v: f64) -> String {
    if v.abs() >= 1000.0 {
        let n = v.round() as i64;
        let s = n.abs().to_string();
        let mut out = String::new();
        for (i, c) in s.chars().enumerate() {
            if i > 0 && (s.len() - i) % 3 == 0 {
                out.push(' ');
            }
            out.push(c);
        }
        if n < 0 {
            format!("-{out}")
        } else {
            out
        }
    } else if (v.fract()).abs() < 1e-9 {
        format!("{}", v.round() as i64)
    } else {
        format!("{v:.2}")
    }
}

/// Botão [−]/[+] que edita nível/qualidade de uma gem e recalcula.
#[allow(clippy::too_many_arguments)]
fn stepper(
    cx: &mut Context<ExileApp>,
    th: &Theme,
    id: String,
    group: i64,
    pos: i64,
    is_level: bool,
    target: i64,
    label: &'static str,
) -> AnyElement {
    let game = crate::auth::game();
    div()
        .id(SharedString::from(id))
        .px_1p5()
        .bg(th.bg_2)
        .border_1()
        .border_color(th.line_1)
        .rounded_xs()
        .cursor_pointer()
        .hover(|s| s.bg(th.bg_hover))
        .text_color(th.fg_0)
        .font_family(FONT)
        .text_size(px(13.0))
        .child(label)
        .on_click(cx.listener(move |app, _, _, cx| {
            let game = game.clone();
            app.apply_edit(cx, move |c, ch| {
                if is_level {
                    core::build_edit::set_gem_level(c, &game, ch, group, pos, target)
                } else {
                    core::build_edit::set_gem_quality(c, &game, ch, group, pos, target)
                }
            });
        }))
        .into_any_element()
}

/// Skill "headline" de um grupo (a de maior DPS combinado) — a que mostramos.
fn headline<'a>(r: &'a CalcResult, group: i64) -> Option<&'a SkillOut> {
    let head = |s: &SkillOut| {
        for k in [
            "CombinedDPS",
            "EffectiveDPS",
            "DPS",
            "AverageDamage",
            "TotalDot",
        ] {
            if let Some(v) = s.stats.get(k) {
                return v.value;
            }
        }
        0.
    };
    r.skills
        .iter()
        .filter(|s| s.group == group)
        .max_by(|a, b| head(a).total_cmp(&head(b)))
}

/// Cor de um tipo de dano.
fn dmg_color(th: &Theme, dt: &str) -> gpui::Hsla {
    match dt {
        "Fire" => th.bad,
        "Cold" => th.c_magic,
        "Lightning" => th.c_rare,
        "Chaos" => th.c_unique,
        _ => th.fg_0, // Physical
    }
}

/// Linha stat: rótulo à esquerda, valor à direita (com cor opcional no valor).
fn row(th: &Theme, label: &str, value: String, color: gpui::Hsla, strong: bool) -> AnyElement {
    div()
        .flex()
        .justify_between()
        .items_baseline()
        .gap_3()
        .py_0p5()
        .child(
            div()
                .text_color(th.ramp_2)
                .font_family(FONT)
                .text_size(px(12.0))
                .child(SharedString::from(label.to_string())),
        )
        .child(
            div()
                .text_color(color)
                .font_family(FONT)
                .text_size(px(if strong { 13.0 } else { 12.0 }))
                .child(SharedString::from(value)),
        )
        .into_any_element()
}

/// Cabeçalho de secção (DAMAGE, AILMENTS…) — com divisória em cima p/ separar.
fn head(th: &Theme, title: &str) -> AnyElement {
    div()
        .mt_2()
        .pt_1()
        .pb_0p5()
        .border_t_1()
        .border_color(th.line_0)
        .text_color(th.ramp_3)
        .font_family(FONT)
        .text_size(px(10.0))
        .child(SharedString::from(title.to_uppercase()))
        .into_any_element()
}

/// Detalhe de dano da skill selecionada (card à direita) — secções como no jogo/
/// PoB (portado do calculator do Tauri).
fn skill_detail(th: &Theme, r: &CalcResult, group: i64) -> AnyElement {
    let Some(sk) = headline(r, group) else {
        return div()
            .p_3()
            .text_color(th.ramp_3)
            .font_family(FONT)
            .text_size(px(12.0))
            .child("Sem cálculo para esta skill.")
            .into_any_element();
    };
    let s = |k: &str| sk.stats.get(k).map(|x| x.value);
    let dps = th.c_rare;
    let plain = th.fg_0;

    let mut card = div()
        .flex()
        .flex_col()
        .p_3()
        .bg(th.bg_1)
        .border_1()
        .border_color(th.line_1)
        .rounded_sm();

    // Cabeçalho: nome + part.
    card = card.child(
        div()
            .flex()
            .items_baseline()
            .gap_2()
            .pb_1()
            .child(
                div()
                    .text_color(th.c_gem)
                    .font_family(FONT)
                    .text_size(px(17.0))
                    .child(SharedString::from(sk.name.clone())),
            )
            .child(
                div()
                    .text_color(th.ramp_3)
                    .font_family(FONT)
                    .text_size(px(11.0))
                    .child(SharedString::from(sk.part.clone().unwrap_or_default())),
            ),
    );
    // Linha meta: kind · nível · qualidade · slot.
    let meta = format!(
        "{} · nível {}{}{}",
        sk.kind,
        sk.level,
        if sk.quality > 0 {
            format!(" · {}% qual", sk.quality)
        } else {
            String::new()
        },
        sk.source
            .as_ref()
            .map(|x| format!(" · {x}"))
            .unwrap_or_default(),
    );
    card = card.child(
        div()
            .text_color(th.ramp_3)
            .font_family(FONT)
            .text_size(px(11.0))
            .pb_1()
            .child(SharedString::from(meta)),
    );

    // Secção helper: só adiciona se tiver linhas.
    let mut push_section = |card: gpui::Div, title: &str, rows: Vec<AnyElement>| -> gpui::Div {
        if rows.is_empty() {
            return card;
        }
        let mut c = card.child(head(th, title));
        for r in rows {
            c = c.child(r);
        }
        c
    };

    // DAMAGE.
    let mut dmg_rows: Vec<AnyElement> = Vec::new();
    for (k, lbl) in [
        ("DPS", "Dano por segundo (golpe)"),
        ("DPSWithHit", "DPS com chance de acerto"),
        ("AverageDamage", "Dano médio (com crit)"),
        ("EffectiveDPS", "DPS efetivo vs inimigo"),
        ("EffectiveAverageDamage", "Dano médio efetivo vs inimigo"),
        ("TotemDPS", "DPS total de totens"),
        ("AverageHit", "Dano médio por golpe"),
    ] {
        if let Some(v) = s(k) {
            dmg_rows.push(row(th, lbl, fmt(v), dps, true));
        }
    }
    for d in &sk.damage {
        let lbl = if d.damage_type == "Chaos" {
            "Dano de Chaos".to_string()
        } else {
            format!("Dano {}", d.damage_type.to_lowercase())
        };
        dmg_rows.push(row(
            th,
            &lbl,
            format!("{}–{}", fmt(d.min), fmt(d.max)),
            dmg_color(th, &d.damage_type),
            false,
        ));
    }
    for (k, lbl) in [
        ("DoubleDamageChance", "Chance de dano duplo"),
        ("TripleDamageChance", "Chance de dano triplo"),
    ] {
        if let Some(v) = s(k) {
            dmg_rows.push(row(th, lbl, format!("{}%", fmt(v)), plain, false));
        }
    }
    if let Some(v) = s("ProjectileCount") {
        dmg_rows.push(row(th, "Projéteis", fmt(v), plain, false));
    }
    card = push_section(card, "Damage", dmg_rows);

    // AILMENTS & DOT.
    let mut ail: Vec<AnyElement> = Vec::new();
    for (k, l, c) in [
        ("Bleed", "Bleed", "Physical"),
        ("Poison", "Poison", "Chaos"),
        ("Ignite", "Ignite", "Fire"),
    ] {
        if let Some(v) = s(&format!("{k}DPS")).filter(|v| *v >= 0.1) {
            ail.push(row(
                th,
                &format!("{l} (DPS)"),
                fmt(v),
                dmg_color(th, c),
                false,
            ));
            if let Some(ch) = s(&format!("{k}Chance")) {
                ail.push(row(
                    th,
                    &format!("Chance de {} por golpe", l.to_lowercase()),
                    format!("{}%", fmt(ch)),
                    plain,
                    false,
                ));
            }
            if let Some(du) = s(&format!("{k}Duration")) {
                ail.push(row(
                    th,
                    &format!("Duração de {}", l.to_lowercase()),
                    format!("{}s", fmt(du)),
                    plain,
                    false,
                ));
            }
        }
    }
    for dt in ["Physical", "Fire", "Cold", "Lightning", "Chaos"] {
        if let Some(v) = s(&format!("{dt}Dot")) {
            ail.push(row(
                th,
                &format!("DoT {} (por seg)", dt.to_lowercase()),
                fmt(v),
                dmg_color(th, dt),
                false,
            ));
        }
    }
    if let Some(v) = s("TotalDot") {
        ail.push(row(th, "DoT total", fmt(v), dps, false));
    }
    if let Some(v) = s("CombinedDPS") {
        ail.push(row(
            th,
            "DPS combinado (golpes + ailments + DoT)",
            fmt(v),
            dps,
            true,
        ));
    }
    if let Some(v) = s("CombinedAvg") {
        ail.push(row(
            th,
            "Dano médio combinado (golpe + ailments)",
            fmt(v),
            dps,
            false,
        ));
    }
    card = push_section(card, "Ailments & DoT", ail);

    // USAGE.
    let mut usage: Vec<AnyElement> = Vec::new();
    if let Some(v) = s("Speed") {
        usage.push(row(
            th,
            if sk.kind == "attack" {
                "Ataques por segundo"
            } else {
                "Casts por segundo"
            },
            fmt(v),
            plain,
            false,
        ));
        if v > 0.0 {
            usage.push(row(th, "Tempo", format!("{}s", fmt(1.0 / v)), plain, false));
        }
    }
    for (k, lbl) in [
        ("Cooldown", "Cooldown"),
        ("Duration", "Duração"),
        ("DurationSecondary", "Duração secundária"),
    ] {
        if let Some(v) = s(k) {
            usage.push(row(th, lbl, format!("{}s", fmt(v)), plain, false));
        }
    }
    card = push_section(card, "Usage", usage);

    // CRITICAL.
    let mut crit: Vec<AnyElement> = Vec::new();
    if let Some(v) = s("CritChance") {
        crit.push(row(
            th,
            "Chance de crítico",
            format!("{}%", fmt(v)),
            plain,
            false,
        ));
    }
    if let Some(v) = s("CritMultiplier") {
        crit.push(row(
            th,
            "Multiplicador de crítico",
            format!("{}%", fmt(v)),
            plain,
            false,
        ));
    }
    card = push_section(card, "Critical", crit);

    // ACCURACY.
    let mut acc: Vec<AnyElement> = Vec::new();
    if let Some(v) = s("Accuracy") {
        acc.push(row(th, "Accuracy", fmt(v), plain, false));
    }
    if let Some(v) = s("HitChance") {
        acc.push(row(
            th,
            "Chance de acerto",
            format!("{}%", fmt(v)),
            plain,
            false,
        ));
    }
    card = push_section(card, "Accuracy", acc);

    // COST & RESERVATION.
    let mut cost: Vec<AnyElement> = Vec::new();
    let mut ck: Vec<&String> = sk.stats.keys().filter(|k| k.starts_with("Cost")).collect();
    ck.sort();
    for k in ck {
        if let Some(v) = s(k) {
            cost.push(row(
                th,
                &format!("Custo ({})", &k[4..]),
                fmt(v),
                plain,
                false,
            ));
        }
    }
    for (k, lbl, pct) in [
        ("ReservationMana", "Reserva de mana", false),
        ("ReservationManaPercent", "Reserva de mana", true),
        ("ReservationSpirit", "Reserva de Spirit", false),
        ("ReservationSpiritPercent", "Reserva de Spirit", true),
        ("ReservationLife", "Reserva de vida", false),
        ("ReservationLifePercent", "Reserva de vida", true),
    ] {
        if let Some(v) = s(k) {
            cost.push(row(
                th,
                lbl,
                if pct { format!("{}%", fmt(v)) } else { fmt(v) },
                plain,
                false,
            ));
        }
    }
    card = push_section(card, "Cost & reservation", cost);

    // Notas.
    for n in &sk.notes {
        card = card.child(
            div()
                .pt_1()
                .text_color(th.ramp_3)
                .font_family(FONT)
                .text_size(px(10.0))
                .child(SharedString::from(n.clone())),
        );
    }

    div()
        .id("gem-detail")
        .size_full()
        .overflow_y_scroll()
        .child(card)
        .into_any_element()
}

pub fn render(
    th: &Theme,
    game: &str,
    active: Option<String>,
    selected: Option<i64>,
    calc: &CalcLoad,
    cx: &mut Context<ExileApp>,
) -> AnyElement {
    let groups = load_groups(&active);

    // ── Coluna esquerda: pilha de skills ───────────────────────────────────
    let mut left = div()
        .id("gems-list")
        .flex()
        .flex_col()
        .gap_2()
        .p_3()
        .w(px(330.0))
        .flex_shrink_0()
        .h_full()
        .overflow_y_scroll()
        .border_r_1()
        .border_color(th.line_1)
        .font_family(FONT)
        .text_color(th.fg_0)
        .child(div().text_color(th.c_rare).font_family(FONT).text_size(px(20.0)).pb_1().child("Gems"))
        .child(crate::items_screen::set_bar(th, &crate::items_screen::load_sets(&active), cx));

    let gem_ico_map = load_gem_icons(&active);

    if active.is_none() {
        left = left.child(
            div()
                .text_color(th.ramp_3)
                .text_size(px(12.0))
                .child("Abre uma build no separador Builds."),
        );
    } else if groups.is_empty() {
        left = left.child(
            div()
                .text_color(th.ramp_3)
                .text_size(px(12.0))
                .child("Sem skills importadas."),
        );
    }

    for (i, g) in groups.iter().enumerate() {
        let Some(main) = g.main() else { continue };
        let (group, pos, lvl, qual) = (main.group, main.position, main.level, main.quality);
        let is_sel = selected == Some(group);
        // Supports (e skills ativas extra) → só ícone, hover p/ saber qual é.
        let supports: Vec<(String, bool, i64, i64, bool)> = g
            .gems
            .iter()
            .filter(|x| x.position != main.position)
            .map(|x| (x.name.clone(), x.support, x.level, x.quality, x.corrupted))
            .collect();

        // Linha 1: ícone da gem (só hover) + nome — SÓ o nome abre os detalhes.
        let line1 = div()
            .flex()
            .items_center()
            .gap_2()
            .child(with_gem_tip(
                format!("gt-main-{i}"),
                gem_ico(th, &main.name, gem_ico_map.get(&main.name).map(String::as_str), 30.0, th.c_gem),
                game.to_string(),
                main.name.clone(),
                lvl,
                qual,
                false,
                main.corrupted,
            ))
            .child(
                div()
                    .id(SharedString::from(format!("gem-name-{i}")))
                    .flex_1()
                    .cursor_pointer()
                    .hover(|s| s.text_color(th.c_rare))
                    .text_color(if is_sel { th.c_rare } else { th.fg_0 })
                    .font_family(FONT)
                    .text_size(px(15.0))
                    .when(main.corrupted, |d| d.text_color(th.bad))
                    .child(SharedString::from(main.name.clone()))
                    .on_click(cx.listener({
                        let name = active.clone();
                        move |app, _, _, cx| {
                            app.selected_skill = Some(group);
                            if !matches!(app.calc_load, CalcLoad::Done(_)) {
                                if let Some(n) = name.clone() {
                                    app.start_calc(n, cx);
                                }
                            }
                            cx.notify();
                        }
                    })),
            );

        // Linha 2: nível + qualidade (editáveis).
        let line2 = div()
            .flex()
            .items_center()
            .gap_1()
            .child(
                div()
                    .text_color(th.ramp_3)
                    .font_family(FONT)
                    .text_size(px(11.0))
                    .child("Nv"),
            )
            .child(stepper(
                cx,
                th,
                format!("gl-{i}-"),
                group,
                pos,
                true,
                (lvl - 1).max(1),
                "−",
            ))
            .child(
                div()
                    .min_w(px(20.0))
                    .text_color(th.fg_0)
                    .font_family(FONT)
                    .text_size(px(12.0))
                    .child(SharedString::from(lvl.to_string())),
            )
            .child(stepper(
                cx,
                th,
                format!("gl-{i}+"),
                group,
                pos,
                true,
                lvl + 1,
                "+",
            ))
            .child(div().w(px(10.0)))
            .child(
                div()
                    .text_color(th.ramp_3)
                    .font_family(FONT)
                    .text_size(px(11.0))
                    .child("Q"),
            )
            .child(stepper(
                cx,
                th,
                format!("gq-{i}-"),
                group,
                pos,
                false,
                (qual - 1).max(0),
                "−",
            ))
            .child(
                div()
                    .min_w(px(26.0))
                    .text_color(th.c_gem)
                    .font_family(FONT)
                    .text_size(px(12.0))
                    .child(SharedString::from(format!("{qual}%"))),
            )
            .child(stepper(
                cx,
                th,
                format!("gq-{i}+"),
                group,
                pos,
                false,
                (qual + 1).min(100),
                "+",
            ));

        let mut card = div()
            .id(SharedString::from(format!("gem-card-{i}")))
            .flex()
            .flex_col()
            .gap_1()
            .p_2()
            .bg(th.bg_1)
            .border_1()
            .border_color(if is_sel { th.focus } else { th.line_1 })
            .rounded_sm()
            .child(line1)
            .child(line2);

        // Linha 3: ícones dos supports (horizontais) — hover mostra qual é.
        if !supports.is_empty() {
            let mut strip = div().flex().flex_wrap().gap_1();
            for (j, (nm, is_support, slvl, squal, scorrupt)) in supports.into_iter().enumerate() {
                let url = gem_ico_map.get(&nm).map(String::as_str);
                // Borda vermelha no ícone do support se estiver corrompido.
                let bcol = if scorrupt {
                    th.bad
                } else if is_support {
                    th.line_0
                } else {
                    th.c_gem
                };
                let ico = gem_ico(th, &nm, url, 24.0, bcol);
                strip = strip.child(with_gem_tip(format!("gt-{i}-{j}"), ico, game.to_string(), nm, slvl, squal, is_support, scorrupt));
            }
            card = card.child(strip);
        }
        left = left.child(card);
    }

    // ── Coluna direita: detalhe da skill selecionada ───────────────────────
    let right_body: AnyElement = if active.is_none() {
        div().into_any_element()
    } else if let Some(group) = selected {
        match calc {
            CalcLoad::Done(r) => skill_detail(th, r, group),
            CalcLoad::Calculating(n) => div()
                .p_3()
                .text_color(th.ramp_3)
                .font_family(FONT)
                .text_size(px(12.0))
                .child(SharedString::from(format!("A calcular {n}…")))
                .into_any_element(),
            CalcLoad::Err(e) => div()
                .p_3()
                .text_color(th.bad)
                .font_family(FONT)
                .text_size(px(12.0))
                .child(SharedString::from(e.clone()))
                .into_any_element(),
            _ => div()
                .p_3()
                .text_color(th.ramp_3)
                .font_family(FONT)
                .text_size(px(12.0))
                .child("A preparar cálculo…")
                .into_any_element(),
        }
    } else {
        div()
            .p_3()
            .text_color(th.ramp_3)
            .font_family(FONT)
            .text_size(px(13.0))
            .child("Clica numa skill para ver o cálculo de dano.")
            .into_any_element()
    };

    let right = div().flex_1().h_full().p_1().child(right_body);

    div()
        .id("gems-screen")
        .flex()
        .size_full()
        .child(left)
        .child(right)
        .into_any_element()
}
