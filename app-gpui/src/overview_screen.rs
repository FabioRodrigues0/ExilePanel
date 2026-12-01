//! Ecrã Overview — resumo estilo PoB Redux da personagem ativa.
//!
//! ESTRUTURA (de cima p/ baixo), inspirada no painel do PoB Redux:
//!   1. Header       — nome/nível/classe + DPS grande da skill principal + badge.
//!   2. OFENSIVA     — hit + dano por tipo da skill principal (se disponível).
//!   3. Stat row     — Effective HP · Life · Energy Shield · Mana (4 tiles).
//!   4. Resistências — Fire/Cold/Lightning/Chaos (vermelho se abaixo do cap).
//!   5. GEAR         — boneco de equipamento (reutilizado do ecrã Items).
//!   6. SKILLS       — lista de skills; só a principal mostra o dano (clicável).
//!   7. DEFESAS      — armour/evasion/block/supress/etc (mitigação).
//!
//! `render` é PURO: recebe `gear` e `skills_card` já construídos (interativos,
//! vêm do main.rs onde há `cx`). As funções de card deste ficheiro NÃO usam `cx`
//! e são seguras de afinar isoladamente (alvo do polish).
use std::collections::HashMap;

use core::calc::{skills::SkillOut, CalcResult, Stat};
use gpui::{div, prelude::*, px, AnyElement, Hsla, SharedString};
use ui::theme::Theme;
use ui::{stat_breakdown, stat_breakdown_tooltip, BreakdownRow, FONT};

/// Uma linha de skill agregada por grupo de socket (p/ a lista clicável e p/
/// resolver qual é a principal). `dps` é a melhor métrica de dano disponível.
pub struct SkillRow {
    pub group: i64,
    pub name: String,
    pub level: i64,
    pub kind: String,
    pub dps_label: &'static str,
    pub dps: f64,
}

/// Skills únicas por NOME (fica a de maior dano de cada nome), ordenadas por
/// dano desc. Usado tanto pela lista clicável (main.rs) como internamente.
pub fn unique_skills(r: &CalcResult) -> Vec<SkillRow> {
    let mut by_name: HashMap<&str, SkillRow> = HashMap::new();
    for sk in &r.skills {
        let Some((kind, val)) = skill_dps_stat(sk) else {
            continue;
        };
        let keep = match by_name.get(sk.name.as_str()) {
            Some(cur) => val > cur.dps,
            None => true,
        };
        if keep {
            by_name.insert(
                sk.name.as_str(),
                SkillRow {
                    group: sk.group,
                    name: sk.name.clone(),
                    level: sk.level,
                    kind: sk.kind.clone(),
                    dps_label: kind,
                    dps: val,
                },
            );
        }
    }
    let mut ranked: Vec<SkillRow> = by_name.into_values().collect();
    ranked.sort_by(|a, b| b.dps.total_cmp(&a.dps));
    ranked
}

/// Resolve o grupo da skill principal: a seleção do user se existir e ainda
/// estiver presente; senão a de maior dano. `None` só se não houver skills.
pub fn resolve_main_group(r: &CalcResult, selected: Option<i64>) -> Option<i64> {
    let skills = unique_skills(r);
    if let Some(sel) = selected {
        if skills.iter().any(|s| s.group == sel) {
            return Some(sel);
        }
    }
    skills.first().map(|s| s.group)
}

/// Como `resolve_main_group`, mas a partir da preferência GRAVADA
/// `(grupo, nome)`: o grupo pode mudar entre imports (gems reordenadas), por
/// isso procura primeiro o mesmo nome no mesmo grupo, depois o nome em
/// qualquer grupo, e só depois o grupo sozinho. Sem match → maior dano.
pub fn resolve_main_pref(r: &CalcResult, pref: Option<(i64, &str)>) -> Option<i64> {
    let skills = unique_skills(r);
    if let Some((g, name)) = pref {
        if let Some(s) = skills.iter().find(|s| s.group == g && s.name == name) {
            return Some(s.group);
        }
        if !name.is_empty() {
            if let Some(s) = skills.iter().find(|s| s.name == name) {
                return Some(s.group);
            }
        }
        if name.is_empty() {
            return resolve_main_group(r, Some(g));
        }
    }
    skills.first().map(|s| s.group)
}

