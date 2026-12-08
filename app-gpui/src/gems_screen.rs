//! Ecrã Gems — master-detail (como se queria em Tauri, mas sem trocar de ecrã):
//! à ESQUERDA a pilha vertical de skills (socket groups, estilo jogo), à DIREITA
//! o detalhe de dano da skill selecionada. Lê do read-model
//! (`core::build_view::gems`) + do cálculo ativo (`CalcLoad`). Editar
//! nível/qualidade (steppers) muta o rascunho e recalcula — o detalhe acompanha.
//!
//! Selecção UI: `(group_index, active_position)` — o read-model pode partir um
//! socket-group cru com N activas em N cards que partilham o mesmo `group_index`
//! real (edits / swap usam group+position da BD).
use crate::{CalcLoad, ExileApp, SupportCandMode, SupportCandState, SupportCandView};
use core::build_view::{GemGroup, GemView};
use core::calc::{skills::SkillOut, CalcResult};
use gpui::{div, img, prelude::*, px, AnyElement, Context, Entity, MouseButton, SharedString};
use std::collections::HashMap;
use std::sync::Arc;
use ui::theme::Theme;
use crate::overview_screen::breakdown_rows;
use ui::{stat_columns, stat_headline, stat_table, Select, TableRow, SelectEvent, SelectOption, StatColumn, StatLine, FONT};

pub(crate) fn load_groups(active: &Option<String>) -> Vec<GemGroup> {
    let Some(name) = active else {
        return Vec::new();
    };
    let Some(conn) = core::db::open_file(crate::auth::user_db_path()).ok() else {
        return Vec::new();
    };
    load_groups_from(&conn, name)
}

pub(crate) fn load_groups_from(conn: &core::rusqlite::Connection, name: &str) -> Vec<GemGroup> {
    crate::perf::time("gems.load_groups", || {
        core::build_view::gems(conn, &crate::auth::game(), name).unwrap_or_default()
    })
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
    load_gem_icons_from(&conn, name)
}

pub(crate) fn load_gem_icons_from(
    conn: &core::rusqlite::Connection,
    name: &str,
) -> HashMap<String, String> {
    crate::perf::time("gems.load_gem_icons", || {
        core::account::character::load_character(conn, &crate::auth::game(), name)
            .ok()
            .flatten()
            .map(|s| crate::icons::gem_icons(&s.data))
            .unwrap_or_default()
    })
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
#[derive(Clone)]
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
    /// Quanto esta support aumenta a skill (contribuição da escolhida ou delta
    /// da candidata). `None` = só a caixa da gem.
    contrib: Option<GemTipContrib>,
}

/// Bloco de efeito na skill no fim do hover da gem.
#[derive(Clone)]
pub(crate) struct GemTipContrib {
    pub header: String,
    pub state: ui::ContribState,
}

thread_local! {
    /// Dados da gem por (jogo, nome, nível): o preview do dropdown é desenhado
    /// a cada render do Select, não pode abrir a BD de game-data de cada vez.
    static GEM_TIP_CACHE: std::cell::RefCell<HashMap<(String, String, i64), GemTip>> =
        std::cell::RefCell::new(HashMap::new());
}

thread_local! {
    /// Níveis guardados por (jogo, efeito) na game DB — só esses se oferecem.
    static STORED_LEVELS: std::cell::RefCell<HashMap<(String, String), Arc<Vec<i64>>>> =
        std::cell::RefCell::new(HashMap::new());
}

/// Níveis que a game DB tem para o efeito (ver `core::calc::skills::stored_levels`).
pub(crate) fn stored_levels(game: &str, id: &str) -> Arc<Vec<i64>> {
    let key = (game.to_string(), id.to_string());
    if let Some(v) = STORED_LEVELS.with(|c| c.borrow().get(&key).cloned()) {
        return v;
    }
    let v = core::db::open_file(crate::auth::game_db_path())
        .map(|db| core::calc::skills::stored_levels(&db, game, id))
        .unwrap_or_default();
    STORED_LEVELS.with(|c| c.borrow_mut().insert(key, v.clone()));
    v
}

impl GemTip {
    /// Como `load`, mas com cache (para hovers desenhados em cada frame).
    fn cached(game: &str, name: &str, level: i64, support: bool) -> Self {
        let key = (game.to_string(), name.to_string(), level);
        if let Some(t) = GEM_TIP_CACHE.with(|c| c.borrow().get(&key).cloned()) {
            return t;
        }
        let t = Self::load(game.to_string(), name.to_string(), level, 0, support, false);
        GEM_TIP_CACHE.with(|c| c.borrow_mut().insert(key, t.clone()));
        t
    }

    fn with_contrib(mut self, contrib: Option<GemTipContrib>) -> Self {
        self.contrib = contrib;
        self
    }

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
            contrib: None,
        };
        if let Ok(db) = core::db::open_file(crate::auth::game_db_path()) {
            let tip = crate::perf::time("gems.gem_tip_for", || {
                core::calc::gem_tip_for(&db, &game, &g.name, g.level.max(1))
            });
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
fn line_color(th: &Theme, text: &str) -> gpui::Hsla {
    let s = text.to_ascii_lowercase();
    let has = |ks: &[&str]| ks.iter().any(|k| s.contains(k));
    if has(&["chaos", "poison"]) {
        th.c_chaos
    } else if has(&["fire", "ignite", "burn"]) {
        th.c_fire
    } else if has(&["cold", "freeze", "chill"]) {
        th.c_cold
    } else if has(&["lightning", "shock"]) {
        th.c_lightning
    } else if has(&["physical", "bleed"]) {
        th.c_physical
    } else {
        th.c_magic
    }
}

/// Largura fixa da caixa da gem (o painel de delta cola-se ao lado).
const GEM_TIP_W: f32 = 340.0;

impl gpui::Render for GemTip {
    fn render(&mut self, window: &mut gpui::Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let th = Theme::by_name(&crate::auth::theme_name());
        ui::with_delta_panel(&th, self.element(), GEM_TIP_W, self.delta_panel().as_ref(), window)
    }
}

impl GemTip {
    /// Painel de delta (efeito na skill), separado da caixa da gem.
    fn delta_panel(&self) -> Option<ui::DeltaPanel> {
        self.contrib
            .as_ref()
            .map(|c| ui::DeltaPanel::single(c.header.clone(), c.state.clone()))
            .filter(|p| !p.is_empty())
    }

    /// Caixa da gem + painel de delta, sem depender da posição do rato (para
    /// previews que já estão ancorados, ex. o menu do Select).
    fn element_with_panel(&self) -> AnyElement {
        let th = Theme::by_name(&crate::auth::theme_name());
        div()
            .flex()
            .items_start()
            .gap(px(6.0))
            .child(self.element())
            .children(self.delta_panel().map(|p| ui::delta_panel(&th, &p)))
            .into_any_element()
    }

    fn element(&self) -> AnyElement {
        use gpui::{linear_color_stop, linear_gradient, rgb};
        let th = Theme::by_name(&crate::auth::theme_name());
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
                        .child(ui::t("Corrupted")),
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
            if self.support { ui::t("Support").to_string() } else { "Skill".to_string() }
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
                .child(ui::t("Level:"))
                .child(div().text_color(white).child(SharedString::from(self.level.to_string()))),
        );
        if self.quality > 0 {
            body = body.child(
                div()
                    .flex()
                    .gap_1()
                    .text_size(px(12.0))
                    .text_color(prop)
                    .child(ui::t("Quality:"))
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
            req_parts.push(ui::tf("Level {}", &[&rl]));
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
                    .child(SharedString::from(ui::tf("Requires {}", &[&req_parts.join(", ")]))),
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
                        .text_color(line_color(&th, l))
                        .child(SharedString::from(l.clone())),
                );
            }
        }

        div()
            .flex()
            .flex_col()
            .w(px(GEM_TIP_W))
            .bg(rgb(0x0a0a0au32))
            .border_1()
            .border_color(rgb(mix(gem, 0.6)))
            .font_family(FONT)
            .child(header)
            .child(body)
            .into_any_element()
    }
}

/// Tooltip vazio (o gpui exige uma vista): usado quando o hover não se deve
/// sobrepor a um menu aberto.
struct NoTip;