/// `(grupo, nome, part)` da skill principal p/ os cálculos de delta/power
/// (o mesmo `SkillRef` que o core espera). `None` se não houver skills.
pub fn main_skill_ref(
    r: &CalcResult,
    main_group: Option<i64>,
) -> Option<(i64, String, Option<String>)> {
    main_skill(r, main_group).map(|(sk, _, _)| (sk.group, sk.name.clone(), sk.part.clone()))
}

/// A skill principal resolvida (p/ o header). `None` se não houver dano.
fn main_skill<'a>(r: &'a CalcResult, main_group: Option<i64>) -> Option<(&'a SkillOut, &'static str, f64)> {
    let group = main_group?;
    // Dentro do grupo principal, a variante de maior dano (part/statSet).
    r.skills
        .iter()
        .filter(|sk| sk.group == group)
        .filter_map(|sk| skill_dps_stat(sk).map(|(k, v)| (sk, k, v)))
        .max_by(|a, b| a.2.total_cmp(&b.2))
}

pub fn render(
    th: &Theme,
    r: &CalcResult,
    main_group: Option<i64>,
    gear: AnyElement,
    skills_card: AnyElement,
) -> AnyElement {
    let mut root = div()
        .id("overview-screen")
        .relative()
        .flex()
        .flex_col()
        .gap_3()
        .p_3()
        .size_full()
        .overflow_y_scroll()
        .font_family(FONT)
        .text_color(th.fg_0);

    root = root.child(header_card(th, r, main_group));
    if let Some(off) = offensive_card(th, r, main_group) {
        root = root.child(off);
    }
    root = root.child(top_stat_row(th, r));
    if let Some(res) = resist_row(th, r) {
        root = root.child(res);
    }

    // GEAR (interativo, vem de fora): só as artes (boneco), numa moldura com
    // o tamanho da grelha — não estica na horizontal.
    root = root
        .child(section_heading(th, ui::t("EQUIPMENT")))
        .child(div().flex().items_start().child(inventory_card(th, gear)));

    // SKILLS (interativo, vem de fora).
    root = root
        .child(section_heading(th, "SKILLS"))
        .child(skills_card);

    if let Some(def) = defences_card(th, r) {
        root = root.child(section_heading(th, ui::t("DEFENCES"))).child(def);
    }

    // Debug (screenshots sem input): `EXILEPANEL_DEBUG_STAT_TIP=<stat>` mostra
    // o tooltip de breakdown desse stat fixo no canto superior direito.
    if let Ok(key) = std::env::var("EXILEPANEL_DEBUG_STAT_TIP") {
        let key = key.trim().to_string();
        if let Some(st) = r.stats.get(&key) {
            root = root.child(
                div()
                    .absolute()
                    .top(px(12.0))
                    .right(px(12.0))
                    .child(stat_breakdown(th, &key, &fmt_num(st.value), th.c_rare, &breakdown_rows(st))),
            );
        }
    }

    root.into_any_element()
}

/// Contribuições do cálculo → linhas do tooltip de breakdown (ui).
pub fn breakdown_rows(st: &Stat) -> Vec<BreakdownRow> {
    st.breakdown
        .iter()
        .filter(|c| c.value != 0.0)
        .map(|c| BreakdownRow {
            kind: c.mod_type.clone().into(),
            source: c.source.clone().into(),
            value: c.value,
        })
        .collect()
}