impl gpui::Render for NoTip {
    fn render(&mut self, _w: &mut gpui::Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// Contribuição de uma candidata (delta da métrica de dano da skill).
fn cand_contrib(c: &SupportCandView) -> ui::ContribState {
    let base = if c.pct.abs() > 1e-9 { c.delta / c.pct * 100.0 } else { 0.0 };
    ui::ContribState::Ready(vec![ui::ContribEntry {
        stat: "DPS".into(),
        base,
        delta: c.delta,
        pct: c.pct,
    }])
}

/// Nível com que uma candidata entra no grupo (igual ao aplicado ao escolher).
fn cand_level(c: &SupportCandView, main_lvl: i64) -> i64 {
    let levels = stored_levels(&crate::auth::game(), &c.granted_effect_id);
    core::calc::skills::snap_level(&levels, main_lvl.min(c.natural_max_level.max(1)).max(1))
}

/// Contribuição da support já escolhida, limitada às primeiras linhas.
fn own_contrib(info: Option<&SupportRowInfo>) -> Option<GemTipContrib> {
    let state = match info.and_then(|i| i.own.clone())? {
        ui::ContribState::Ready(mut e) => {
            e.truncate(8);
            ui::ContribState::Ready(e)
        }
        other => other,
    };
    Some(GemTipContrib {
        header: ui::t("This support gives the skill:").to_string(),
        state,
    })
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
    contrib: Option<GemTipContrib>,
) -> AnyElement {
    with_gem_tip_unless(id, el, game, name, level, quality, support, corrupted, contrib, None)
}

/// Como `with_gem_tip`; com `hide_if_open`, o hover não aparece enquanto esse
/// Select tem o menu aberto (não tapa as opções).
fn with_gem_tip_unless(
    id: String,
    el: AnyElement,
    game: String,
    name: String,
    level: i64,
    quality: i64,
    support: bool,
    corrupted: bool,
    contrib: Option<GemTipContrib>,
    hide_if_open: Option<Entity<Select>>,
) -> AnyElement {
    div()
        .id(SharedString::from(id))
        .child(el)
        .tooltip(move |_w, app| {
            if hide_if_open.as_ref().is_some_and(|s| s.read(app).is_open()) {
                return app.new(|_| NoTip).into();
            }
            let (g, name, c) = (game.clone(), name.clone(), contrib.clone());
            app.new(|_| GemTip::load(g, name, level, quality, support, corrupted).with_contrib(c))
                .into()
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
        .bg(th.surface_card_header)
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
        .bg(th.surface_card_header)
        .border_1()
        .border_color(th.border_subtle)
        .rounded_xs()
        .cursor_pointer()
        .hover(|s| s.bg(th.surface_hover))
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

/// Skill "headline" de um grupo — preferir o nome da active do card; senão a de
/// maior DPS combinado no `group_index`.
fn headline<'a>(r: &'a CalcResult, group: i64, skill_name: Option<&str>) -> Option<&'a SkillOut> {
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
    if let Some(name) = skill_name {
        if let Some(exact) = r.skills.iter().find(|s| s.group == group && s.name == name) {
            return Some(exact);
        }
        if let Some(fuzzy) = r
            .skills
            .iter()
            .find(|s| s.group == group && (s.name.contains(name) || name.contains(&s.name)))
        {
            return Some(fuzzy);
        }
    }
    r.skills
        .iter()
        .filter(|s| s.group == group)
        .max_by(|a, b| head(a).total_cmp(&head(b)))
}

/// Cor de um tipo de dano.
fn dmg_color(th: &Theme, dt: &str) -> gpui::Hsla {
    match dt {
        "Fire" => th.c_fire,
        "Cold" => th.c_cold,
        "Lightning" => th.c_lightning,
        "Chaos" => th.c_chaos,
        _ => th.c_physical, // Physical
    }
}

/// Secção com título (como os blocos do ecrã Calcs do PoB).
fn section_box(th: &Theme, title: &str, body: AnyElement) -> AnyElement {
    div()
        .mt_2()
        .flex()
        .flex_col()
        .child(
            div()
                .pt_1()
                .pb_0p5()
                .mb_0p5()
                .border_b_1()
                .border_color(th.line_0)
                .text_color(th.ramp_3)
                .font_family(FONT)
                .text_size(px(10.0))
                .child(title.to_uppercase()),
        )
        .child(body)
        .into_any_element()
}

/// Detalhe de dano da skill selecionada (card à direita) — secções como no jogo/
/// PoB (portado do calculator do Tauri).
fn skill_detail(th: &Theme, r: &CalcResult, group: i64, skill_name: Option<&str>) -> AnyElement {
    let Some(sk) = headline(r, group, skill_name) else {
        return div()
            .p_3()
            .text_color(th.ramp_3)
            .font_family(FONT)
            .text_size(px(12.0))
            .child(ui::t("No calculation for this skill."))
            .into_any_element();
    };
    let s = |k: &str| sk.stats.get(k).map(|x| x.value);
    let dps = th.c_rare;
    let plain = th.fg_0;

    let mut card = div()
        .flex()
        .flex_col()
        .p_3()
        .bg(th.surface_card)
        .border_1()
        .border_color(th.border_subtle)
        .rounded_sm();

    // Linha com o breakdown do stat (de onde vem: base, flat, conversão,
    // increased/more) no tooltip, quando o cálculo o tem.
    let line = |k: &str, label: &str, value: String, color: gpui::Hsla| -> StatLine {
        let l = StatLine::new(label.to_string(), value, color);
        match sk.stats.get(k) {
            Some(st) if !st.breakdown.is_empty() => l.breakdown(format!("{label} ({k})"), breakdown_rows(st)),
            _ => l,
        }
    };

    // Cabeçalho: nome + part à esquerda; à direita, maiores, os números que
    // importam (feedback do Fábio): dano médio, combinado e DPS total. Tudo vs
    // o inimigo configurado: os valores antes da mitigação (DPS, AverageDamage,
    // AverageHit) não aparecem, senão o hit parecia maior do que o total.
    let first = |ks: &[(&'static str, &'static str)]| ks.iter().find_map(|(k, l)| s(k).map(|v| (*k, *l, v)));
    let mut head_stats: Vec<StatLine> = Vec::new();
    if let Some((k, l, v)) = first(&[("EffectiveAverageDamage", "Avg damage")]) {
        head_stats.push(line(k, ui::t(l), fmt(v), dps));
    }
    if let Some((k, l, v)) = first(&[("CombinedDPS", "Combined DPS"), ("CombinedAvg", "Combined avg")]) {
        head_stats.push(line(k, ui::t(l), fmt(v), dps));
    }
    if let Some((k, l, v)) = first(&[("TotemDPS", "Total DPS"), ("EffectiveDPS", "Total DPS")]) {
        head_stats.push(line(k, ui::t(l), fmt(v), dps));
    }
    card = card.child(
        div()
            .flex()
            .flex_wrap()
            .items_end()
            .justify_between()
            .gap_3()
            .pb_1()
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .gap_2()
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
            )
            .child(stat_headline(th, "gem-head", &head_stats)),
    );
    // Linha meta: kind · nível · qualidade · slot.
    let meta = ui::tf("{} · level {}{}{}", &[&sk.kind, &sk.level, &if sk.quality > 0 {
            ui::tf(" · {}% qual", &[&sk.quality])
        } else {
            String::new()
        }, &sk.source
            .as_ref()
            .map(|x| format!(" · {x}"))
            .unwrap_or_default()]);
    card = card.child(
        div()
            .text_color(th.ramp_3)
            .font_family(FONT)
            .text_size(px(11.0))
            .pb_1()
            .child(SharedString::from(meta)),
    );

    // Totais de um breakdown (genérico): soma dos INC e produto dos MORE.
    let inc_of = |st: &core::calc::Stat| st.breakdown.iter().filter(|c| c.mod_type == "INC").map(|c| c.value).sum::<f64>();
    let more_of = |st: &core::calc::Stat| {
        st.breakdown.iter().filter(|c| c.mod_type == "MORE").fold(1.0, |m, c| m * (1.0 + c.value / 100.0))
    };
    let pct = |v: f64| format!("{}%", fmt(v));
    let times = |v: f64| format!("×{:.2}", v);

    // ── SKILL HIT DAMAGE (como no PoB): golpe médio em destaque + tabela por tipo.
    const PO: [&str; 5] = ["Physical", "Lightning", "Cold", "Fire", "Chaos"];
    // Tipos com dano (pro "All types"); as colunas mostram sempre os cinco,
    // por esta ordem — um tipo sem dano aparece a 0.
    let types: Vec<&str> = PO
        .iter()
        .copied()
        .filter(|t| sk.damage.iter().any(|d| d.damage_type == *t && d.max > 0.0))
        .collect();
    if !types.is_empty() {
        let tstat = |t: &str| sk.stats.get(t);
        // "All types": INC/MORE cujas fontes estão em TODOS os tipos com dano.
        let common = |kind: &str| -> Vec<(String, f64)> {
            let Some(first) = tstat(types[0]) else { return vec![] };
            first
                .breakdown
                .iter()
                .filter(|c| c.mod_type == kind)
                .filter(|c| {
                    types.iter().all(|t| {
                        tstat(t).is_some_and(|st| st.breakdown.iter().any(|x| x.mod_type == kind && x.source == c.source))
                    })
                })
                .map(|c| (c.source.clone(), c.value))
                .collect()
        };
        let all_inc: f64 = common("INC").iter().map(|x| x.1).sum();
        let all_more: f64 = common("MORE").iter().fold(1.0, |m, x| m * (1.0 + x.1 / 100.0));
        let mut headers: Vec<(SharedString, gpui::Hsla)> = vec![(ui::t("All types").into(), th.ramp_2)];
        headers.extend(PO.iter().map(|t| (SharedString::from(ui::t(t)), dmg_color(th, t))));
        let cells = |all: String, f: &dyn Fn(&str) -> String| -> Vec<SharedString> {
            std::iter::once(all.into()).chain(PO.iter().map(|t| f(t).into())).collect()
        };
        let num = |k: String| fmt(s(&k).unwrap_or(0.0));
        // Origem de cada flat (item, gem, árvore…) por tipo; "All types" sem.
        let origin = |k: &str| -> Vec<Vec<ui::BreakdownRow>> {
            std::iter::once(vec![])
                .chain(PO.iter().map(|t| sk.stats.get(&format!("{t}{k}")).map(breakdown_rows).unwrap_or_default()))
                .collect()
        };
        let rows = vec![
            TableRow::new(ui::t("Added Min"), cells(String::new(), &|t| num(format!("{t}AddedMin")))).tips(origin("AddedMin")),
            TableRow::new(ui::t("Added Max"), cells(String::new(), &|t| num(format!("{t}AddedMax")))).tips(origin("AddedMax")),
            TableRow::new(
                ui::t("Total Increased"),
                cells(pct(all_inc), &|t| pct(tstat(t).map_or(0.0, |st| inc_of(st) - all_inc))),
            ),
            TableRow::new(
                ui::t("Total More"),
                cells(pct((all_more - 1.0) * 100.0), &|t| {
                    pct(tstat(t).map_or(0.0, |st| (more_of(st) / all_more - 1.0) * 100.0))
                }),
            ),
            TableRow::new(
                ui::t("Effective DPS Mod"),
                cells(String::new(), &|t| times(s(&format!("{t}EffectiveDPSMod")).unwrap_or(0.0))),
            ),
            TableRow::new(
                ui::t("Skill Hit Damage"),
                cells(String::new(), &|t| {
                    sk.damage
                        .iter()
                        .find(|d| d.damage_type == t)
                        .map_or_else(|| format!("{}–{}", fmt(0.0), fmt(0.0)), |d| format!("{}–{}", fmt(d.min), fmt(d.max)))
                }),
            )
            .strong(),
        ];
        card = card.child(section_box(th, ui::t("Skill hit damage"), stat_table(th, "gems-hit-table", &headers, &rows)));
    }

    // ── DAMAGE | ATTACK/CAST RATE | CRITS.
    // Só valores vs o inimigo configurado: o hit visível é o mesmo número que o
    // Total DPS do cabeçalho e que a parcela de hit do Combined.
    let mut dmg = StatColumn::new(ui::t("Damage"));
    for (k, lbl) in [
        ("EffectiveAverageDamage", "Skill average hit (vs enemy)"),
        ("EffectiveDPS", "Effective DPS vs enemy"),
        ("TotemDPS", "Total totem DPS"),
    ] {
        if let Some(v) = s(k) {
            dmg.push(line(k, ui::t(lbl), fmt(v), dps).strong());
        }
    }
    for (k, lbl) in [("DoubleDamageChance", "Double damage chance"), ("TripleDamageChance", "Triple damage chance")] {
        if let Some(v) = s(k).filter(|v| *v > 0.0) {
            dmg.push(line(k, ui::t(lbl), pct(v), plain));
        }
    }
    if let Some(v) = s("ImpaleDPS").filter(|v| *v >= 0.1) {
        dmg.push(line("ImpaleDPS", ui::t("Impale (DPS)"), fmt(v), dmg_color(th, "Physical")));
        if let Some(v) = s("ImpaleChance") {
            dmg.push(line("ImpaleChance", ui::t("Impale chance"), pct(v), plain));
        }
        if let Some(v) = s("ImpaleStacks") {
            dmg.push(line("ImpaleStacks", ui::t("Impale stacks"), fmt(v), plain));
        }
    }
    for dt in ["Physical", "Fire", "Cold", "Lightning", "Chaos"] {
        let k = format!("{dt}Dot");
        if let Some(v) = s(&k) {
            dmg.push(line(&k, &ui::tf("{} DoT (per sec)", &[&dt]), fmt(v), dmg_color(th, dt)));
        }
    }
    if let Some(v) = s("TotalDot") {
        dmg.push(line("TotalDot", ui::t("DoT total"), fmt(v), dps));
    }
    if let Some(v) = s("CorruptingBloodDPS") {
        dmg.push(line("CorruptingBloodDPS", ui::t("Corrupting Blood DPS"), fmt(v), dps));
    }
    if let Some(v) = s("CombinedDPS") {
        dmg.push(line("CombinedDPS", ui::t("Combined DPS (effective hits + ailments + DoT)"), fmt(v), dps).strong());
    }
    if let Some(v) = s("CombinedAvg") {
        dmg.push(line("CombinedAvg", ui::t("Combined average damage (effective hit + ailments)"), fmt(v), dps).strong());
    }

    let mut rate = StatColumn::new(if sk.kind == "attack" { ui::t("Attack rate") } else { ui::t("Cast rate") });
    if let Some(st) = sk.stats.get("Speed") {
        let inc = inc_of(st);
        if inc != 0.0 {
            rate.push(StatLine::new(if sk.kind == "attack" { ui::t("Inc. attack speed") } else { ui::t("Inc. cast speed") }, pct(inc), plain));
        }
        let more = more_of(st);
        if (more - 1.0).abs() > 1e-9 {
            rate.push(StatLine::new(if sk.kind == "attack" { ui::t("More attack speed") } else { ui::t("More cast speed") }, pct((more - 1.0) * 100.0), plain));
        }
        let lbl = if sk.kind == "attack" { ui::t("Attacks per second") } else { ui::t("Casts per second") };
        rate.push(line("Speed", lbl, fmt(st.value), plain).strong());
        if st.value > 0.0 {
            rate.push(StatLine::new(if sk.kind == "attack" { ui::t("Attack time") } else { ui::t("Cast time") }, format!("{}s", fmt(1.0 / st.value)), plain));
        }
    }
    if let Some(v) = s("Cooldown") {
        rate.push(line("Cooldown", ui::t("Skill cooldown"), format!("{}s", fmt(v)), plain));
    }
    if let Some(v) = s("BoltCount") {
        rate.push(line("BoltCount", ui::t("Bolts"), fmt(v), plain));
    }
    if let Some(v) = s("ReloadTime") {
        rate.push(line("ReloadTime", ui::t("Reload time"), format!("{}s", fmt(v)), plain));
    }

    let mut crit = StatColumn::new(ui::t("Critical"));
    let cc = s("CritChance");
    if let Some(st) = sk.stats.get("CritChance") {
        let inc = inc_of(st);
        if inc != 0.0 {
            crit.push(StatLine::new(ui::t("Inc. crit chance"), pct(inc), plain));
        }
        crit.push(line("CritChance", ui::t("Critical chance"), pct(st.value), plain).strong());
    }
    if let Some(v) = s("CritMultiplier") {
        // O EP guarda o bónus em % (371 = ×4.71, como o PoB mostra).
        let m = 1.0 + v / 100.0;
        crit.push(line("CritMultiplier", ui::t("Critical multiplier"), times(m), plain));
        if let Some(c) = cc {
            crit.push(StatLine::new(ui::t("Crit effect mod"), times(1.0 + c / 100.0 * (m - 1.0)), plain));
        }
    }
    card = card.child(stat_columns(th, "gem-dmg", &[dmg, rate, crit]));

    // ── AILMENTS: uma secção por ailment com dano (como o PoB) + os sem dano.
    let mut ail_cols: Vec<StatColumn> = Vec::new();
    for (k, c) in [("Ignite", "Fire"), ("Bleed", "Physical"), ("Poison", "Chaos")] {
        let Some(dv) = s(&format!("{k}DPS")).filter(|v| *v >= 0.1) else { continue };
        let mut col = StatColumn::new(ui::t(k));
        let col_c = dmg_color(th, c);
        if let Some(v) = s(&format!("{k}Chance")) {
            col.push(line(&format!("{k}Chance"), &ui::tf("Chance to {}", &[&k]), pct(v), plain));
        }
        if let Some(v) = s(&format!("{k}Stacks")) {
            col.push(line(&format!("{k}Stacks"), &ui::tf("{} stacks", &[&k]), fmt(v), plain));
        }
        // Origem por tipo (como as linhas "Source X" do PoB) e o total com
        // o breakdown detalhado (base, inc/more de DoT, chances, DoT multis).
        // Os cinco tipos sempre, por ordem; sem origem desse tipo → 0–0.
        for t in PO {
            let (lo, hi) = (s(&format!("{k}Source{t}Min")).unwrap_or(0.0), s(&format!("{k}Source{t}Max")).unwrap_or(0.0));
            col.push(StatLine::new(ui::tf("Source {}", &[&ui::t(t)]), format!("{}–{}", fmt(lo), fmt(hi)), dmg_color(th, t)));
        }
        if let Some(v) = s(&format!("{k}SourceDamage")) {
            col.push(line(&format!("{k}SourceDamage"), ui::t("Source damage"), fmt(v), plain));
        }
        if let Some(v) = s(&format!("{k}DotMulti")) {
            col.push(line(&format!("{k}DotMulti"), ui::t("Eff. DoT multi"), times(v), plain));
        }
        if let Some(v) = s(&format!("{k}EffectiveDPSMod")) {
            col.push(line(&format!("{k}EffectiveDPSMod"), ui::t("Effective DPS Mod"), times(v), plain));
        }
        // Como o PoB: "{k} DPS" = um stack (`Single{k}DPS`) e "Total {k} DPS"
        // = um stack × stacks ativos (`{k}DPS`). Sem o valor de um stack
        // (ex. PoE2) fica a linha do total como antes.
        let single = s(&format!("Single{k}DPS"));
        match single {
            Some(one) => col.push(line(&format!("Single{k}DPS"), &ui::tf("{} DPS", &[&k]), fmt(one), col_c).strong()),
            None => col.push(line(&format!("{k}DPS"), &ui::tf("{} DPS", &[&k]), fmt(dv), col_c).strong()),
        }
        if let Some(v) = s(&format!("{k}Duration")) {
            col.push(line(&format!("{k}Duration"), &ui::tf("{} duration", &[&k]), format!("{}s", fmt(v)), plain));
        }
        if let Some(v) = s(&format!("{k}DamagePerInstance")) {
            col.push(line(&format!("{k}DamagePerInstance"), &ui::tf("Damage per {}", &[&k]), fmt(v), col_c));
        }
        if single.is_some() {
            col.push(line(&format!("{k}DPS"), &ui::tf("Total {} DPS", &[&k]), fmt(dv), col_c).strong());
        }
        ail_cols.push(col);
    }
    let mut nd = StatColumn::new(ui::t("Non-damaging ailments"));
    for (k, c) in [("Chill", "Cold"), ("Freeze", "Cold"), ("Shock", "Lightning")] {
        if let Some(v) = s(&format!("{k}Chance")) {
            nd.push(line(&format!("{k}Chance"), &ui::tf("Chance to {}", &[&k]), pct(v), dmg_color(th, c)));
        }
        if let Some(v) = s(&format!("{k}Duration")) {
            nd.push(line(&format!("{k}Duration"), &ui::tf("{} duration", &[&k]), format!("{}s", fmt(v)), plain));
        }
    }
    ail_cols.push(nd);
    for chunk in ail_cols.chunks(3) {
        card = card.child(stat_columns(th, &format!("gem-ail-{}", chunk[0].title), chunk));
    }

    // ── SKILL TYPE-SPECIFIC | ACCURACY | COST & RESERVATION.
    let mut spec = StatColumn::new(ui::t("Skill type-specific"));
    spec.push(StatLine::new(ui::t("Gem level"), sk.level.to_string(), plain));
    if sk.quality > 0 {
        spec.push(StatLine::new(ui::t("Gem quality"), format!("{}%", sk.quality), plain));
    }
    for (k, lbl) in [("Duration", "Duration"), ("DurationSecondary", "Secondary duration")] {
        if let Some(v) = s(k) {
            spec.push(line(k, ui::t(lbl), format!("{}s", fmt(v)), plain));
        }
    }
    if let Some(v) = s("ProjectileCount") {
        spec.push(line("ProjectileCount", ui::t("Projectiles"), fmt(v), plain));
    }
    if s("TotemDPS").is_some() {
        if let Some(st) = r.stats.get("TotemsSummoned") {
            spec.push(StatLine::new(ui::t("Totems"), fmt(st.value), plain).breakdown(ui::t("Totems"), breakdown_rows(st)));
        }
    }
    let mut acc = StatColumn::new(ui::t("Accuracy"));
    if let Some(v) = s("Accuracy") {
        acc.push(line("Accuracy", ui::t("Accuracy"), fmt(v), plain));
    }
    if let Some(v) = s("HitChance") {
        acc.push(line("HitChance", ui::t("Hit chance"), pct(v), plain));
    }
    let mut cost = StatColumn::new(ui::t("Cost & reservation"));
    let mut ck: Vec<&String> = sk.stats.keys().filter(|k| k.starts_with("Cost")).collect();
    ck.sort();
    for k in ck {
        if let Some(v) = s(k) {
            cost.push(line(k, &ui::tf("Cost ({})", &[&&k[4..]]), fmt(v), plain));
        }
    }
    for (k, lbl, is_pct) in [
        ("ReservationMana", "Mana reservation", false),
        ("ReservationManaPercent", "Mana reservation", true),
        ("ReservationSpirit", "Spirit reservation", false),
        ("ReservationSpiritPercent", "Spirit reservation", true),
        ("ReservationLife", "Life reservation", false),
        ("ReservationLifePercent", "Life reservation", true),
    ] {
        if let Some(v) = s(k) {
            cost.push(line(k, ui::t(lbl), if is_pct { pct(v) } else { fmt(v) }, plain));
        }
    }
    card = card.child(stat_columns(th, "gem-spec", &[spec, acc, cost]));

    // Notas.
    for n in &sk.notes {
        card = card.child(
            div()
                .pt_1()
                .min_w_0()
                .whitespace_normal()
                .text_color(th.ramp_3)
                .font_family(FONT)
                .text_size(px(10.0))
                .child(SharedString::from(ui::i18n::tr(n))),
        );
    }

    div()
        .id("gem-detail")
        .size_full()
        .min_w_0()
        .overflow_y_scroll()
        .child(card)
        .into_any_element()
}

/// Botão pequeno de acção (Repor / Trocar / Remover / Adicionar).
fn action_btn(
    cx: &mut Context<ExileApp>,
    th: &Theme,
    id: String,
    label: &str,
    on: impl Fn(&mut ExileApp, &mut Context<ExileApp>) + 'static + Clone,
) -> AnyElement {
    div()
        .id(SharedString::from(id))
        .px_2()
        .py_0p5()
        .bg(th.surface_card_header)
        .border_1()
        .border_color(th.border_subtle)
        .rounded_xs()
        .cursor_pointer()
        .hover(|s| s.bg(th.surface_hover))
        .text_color(th.fg_0)
        .font_family(FONT)
        .text_size(px(11.0))
        .child(SharedString::from(label.to_string()))
        .on_click(cx.listener(move |app, _, _, cx| {
            on(app, cx);
            cx.notify();
        }))
        .into_any_element()
}

fn fmt_delta(d: f64, pct: f64) -> String {
    let sign = if d > 0.0 { "+" } else { "" };
    if pct.abs() >= 0.05 {
        format!("{sign}{d:.0} ({sign}{pct:.1}%)")
    } else {
        format!("{sign}{d:.0}")
    }
}

/// O que se mostra no fim da linha de cada support (preparado pelo ExileApp
/// fora do render): quanto a support actual dá (contribuição) e, com o select
/// aberto, o delta da candidata em hover vs a actual.
#[derive(Clone, Debug, Default)]
pub(crate) struct SupportRowInfo {
    pub own: Option<ui::ContribState>,
    pub hover: Option<(String, f64, f64)>,
}

/// Cor do atributo da gem (`skills.color`: 1 STR, 2 DEX, 3 INT), como no PoE.
pub(crate) fn attr_color(th: &Theme, color: Option<i64>) -> gpui::Hsla {
    match color {
        Some(1) => th.c_str,
        Some(2) => th.c_dex,
        Some(3) => th.c_int,
        _ => th.fg_0,
    }
}

/// Stat de DPS de referência de uma lista de deltas (contribuição).
fn headline_delta(entries: &[ui::ContribEntry]) -> Option<&ui::ContribEntry> {
    ["CombinedDPS", "TotalDPS", "EffectiveDPS", "CombinedAvg", "EffectiveAverageDamage"]
        .iter()
        .find_map(|k| entries.iter().find(|e| e.stat == *k))
        .or_else(|| entries.first())
}

/// Fim da linha da support: delta da candidata em hover, ou o que a actual dá.
fn support_delta_el(th: &Theme, info: Option<&SupportRowInfo>) -> AnyElement {
    let small = |txt: String, color: gpui::Hsla| {
        div()
            .flex_none()
            .text_right()
            .whitespace_nowrap()
            .text_color(color)
            .font_family(FONT)
            .text_size(px(12.0))
            .child(SharedString::from(txt))
            .into_any_element()
    };
    let sign_color = |d: f64| if d > 0.0 { th.ok } else if d < 0.0 { th.bad } else { th.ramp_3 };
    let Some(info) = info else {
        return small(String::new(), th.ramp_3);
    };
    if let Some((name, d, pct)) = &info.hover {
        return small(ui::tf("{} vs current: {}", &[name, &fmt_delta(*d, *pct)]), sign_color(*d));
    }
    match &info.own {
        Some(ui::ContribState::Pending) => small(ui::t("Contribution…").to_string(), th.ramp_3),
        Some(ui::ContribState::Ready(e)) => match headline_delta(e) {
            Some(x) => small(ui::tf("gives {}", &[&fmt_delta(x.delta, x.pct)]), sign_color(x.delta)),
            None => small(ui::t("no measurable effect").to_string(), th.ramp_3),
        },
        _ => small(String::new(), th.ramp_3),
    }
}

fn swap_select_key(group: i64, position: i64) -> String {
    format!("{group}:{position}")
}

fn cand_options(list: &[SupportCandView]) -> Vec<SelectOption> {
    list.iter()
        .map(|c| {
            let label = format!("{}  {}", c.name, fmt_delta(c.delta, c.pct));
            SelectOption::new(c.granted_effect_id.clone(), label)
        })
        .collect()
}

fn swap_mode_matches(mode: &SupportCandMode, group: i64, position: i64) -> bool {
    matches!(
        mode,
        SupportCandMode::Swap {
            group: g,
            position: p
        } if *g == group && *p == position
    )
}

/// Arranca (ou mantém) o scan de swap para `(group, position)`.
fn ensure_swap_scan(
    app: &mut ExileApp,
    group: i64,
    position: i64,
    main: Option<&GemView>,
    supports: &[GemView],
    cx: &mut Context<ExileApp>,
) {
    let already = match &app.support_cand {
        SupportCandState::Scanning { mode, .. } | SupportCandState::Ready { mode, .. } => {
            swap_mode_matches(mode, group, position)
        }
        SupportCandState::Idle => false,
    };
    if already {
        return;
    }
    let main_lvl = main.map(|m| m.level).unwrap_or(20);
    let main_geid = main.and_then(|m| m.granted_effect_id.clone());
    let mut excl: Vec<String> = supports
        .iter()
        .filter_map(|s| s.granted_effect_id.clone())
        .collect();
    if let Some(cur) = supports
        .iter()
        .find(|s| s.position == position)
        .and_then(|s| s.granted_effect_id.as_ref())
    {
        excl.retain(|e| e != cur);
    }
    app.start_support_cand(
        SupportCandMode::Swap { group, position },
        main_geid,
        main_lvl,
        excl,
        cx,
    );
}

/// Preview do menu de troca: caixa da candidata em hover (com o delta contra a
/// support actual) ao lado dos deltas calculados em fundo.
fn wire_gem_swap_preview(
    host: &Entity<ExileApp>,
    sel: &Entity<Select>,
    scope: String,
    cands: Arc<Vec<SupportCandView>>,
    main_lvl: i64,
    cx: &mut gpui::App,
) {
    let host_cb = host.clone();
    let game = crate::auth::game();
    sel.update(cx, |s, cx| {
        s.set_option_preview(
            host,
            Arc::new(move |option_id, app| {
                let tip = cands.iter().find(|c| c.granted_effect_id == option_id).map(|c| {
                    GemTip::cached(&game, &c.name, cand_level(c, main_lvl), true)
                        .with_contrib(Some(GemTipContrib {
                            header: ui::t("If swapped in:").to_string(),
                            state: cand_contrib(c),
                        }))
                        .element_with_panel()
                });
                let a = host_cb.read(app);
                let deltas = a.select_preview_element(
                    core::select_preview::PreviewContext::GemSwap,
                    &scope,
                    option_id,
                    &a.theme,
                );
                if tip.is_none() && deltas.is_none() {
                    return None;
                }
                Some(
                    div()
                        .flex()
                        .items_start()
                        .gap_2()
                        .children(tip)
                        .children(deltas)
                        .into_any_element(),
                )
            }),
            cx,
        );
    });
}

/// Sync dos `ui::Select` de troca de support (um por posição no card seleccionado).
pub(crate) fn sync_support_swap_selects(
    app: &mut ExileApp,
    groups: &[GemGroup],
    selected: Option<(i64, i64)>,
    cand: &SupportCandState,
    cx: &mut Context<ExileApp>,
) {
    let Some((sg, sap)) = selected else {
        return;
    };
    let Some(card) = groups
        .iter()
        .find(|x| x.group == sg && x.active_position == sap)
    else {
        return;
    };
    let supports: Vec<GemView> = card.supports().cloned().collect();
    let main = card.main().cloned();
    let main_lvl = main.as_ref().map(|m| m.level).unwrap_or(20);
    let theme = app.theme.clone();

    let fp = {
        let mut s = format!("{sg}:{sap}|");
        for sup in &supports {
            s.push_str(&format!("{}:{},", sup.group, sup.position));
        }
        match cand {
            SupportCandState::Idle => s.push_str("idle"),
            SupportCandState::Scanning {
                mode,
                done,
                total,
                list,
            } => s.push_str(&format!("scan:{mode:?}:{done}/{total}:{}", list.len())),
            SupportCandState::Ready { mode, list } => {
                s.push_str(&format!("ready:{mode:?}:{}", list.len()))
            }
        }
        s
    };
    let keys_ok = supports.iter().all(|s| {
        app.support_swap_selects
            .contains_key(&swap_select_key(s.group, s.position))
    });
    if fp == app.support_swap_selects_fp && keys_ok {
        return;
    }
    app.support_swap_selects_fp = fp;
    let host = cx.entity();

    for sup in &supports {
        let key = swap_select_key(sup.group, sup.position);
        let (placeholder, opts) = match cand {
            SupportCandState::Scanning {
                mode,
                done,
                total,
                list,
            } if swap_mode_matches(mode, sup.group, sup.position) => (
                ui::tf("Scoring… {}/{}", &[&done, &total]),
                cand_options(list),
            ),
            SupportCandState::Ready { mode, list }
                if swap_mode_matches(mode, sup.group, sup.position) =>
            {
                (ui::t("Swap support…").into(), cand_options(list))
            }
            _ => (sup.name.clone(), Vec::new()),
        };
        let cur_name = sup.name.clone();
        // Candidatas desta posição (para a caixa da gem no hover do menu).
        let swap_cands: Arc<Vec<SupportCandView>> = Arc::new(match cand {
            SupportCandState::Scanning { mode, list, .. } | SupportCandState::Ready { mode, list }
                if swap_mode_matches(mode, sup.group, sup.position) =>
            {
                list.clone()
            }
            _ => Vec::new(),
        });

        if let Some(sel) = app.support_swap_selects.get(&key).cloned() {
            sel.update(cx, |s, cx| {
                s.set_theme(theme.clone());
                s.set_placeholder(placeholder.clone());
                s.set_options(opts, cx);
                // Mantém selected vazio p/ o placeholder mostrar o support actual /
                // progresso — set_selected("") só fecha se o id mudar.
                s.set_selected("", cx);
            });
            wire_gem_swap_preview(&host, &sel, key.clone(), swap_cands.clone(), main_lvl, cx);
        } else {
            let sel = Select::new(cx);
            let group = sup.group;
            let position = sup.position;
            let scope = key.clone();
            let cur_name_sub = cur_name.clone();
            sel.update(cx, |s, cx| {
                s.set_theme(theme.clone());
                s.set_placeholder(placeholder);
                s.set_options(opts, cx);
                s.set_selected("", cx);
            });
            wire_gem_swap_preview(&host, &sel, scope.clone(), swap_cands.clone(), main_lvl, cx);
            cx.subscribe(&sel, move |app, _sel, ev, cx| {
                match ev {
                    SelectEvent::Changed(geid) => {
                        if geid.is_empty() {
                            return;
                        }
                        let c = match &app.support_cand {
                            SupportCandState::Ready { mode, list }
                                if swap_mode_matches(mode, group, position) =>
                            {
                                list.iter().find(|x| x.granted_effect_id == *geid).cloned()
                            }
                            SupportCandState::Scanning { mode, list, .. }
                                if swap_mode_matches(mode, group, position) =>
                            {
                                list.iter().find(|x| x.granted_effect_id == *geid).cloned()
                            }
                            _ => None,
                        };
                        let Some(c) = c else {
                            return;
                        };
                        let level = cand_level(&c, main_lvl);
                        let name = c.name.clone();
                        let geid = c.granted_effect_id.clone();
                        let game = crate::auth::game();
                        app.apply_edit(cx, move |conn, ch| {
                            core::build_edit::swap_support(
                                conn, &game, ch, group, position, &name, &geid, level, 0,
                            )
                            .map(|_| ())
                        });
                        app.cancel_support_cand();
                        app.support_swap_selects_fp.clear();
                        app.support_swap_hover.remove(&swap_select_key(group, position));
                    }
                    SelectEvent::Hovered(Some(option_id)) => {
                        // Actual = support neste (group, position), capturado na
                        // criação do select — NÃO o candidato hovered.
                        // current_id = geid do support actual (se conhecido).
                        let current_geid = app
                            .vc_gem_groups
                            .as_ref()
                            .into_iter()
                            .flatten()
                            .flat_map(|g| g.supports())
                            .find(|s| s.group == group && s.position == position)
                            .and_then(|s| s.granted_effect_id.clone())
                            .unwrap_or_else(|| format!("cur:{group}:{position}"));
                        let cur_label = app
                            .vc_gem_groups
                            .as_ref()
                            .into_iter()
                            .flatten()
                            .flat_map(|g| g.supports())
                            .find(|s| s.group == group && s.position == position)
                            .map(|s| s.name.clone())
                            .unwrap_or_else(|| cur_name_sub.clone());
                        let c = match &app.support_cand {
                            SupportCandState::Ready { mode, list }
                                if swap_mode_matches(mode, group, position) =>
                            {
                                list.iter().find(|x| x.granted_effect_id == *option_id)
                            }
                            SupportCandState::Scanning { mode, list, .. }
                                if swap_mode_matches(mode, group, position) =>
                            {
                                list.iter().find(|x| x.granted_effect_id == *option_id)
                            }
                            _ => None,
                        };
                        // Delta da candidata vs a actual → fim da linha da support.
                        match c {
                            Some(x) => {
                                app.support_swap_hover.insert(
                                    swap_select_key(group, position),
                                    (x.name.clone(), x.delta, x.pct),
                                );
                            }
                            None => {
                                app.support_swap_hover.remove(&swap_select_key(group, position));
                            }
                        }
                        cx.notify();
                        let opt_label = c
                            .map(|x| x.name.clone())
                            .unwrap_or_else(|| option_id.clone());
                        app.schedule_select_preview(
                            core::select_preview::PreviewContext::GemSwap,
                            scope.clone(),
                            current_geid,
                            option_id.clone(),
                            cur_label.clone(),
                            opt_label,
                            vec![cur_label],
                            vec![c.map(|x| x.name.clone()).unwrap_or_default()],
                            cx,
                        );
                    }
                    SelectEvent::Hovered(None) => {
                        if app.support_swap_hover.remove(&swap_select_key(group, position)).is_some() {
                            cx.notify();
                        }
                    }
                }
            })
            .detach();
            app.support_swap_selects.insert(key, sel);
        }
    }
}

/// Painel de edição de supports do grupo seleccionado + lista de candidatos (add).
fn edit_panel(
    th: &Theme,
    game: &str,
    group: i64,
    active_position: i64,
    groups: &[GemGroup],
    cand: &SupportCandState,
    has_snap: bool,
    swap_selects: &HashMap<String, Entity<Select>>,
    colors: &HashMap<String, i64>,
    row_info: &HashMap<String, SupportRowInfo>,
    cx: &mut Context<ExileApp>,
) -> AnyElement {
    let g = groups
        .iter()
        .find(|x| x.group == group && x.active_position == active_position);
    let main = g.and_then(|x| x.main());
    let main_lvl = main.map(|m| m.level).unwrap_or(20);
    let main_geid = main.and_then(|m| m.granted_effect_id.clone());
    let supports: Vec<GemView> = g.map(|x| x.supports().cloned().collect()).unwrap_or_default();
    let equipped_geids: Vec<String> = supports
        .iter()
        .filter_map(|s| s.granted_effect_id.clone())
        .collect();

    let mut panel = div()
        .flex()
        .flex_col()
        .gap_1()
        .p_2()
        .mb_2()
        .bg(th.surface_card)
        .border_1()
        .border_color(th.border_subtle)
        .rounded_sm();

    // Cabeçalho: Supports + Repor
    let mut header = div().flex().items_center().justify_between().gap_2().child(
        div()
            .text_color(th.c_gem)
            .font_family(FONT)
            .text_size(px(13.0))
            .child("Supports"),
    );
    if has_snap {
        header = header.child(action_btn(
            cx,
            th,
            "gems-reset".into(),
            ui::t("Reset"),
            |app, cx| app.reset_skills_to_imported(cx),
        ));
    }
    panel = panel.child(header);

    // Cada support: select para trocar (clique abre + dispara scan) + Remover.
    for (j, s) in supports.iter().enumerate() {
        let pos = s.position;
        let key = swap_select_key(group, pos);
        let main_owned = main.cloned();
        let supports_owned = supports.clone();
        let mut row = div()
            .flex()
            .items_center()
            .gap_2()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |app, _, _, cx| {
                    ensure_swap_scan(
                        app,
                        group,
                        pos,
                        main_owned.as_ref(),
                        &supports_owned,
                        cx,
                    );
                }),
            );

        // Nome na cor do atributo (STR/DEX/INT, dos dados da gem); o select
        // de troca ocupa ~1/3 e o delta fica no fim da linha.
        let color = attr_color(th, s.granted_effect_id.as_ref().and_then(|g| colors.get(g)).copied());
        let sel = swap_selects.get(&key).cloned();
        let mut named = div().flex().items_center().gap_2().child(
            div()
                .w(px(10.0))
                .h(px(10.0))
                .flex_none()
                .rounded_full()
                .bg(color),
        );
        named = match &sel {
            Some(sel) => named.child(div().flex_1().text_color(color).child(sel.clone())),
            None => named.child(
                div()
                    .flex_1()
                    .text_color(color)
                    .font_family(FONT)
                    .text_size(px(12.0))
                    .child(SharedString::from(s.name.clone())),
            ),
        };
        // Hover: caixa da gem + quanto esta support dá à skill (escondido com
        // o menu de troca aberto, para não tapar as opções).
        row = row.child(
            div().w_1_3().min_w(px(160.0)).flex_none().child(with_gem_tip_unless(
                format!("gem-sup-tip-{group}-{pos}"),
                named.into_any_element(),
                game.to_string(),
                s.name.clone(),
                s.level,
                s.quality,
                true,
                s.corrupted,
                own_contrib(row_info.get(&key)),
                sel,
            )),
        );
        // Delta e Remover logo a seguir ao select (não empurrados p/ o fim).
        row = row.child(support_delta_el(th, row_info.get(&key)));
        row = row.child(action_btn(
            cx,
            th,
            format!("gem-rm-{group}-{j}"),
            ui::t("Remove"),
            move |app, cx| {
                let game = crate::auth::game();
                app.apply_edit(cx, move |c, ch| {
                    core::build_edit::remove_gem(c, &game, ch, group, pos)
                });
            },
        ));
        panel = panel.child(row);
    }