/// Liga o tooltip de breakdown a um tile (precisa de id único).
fn with_breakdown(
    th: &Theme,
    el: gpui::Div,
    key: &str,
    title: &str,
    value: String,
    accent: Hsla,
    st: Option<&Stat>,
) -> AnyElement {
    let Some(st) = st else {
        return el.into_any_element();
    };
    let title = if title == key {
        title.to_string()
    } else {
        format!("{title} ({key})")
    };
    el.id(SharedString::from(format!("ov-stat-{key}")))
        .cursor_default()
        .hover(|s| s.border_color(th.line_2))
        .tooltip(stat_breakdown_tooltip(th.clone(), title, value, accent, breakdown_rows(st)))
        .into_any_element()
}

// ─── Cards puros (afináveis isoladamente) ────────────────────────────────────

/// OLLAMA: afina p/ ficar como o header do PoB Redux (retrato à esquerda,
/// nome grande, DPS gigante com badge da skill principal, sub-linha cinzenta).
fn header_card(th: &Theme, r: &CalcResult, main_group: Option<i64>) -> AnyElement {
    let asc = r
        .ascendancy
        .as_ref()
        .filter(|a| !a.is_empty())
        .map(|a| format!(" · {a}"))
        .unwrap_or_default();

    let mut col = div().flex().flex_col().gap_1();

    // Linha 1: nome + nível/classe.
    col = col.child(
        div()
            .flex()
            .items_baseline()
            .gap_2()
            .child(
                div()
                    .text_color(th.c_rare)
                    .font_family(FONT)
                    .text_size(px(24.0))
                    .child(r.character.clone()),
            )
            .child(
                div()
                    .text_color(th.ramp_2)
                    .font_family(FONT)
                    .text_size(px(12.0))
                    .child(ui::tf("Lv {} · {}{}", &[&r.level, &r.class, &asc])),
            ),
    );

    // Linha 2: DPS grande da skill principal + badge.
    if let Some((sk, label, val)) = main_skill(r, main_group) {
        let mut dps_row = div()
            .flex()
            .items_center()
            .gap_2()
            .child({
                let num = div()
                    .text_color(th.c_rare)
                    .font_family(FONT)
                    .text_size(px(34.0))
                    .child(fmt_num(val));
                match sk.stats.get(label) {
                    Some(st) => num
                        .id("ov-main-dps")
                        .cursor_default()
                        .tooltip(stat_breakdown_tooltip(
                            th.clone(),
                            format!("{} · {label}", sk.name),
                            fmt_num(val),
                            th.c_rare,
                            breakdown_rows(st),
                        ))
                        .into_any_element(),
                    None => num.into_any_element(),
                }
            })
            .child(
                div()
                    .text_color(th.ramp_2)
                    .font_family(FONT)
                    .text_size(px(13.0))
                    .child("DPS"),
            )
            .child(
                // Badge da skill principal.
                div()
                    .px_2()
                    .py_0p5()
                    .rounded_sm()
                    .bg(th.bg_2)
                    .border_1()
                    .border_color(th.line_1)
                    .text_color(th.c_magic)
                    .font_family(FONT)
                    .text_size(px(11.0))
                    .child(sk.name.clone()),
            );
        col = col.child(dps_row.flex_wrap());

        // Sub-linha: ritmo · crit · hit (só o que existir).
        let mut parts: Vec<String> = Vec::new();
        if let Some(st) = sk.stats.get("Speed").or_else(|| sk.stats.get("AttackRate")) {
            parts.push(format!("{:.2}/s", st.value));
        }
        if let Some(st) = sk.stats.get("CritMultiplier") {
            parts.push(format!("{:.0}% crit multi", st.value));
        } else if let Some(st) = sk.stats.get("CritChance") {
            parts.push(format!("{:.2}% crit", st.value));
        }
        if let Some(st) = sk.stats.get("HitChance") {
            parts.push(format!("{:.0}% hit", st.value));
        }
        if !parts.is_empty() {
            col = col.child(
                div()
                    .text_color(th.ramp_3)
                    .font_family(FONT)
                    .text_size(px(11.0))
                    .child(parts.join(" · ")),
            );
        }
    }

    div()
        .flex()
        .flex_col()
        .gap_1()
        .px_3()
        .py_2()
        .bg(th.bg_1)
        .border_1()
        .border_color(th.line_1)
        .rounded_sm()
        .child(col)
        .into_any_element()
}