    panel = panel.child(action_btn(
        cx,
        th,
        format!("gem-add-{group}"),
        ui::t("＋ add support"),
        {
            let equipped = equipped_geids.clone();
            let main_geid = main_geid.clone();
            move |app, cx| {
                app.start_support_cand(
                    SupportCandMode::Add { group },
                    main_geid.clone(),
                    main_lvl,
                    equipped.clone(),
                    cx,
                );
            }
        },
    ));

    // Lista de candidatos só para Add (swap usa o Select).
    let (scanning, list, mode_opt, done, total) = match cand {
        SupportCandState::Idle => (false, Vec::new(), None, 0, 0),
        SupportCandState::Scanning {
            mode,
            done,
            total,
            list,
        } => (true, list.clone(), Some(mode.clone()), *done, *total),
        SupportCandState::Ready { mode, list } => {
            (false, list.clone(), Some(mode.clone()), list.len(), list.len())
        }
    };
    let show_add_list = mode_opt
        .as_ref()
        .is_some_and(|m| matches!(m, SupportCandMode::Add { group: g } if *g == group));
    if show_add_list {
        let progress = if scanning {
            ui::tf("Scoring supports… {}/{}", &[&done, &total])
        } else {
            ui::tf("{} candidates (by damage delta)", &[&list.len()])
        };
        panel = panel.child(
            div()
                .mt_1()
                .pt_1()
                .border_t_1()
                .border_color(th.line_0)
                .text_color(th.ramp_3)
                .font_family(FONT)
                .text_size(px(11.0))
                .child(SharedString::from(progress)),
        );
        panel = panel.child(action_btn(cx, th, "gem-cand-cancel".into(), ui::t("Close list"), |app, _| {
            app.cancel_support_cand();
        }));

        let mut list_box = div()
            .id("gem-cand-list")
            .flex()
            .flex_col()
            .gap_1()
            .max_h(px(280.0))
            .overflow_y_scroll();
        for (i, c) in list.iter().enumerate() {
            list_box = list_box.child(cand_row(
                th,
                cx,
                game,
                group,
                mode_opt.as_ref().unwrap(),
                c,
                i,
                main_lvl,
            ));
        }
        panel = panel.child(list_box);
    }