/// OLLAMA: card ofensivo — hit + dano por tipo da skill principal.
/// `None` se não houver skill de dano nem dados de dano por tipo.
fn offensive_card(th: &Theme, r: &CalcResult, main_group: Option<i64>) -> Option<AnyElement> {
    let Some((sk, _label, _val)) = main_skill(r, main_group) else {
        return None;
    };

    let mut col = div().flex().flex_col().gap_1();

    // Sub-linha: ritmo · crit · hit (só o que existir).
    let mut parts: Vec<String> = Vec::new();
    if let Some(st) = sk.stats.get("Speed").or_else(|| sk.stats.get("AttackRate")) {
        parts.push(format!("{:.2}/s", st.value));
    }
    if let Some(st) = sk.stats.get("CritMultiplier") {
        parts.push(format!("{:.0}% crit multi", st.value));
    } else if let Some(st) = sk.stats.get("CritChance") {
        parts.push(format!("{:.2}% crit", st.value));
    }
    if let Some(st) = sk.stats.get("HitChance") {
        parts.push(format!("{:.0}% hit", st.value));
    }
    if !parts.is_empty() {
        col = col.child(
            div()
                .text_color(th.ramp_3)
                .font_family(FONT)
                .text_size(px(11.0))
                .child(parts.join(" · ")),
        );
    }

    // Dano por tipo (Physical/Fire/Cold/Lightning/Chaos).
    if !sk.damage.is_empty() {
        col = col.child(
            div()
                .text_color(th.ramp_2)
                .font_family(FONT)
                .text_size(px(11.0))
                .child(ui::t("Damage by type")),
        );
        let mut dmg_row = div().flex().flex_wrap().gap_2();
        for dmg in &sk.damage {
            let color = dmg_type_color(th, &dmg.damage_type);
            dmg_row = dmg_row.child(
                div().flex().flex_col().gap_0p5()
                    .px_2()
                    .py_1p5()
                    .bg(th.bg_2)
                    .border_1()
                    .border_color(th.line_1)
                    .rounded_sm()
                    .child(
                        div()
                            .text_color(th.ramp_3)
                            .font_family(FONT)
                            .text_size(px(10.0))
                            .child(dmg.damage_type.clone()),
                    )
                    .child(
                        div()
                            .text_color(color)
                            .font_family(FONT)
                            .text_size(px(14.0))
                            .child(format!("{}–{}", fmt_num(dmg.min), fmt_num(dmg.max))),
                    ),
            );
        }
        col = col.child(dmg_row);
    }

    // Se não há nada para mostrar, retorna None.
    if parts.is_empty() && sk.damage.is_empty() {
        return None;
    }

    Some(
        div()
            .flex()
            .flex_col()
            .gap_1()
            .px_3()
            .py_2()
            .bg(th.bg_1)
            .border_1()
            .border_color(th.line_1)
            .rounded_sm()
            .child(col)
            .into_any_element(),
    )
}

/// OLLAMA: fila de topo = Effective HP · Life · Energy Shield · Mana (4 tiles
/// lado a lado, como no PoB Redux). Mostra só os que existem.
fn top_stat_row(th: &Theme, r: &CalcResult) -> AnyElement {
    let specs: &[(&str, &str, Hsla)] = &[
        ("TotalEHP", ui::t("Effective HP"), th.fg_0),
        ("Life", "Life", th.c_life),
        ("EnergyShield", "Energy Shield", th.c_es),
        ("Mana", "Mana", th.c_mana),
    ];
    let mut row = div().flex().flex_wrap().gap_2();
    for (key, label, color) in specs {
        if let Some(st) = r.stats.get(*key) {
            row = row.child(stat_tile_bd(th, key, label, fmt_num(st.value), *color, Some(st)));
        }
    }
    row.into_any_element()
}

/// OLLAMA: linha das 4 resistências. `None` se nenhuma existir.
fn resist_row(th: &Theme, r: &CalcResult) -> Option<AnyElement> {
    let specs: &[(&str, &str, &str, Hsla)] = &[
        ("Fire", "FireResist", "FireResistMax", th.c_fire),
        ("Cold", "ColdResist", "ColdResistMax", th.c_cold),
        ("Lightning", "LightningResist", "LightningResistMax", th.c_lightning),
        ("Chaos", "ChaosResist", "ChaosResistMax", th.c_chaos),
    ];
    let mut row = div().flex().flex_wrap().gap_2();
    let mut has = false;
    for (label, key, max_key, color) in specs {
        if let Some(st) = r.stats.get(*key) {
            has = true;
            let max_val = r.stats.get(*max_key).map(|m| m.value);
            let tile = resist_tile_div(th, label, st.value, max_val, *color);
            row = row.child(with_breakdown(
                th,
                tile,
                key,
                label,
                format!("{:.0}%", st.value),
                *color,
                Some(st),
            ));
        }
    }
    has.then(|| row.into_any_element())
}

/// OLLAMA: card de defesas (mitigação). NÃO repete Life/ES/Mana (esses estão
/// no topo). `None` se nenhuma stat existir.
fn defences_card(th: &Theme, r: &CalcResult) -> Option<AnyElement> {
    let specs: &[(&str, &str, Hsla, bool)] = &[
        ("Armour", ui::t("Armour"), th.ramp_1, false),
        ("Evasion", ui::t("Evasion"), th.ok, false),
        ("Block", ui::t("Block"), th.c_rare, true),
        ("SpellBlock", ui::t("Spell block"), th.c_rare, true),
        ("SpellSuppressionChance", ui::t("Suppression"), th.c_magic, true),
        ("Ward", "Ward", th.c_magic, false),
        ("Spirit", "Spirit", th.c_currency, false),
        ("PhysicalDamageReduction", ui::t("Phys. red."), th.ramp_1, true),
    ];
    let mut grid = div().flex().flex_wrap().gap_2();
    let mut has = false;
    for (key, label, color, is_pct) in specs {
        if let Some(st) = r.stats.get(*key) {
            has = true;
            let val = if *is_pct {
                format!("{}%", fmt_num(st.value))
            } else {
                fmt_num(st.value)
            };
            grid = grid.child(stat_tile_bd(th, key, label, val, *color, Some(st)));
        }
    }
    has.then(|| grid.into_any_element())
}

/// Moldura do boneco de equipamento: largura = grelha (`flex_none`, não
/// estica), fundo escuro e borda quente como o `.poe-inventory` do Tauri.
fn inventory_card(th: &Theme, inner: AnyElement) -> AnyElement {
    let _ = th;
    div()
        .flex_none()
        .flex()
        .flex_col()
        .items_center()
        .px_4()
        .py_3()
        .bg(gpui::rgb(0x100e0b))
        .border_1()
        .border_color(gpui::rgb(0x3d3122))
        .rounded_sm()
        .child(inner)
        .into_any_element()
}


// ─── Tiles / helpers de estilo ───────────────────────────────────────────────

fn section_heading(th: &Theme, title: &str) -> AnyElement {
    div()
        .pt_1()
        .text_color(th.ramp_2)
        .font_family(FONT)
        .text_size(px(11.0))
        .child(title.to_string())
        .into_any_element()
}

pub fn stat_tile(th: &Theme, label: &str, value: String, color: Hsla) -> AnyElement {
    stat_tile_div(th, label, value, color).into_any_element()
}