    panel.into_any_element()
}

fn cand_row(
    th: &Theme,
    cx: &mut Context<ExileApp>,
    game: &str,
    group: i64,
    mode: &SupportCandMode,
    c: &SupportCandView,
    i: usize,
    main_lvl: i64,
) -> AnyElement {
    let delta_col = if c.delta > 0.5 {
        th.c_gem
    } else if c.delta < -0.5 {
        th.bad
    } else {
        th.ramp_3
    };
    let name = c.name.clone();
    let geid = c.granted_effect_id.clone();
    let level = cand_level(c, main_lvl);
    let mode = mode.clone();
    let tip_contrib = GemTipContrib {
        header: match &mode {
            SupportCandMode::Add { .. } => ui::t("If selected:").to_string(),
            SupportCandMode::Swap { .. } => ui::t("If swapped in:").to_string(),
        },
        state: cand_contrib(c),
    };
    let tip_game = game.to_string();
    let tip_name = name.clone();
    div()
        .id(SharedString::from(format!("gem-cand-{group}-{i}")))
        .tooltip(move |_w, app| {
            let t = GemTip::cached(&tip_game, &tip_name, level, true)
                .with_contrib(Some(tip_contrib.clone()));
            app.new(|_| t).into()
        })
        .flex()
        .items_center()
        .gap_2()
        .px_1()
        .py_0p5()
        .rounded_xs()
        .cursor_pointer()
        .hover(|s| s.bg(th.surface_hover))
        .child(
            div()
                .flex_1()
                .text_color(if c.compatible { th.fg_0 } else { th.ramp_3 })
                .font_family(FONT)
                .text_size(px(12.0))
                .child(SharedString::from(name.clone())),
        )
        .child(
            div()
                .text_color(delta_col)
                .font_family(FONT)
                .text_size(px(11.0))
                .child(SharedString::from(fmt_delta(c.delta, c.pct))),
        )
        .on_click(cx.listener(move |app, _, _, cx| {
            let game = crate::auth::game();
            let name = name.clone();
            let geid = geid.clone();
            let mode = mode.clone();
            app.apply_edit(cx, move |conn, ch| match mode {
                SupportCandMode::Add { group } => {
                    core::build_edit::add_support(conn, &game, ch, group, &name, &geid, level, 0)
                        .map(|_| ())
                }
                SupportCandMode::Swap { group, position } => core::build_edit::swap_support(
                    conn, &game, ch, group, position, &name, &geid, level, 0,
                )
                .map(|_| ()),
            });
            app.cancel_support_cand();
        }))
        .into_any_element()
}