/// Tile de stat com tooltip de breakdown (de onde vem o valor).
fn stat_tile_bd(
    th: &Theme,
    key: &str,
    label: &str,
    value: String,
    color: Hsla,
    st: Option<&Stat>,
) -> AnyElement {
    let tile = stat_tile_div(th, label, value.clone(), color);
    with_breakdown(th, tile, key, label, value, color, st)
}

fn stat_tile_div(th: &Theme, label: &str, value: String, color: Hsla) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap_0p5()
        .flex_1()
        .min_w(px(108.0))
        .px_3()
        .py_2()
        .bg(th.bg_1)
        .border_1()
        .border_color(th.line_1)
        .rounded_sm()
        .child(
            div()
                .text_color(th.ramp_2)
                .font_family(FONT)
                .text_size(px(11.0))
                .child(label.to_string()),
        )
        .child(
            div()
                .text_color(color)
                .font_family(FONT)
                .text_size(px(18.0))
                .child(value),
        )
}

fn resist_tile_div(th: &Theme, label: &str, value: f64, max: Option<f64>, base_color: Hsla) -> gpui::Div {
    // Vermelho se abaixo do cap (max), senão cor do elemento.
    let val_color = max.map_or(false, |m| value < m).then_some(th.bad).unwrap_or(base_color);
    let mut val_row = div().flex().items_baseline().gap_1().child(
        div()
            .text_color(val_color)
            .font_family(FONT)
            .text_size(px(18.0))
            .child(format!("{:.0}%", value)),
    );
    if let Some(m) = max {
        val_row = val_row.child(
            div()
                .text_color(th.ramp_3)
                .font_family(FONT)
                .text_size(px(11.0))
                .child(format!("/ {:.0}%", m)),
        );
    }
    div()
        .flex()
        .flex_col()
        .gap_0p5()
        .flex_1()
        .min_w(px(96.0))
        .px_3()
        .py_2()
        .bg(th.bg_1)
        .border_1()
        .border_color(th.line_1)
        .rounded_sm()
        .child(
            div()
                .text_color(th.ramp_2)
                .font_family(FONT)
                .text_size(px(11.0))
                .child(label.to_string()),
        )
        .child(val_row)
}

/// Cor para um tipo de dano (Physical/Fire/Cold/Lightning/Chaos).
fn dmg_type_color(th: &Theme, dtype: &str) -> Hsla {
    match dtype {
        "Physical" => th.ramp_1,
        "Fire" => th.c_fire,
        "Cold" => th.c_cold,
        "Lightning" => th.c_lightning,
        "Chaos" => th.c_chaos,
        _ => th.fg_0,
    }
}

fn skill_dps_stat(sk: &SkillOut) -> Option<(&'static str, f64)> {
    for key in [
        "CombinedDPS",
        "EffectiveDPS",
        "AverageDamage",
        "DPS",
        "EffectiveAverageDamage",
    ] {
        if let Some(st) = sk.stats.get(key) {
            if st.value > 0.0 {
                return Some((key, st.value));
            }
        }
    }
    None
}

pub fn fmt_num(v: f64) -> String {
    if !v.is_finite() {
        return "—".to_string();
    }
    let a = v.abs();
    if a >= 1_000_000_000.0 {
        format!("{:.2}B", v / 1_000_000_000.0)
    } else if a >= 1_000_000.0 {
        format!("{:.2}M", v / 1_000_000.0)
    } else if a >= 10_000.0 {
        format!("{:.0}k", v / 1_000.0)
    } else {
        fmt_commas(v.round() as i64)
    }
}

fn fmt_commas(n: i64) -> String {
    let neg = n < 0;
    let s = n.unsigned_abs().to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3 + 1);
    for (i, ch) in s.chars().rev().enumerate() {
        if i > 0 && i % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    if neg {
        out.push('-');
    }
    out.chars().rev().collect()
}