pub fn render(
    th: &Theme,
    game: &str,
    active: Option<String>,
    selected: Option<(i64, i64)>,
    calc: &CalcLoad,
    cand: &SupportCandState,
    has_snap: bool,
    swap_selects: &HashMap<String, Entity<Select>>,
    groups: &[GemGroup],
    gem_ico_map: &HashMap<String, String>,
    sets: &[(String, bool)],
    colors: &HashMap<String, i64>,
    gem_effects: &HashMap<String, Vec<(i64, String, bool)>>,
    row_info: &HashMap<String, SupportRowInfo>,
    cx: &mut Context<ExileApp>,
) -> AnyElement {
    // ── Coluna esquerda: pilha de skills ───────────────────────────────────
    // Cabeçalho fixo (título + selector Default/Duplicar): fica no topo; só a
    // lista de skills por baixo faz scroll.
    let left_head = div()
        .flex()
        .flex_col()
        .gap_2()
        .px_3()
        .pt_3()
        .pb_2()
        .border_b_1()
        .border_color(th.line_0)
        .child(div().text_color(th.c_rare).font_family(FONT).text_size(px(20.0)).child(ui::t("Gems")))
        .child(crate::items_screen::set_bar(th, sets, cx));
    let mut left = div()
        .id("gems-list")
        .flex()
        .flex_col()
        .gap_2()
        .p_3()
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .font_family(FONT)
        .text_color(th.fg_0);

    if active.is_none() {
        left = left.child(
            div()
                .text_color(th.ramp_3)
                .text_size(px(12.0))
                .child(ui::t("Open a build in the Builds tab.")),
        );
    } else if groups.is_empty() {
        left = left.child(
            div()
                .text_color(th.ramp_3)
                .text_size(px(12.0))
                .child(ui::t("No imported skills.")),
        );
    }

    for (i, g) in groups.iter().enumerate() {
        let Some(main) = g.main() else { continue };
        let (group, pos, lvl, qual) = (main.group, main.position, main.level, main.quality);
        // Só os níveis que a game DB tem para a gem.
        let levels = main.granted_effect_id.as_deref().map(|id| stored_levels(game, id)).unwrap_or_default();
        let (lvl_down, lvl_up) =
            (core::calc::skills::step_level(&levels, lvl, false), core::calc::skills::step_level(&levels, lvl, true));
        let active_pos = g.active_position;
        let is_sel = selected == Some((group, active_pos));
        // Só supports reais (`support=true`) — nunca outras activas do socket-group.
        let supports: Vec<&GemView> = g.supports().collect();
        let supports_owned: Vec<GemView> = supports.iter().map(|s| (*s).clone()).collect();
        let main_owned = main.clone();

        // Linha 1: ícone + nome (hover no nome mantém-se; select vai no card).
        let line1 = div()
            .flex()
            .items_center()
            .gap_2()
            .child(with_gem_tip(
                format!("gt-main-{i}"),
                gem_ico(
                    th,
                    &main.name,
                    gem_ico_map.get(&main.name).map(String::as_str),
                    30.0,
                    main.granted_effect_id
                        .as_ref()
                        .and_then(|g| colors.get(g))
                        .map(|c| attr_color(th, Some(*c)))
                        .unwrap_or(th.c_gem),
                ),
                game.to_string(),
                main.name.clone(),
                lvl,
                qual,
                false,
                main.corrupted,
                None,
            ))
            .child(
                div()
                    .id(SharedString::from(format!("gem-name-{i}")))
                    .flex_1()
                    .hover(|s| s.text_color(th.c_rare))
                    .text_color(if is_sel { th.c_rare } else { th.fg_0 })
                    .font_family(FONT)
                    .text_size(px(15.0))
                    .when(main.corrupted, |d| d.text_color(th.bad))
                    .child(SharedString::from(main.name.clone())),
            );

        // Linha 2: nível + qualidade (editáveis) — cliques próprios, sem select.
        let line2 = div()
            .flex()
            .items_center()
            .gap_1()
            .child(
                div()
                    .text_color(th.ramp_3)
                    .font_family(FONT)
                    .text_size(px(11.0))
                    .child(ui::t("Lv")),
            )
            .child(stepper(
                cx,
                th,
                format!("gl-{i}-"),
                group,
                pos,
                true,
                lvl_down,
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
                lvl_up,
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

        // Linha 3 (gems Vaal do PoE1): "Enable <efeito>" como no SkillsTab do
        // PoB (`enableGlobal1/2`); grava em `character_gem_effects`.
        let line3 = main.granted_effect_id.as_ref().and_then(|gid| gem_effects.get(gid).map(|e| (gid.clone(), e.clone()))).map(|(gid, effects)| {
            let mut row = div().flex().flex_wrap().items_center().gap_3();
            for (n, ename, on) in effects {
                let gid = gid.clone();
                row = row.child(
                    div()
                        .id(SharedString::from(format!("gem-eff-{i}-{n}")))
                        .child(ui::checkbox(th, on, Some(ui::tf("Enable {}", &[&ename]))))
                        .on_click(cx.listener(move |app, _, _, cx| {
                            cx.stop_propagation();
                            let (game, gid) = (crate::auth::game(), gid.clone());
                            app.apply_edit(cx, move |c, ch| core::build_edit::set_gem_effect(c, &game, ch, &gid, n, !on));
                        })),
                );
            }
            row
        });

        // Card inteiro clicável → abre detalhes (steppers/tooltips/selects têm o seu clique).
        let mut card = div()
            .id(SharedString::from(format!("gem-card-{i}")))
            .flex()
            .flex_col()
            .gap_1()
            .p_2()
            .bg(th.surface_card)
            .border_1()
            .border_color(if is_sel { th.focus } else { th.line_1 })
            .rounded_sm()
            .cursor_pointer()
            .hover(|s| s.border_color(th.focus))
            .on_click(cx.listener({
                let name = active.clone();
                move |app, _, _, cx| {
                    app.selected_skill = Some((group, active_pos));
                    app.support_swap_selects_fp.clear();
                    if !matches!(app.calc_load, CalcLoad::Done(_)) {
                        if let Some(n) = name.clone() {
                            app.start_calc(n, cx);
                        }
                    }
                    cx.notify();
                }
            }))
            .child(line1)
            .child(line2)
            .children(line3);

        // Linha 3: ícones dos supports — clique abre select de troca (não trata activas).
        if !supports.is_empty() {
            let mut strip = div().flex().flex_wrap().gap_1();
            for (j, s) in supports.into_iter().enumerate() {
                let nm = s.name.clone();
                let url = gem_ico_map.get(&nm).map(String::as_str);
                // Borda na cor do atributo (STR/DEX/INT); corrompida = vermelho de erro.
                let attr = attr_color(th, s.granted_effect_id.as_ref().and_then(|g| colors.get(g)).copied());
                let bcol = if s.corrupted { th.bad } else { attr };
                let ico = gem_ico(th, &nm, url, 24.0, bcol);
                let tip = with_gem_tip(
                    format!("gt-{i}-{j}"),
                    ico,
                    game.to_string(),
                    nm,
                    s.level,
                    s.quality,
                    true,
                    s.corrupted,
                    None,
                );
                let spos = s.position;
                let main_c = main_owned.clone();
                let supports_c = supports_owned.clone();
                strip = strip.child(
                    div()
                        .id(SharedString::from(format!("gem-sup-ico-{i}-{j}")))
                        .cursor_pointer()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |app, _, _, cx| {
                                app.selected_skill = Some((group, active_pos));
                                app.support_swap_selects_fp.clear();
                                ensure_swap_scan(
                                    app,
                                    group,
                                    spos,
                                    Some(&main_c),
                                    &supports_c,
                                    cx,
                                );
                                cx.notify();
                            }),
                        )
                        .child(tip),
                );
            }
            card = card.child(strip);
        }
        left = left.child(card);
    }

    // ── Coluna direita: edição + detalhe de dano ───────────────────────────
    let right_body: AnyElement = if active.is_none() {
        div().into_any_element()
    } else if let Some((group, active_position)) = selected {
        let skill_name = groups
            .iter()
            .find(|x| x.group == group && x.active_position == active_position)
            .and_then(|x| x.main())
            .map(|m| m.name.clone());
        let mut col = div()
            .id("gems-right")
            .flex()
            .flex_col()
            .gap_1()
            .p_1()
            .h_full()
            .overflow_y_scroll();
        col = col.child(edit_panel(
            th,
            game,
            group,
            active_position,
            &groups,
            cand,
            has_snap,
            swap_selects,
            colors,
            row_info,
            cx,
        ));
        let detail = match calc {
            CalcLoad::Done(r) => skill_detail(th, r, group, skill_name.as_deref()),
            CalcLoad::Calculating(n) => div()
                .p_3()
                .text_color(th.ramp_3)
                .font_family(FONT)
                .text_size(px(12.0))
                .child(SharedString::from(ui::tf("Calculating {}…", &[&n])))
                .into_any_element(),
            CalcLoad::Err(e) => div()
                .p_3()
                .text_color(th.bad)
                .font_family(FONT)
                .text_size(px(12.0))
                .child(SharedString::from(ui::i18n::tr(e)))
                .into_any_element(),
            _ => div()
                .p_3()
                .text_color(th.ramp_3)
                .font_family(FONT)
                .text_size(px(12.0))
                .child(ui::t("Preparing calculation…"))
                .into_any_element(),
        };
        col.child(detail).into_any_element()
    } else {
        div()
            .p_3()
            .text_color(th.ramp_3)
            .font_family(FONT)
            .text_size(px(13.0))
            .child(ui::t("Click a skill to see its damage calculation."))
            .into_any_element()
    };

    // `min_w_0`: sem ele, o mínimo do item flex é a largura min-content do
    // detalhe (um texto longo mede-se como uma linha só) e o painel sai da
    // janela em vez de encolher e fazer wrap.
    let right = div().flex_1().min_w_0().h_full().overflow_hidden().child(right_body);

    div()
        .id("gems-screen")
        .flex()
        .size_full()
        .child(
            div()
                .flex()
                .flex_col()
                .w(px(330.0))
                .flex_shrink_0()
                .h_full()
                .border_r_1()
                .border_color(th.border_subtle)
                .font_family(FONT)
                .text_color(th.fg_0)
                .child(left_head)
                .child(left),
        )
        .child(right)
        .into_any_element()
}
