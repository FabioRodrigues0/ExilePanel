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

use core::calc::{skills::SkillOut, CalcResult};
use gpui::{div, prelude::*, px, AnyElement, Hsla};
use ui::theme::Theme;
use ui::FONT;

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

    // GEAR (interativo, vem de fora).
    root = root
        .child(section_heading(th, "EQUIPAMENTO"))
        .child(card_wrap(th, gear));

    // SKILLS (interativo, vem de fora).
    root = root
        .child(section_heading(th, "SKILLS"))
        .child(skills_card);

    if let Some(def) = defences_card(th, r) {
        root = root.child(section_heading(th, "DEFESAS")).child(def);
    }

    root.into_any_element()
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
                    .child(format!("Nv {} · {}{}", r.level, r.class, asc)),
            ),
    );

    // Linha 2: DPS grande da skill principal + badge.
    if let Some((sk, label, val)) = main_skill(r, main_group) {
        let mut dps_row = div()
            .flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .text_color(th.c_rare)
                    .font_family(FONT)
                    .text_size(px(34.0))
                    .child(fmt_num(val)),
            )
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
                .child("Dano por tipo"),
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
        ("TotalEHP", "Effective HP", th.fg_0),
        ("Life", "Life", th.c_life),
        ("EnergyShield", "Energy Shield", th.c_es),
        ("Mana", "Mana", th.c_mana),
    ];
    let mut row = div().flex().flex_wrap().gap_2();
    for (key, label, color) in specs {
        if let Some(st) = r.stats.get(*key) {
            row = row.child(stat_tile(th, label, fmt_num(st.value), *color));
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
            row = row.child(resist_tile(th, label, st.value, max_val, *color));
        }
    }
    has.then(|| row.into_any_element())
}

/// OLLAMA: card de defesas (mitigação). NÃO repete Life/ES/Mana (esses estão
/// no topo). `None` se nenhuma stat existir.
fn defences_card(th: &Theme, r: &CalcResult) -> Option<AnyElement> {
    let specs: &[(&str, &str, Hsla, bool)] = &[
        ("Armour", "Armadura", th.ramp_1, false),
        ("Evasion", "Evasão", th.ok, false),
        ("Block", "Bloqueio", th.c_rare, true),
        ("SpellBlock", "Bloq. Feitiço", th.c_rare, true),
        ("SpellSuppressionChance", "Supressão", th.c_magic, true),
        ("Ward", "Ward", th.c_magic, false),
        ("Spirit", "Spirit", th.c_currency, false),
        ("PhysicalDamageReduction", "Red. Físico", th.ramp_1, true),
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
            grid = grid.child(stat_tile(th, label, val, *color));
        }
    }
    has.then(|| grid.into_any_element())
}

/// Envolve um elemento interativo (gear) num card com fundo/borda.
fn card_wrap(th: &Theme, inner: AnyElement) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .p_2()
        .bg(th.bg_1)
        .border_1()
        .border_color(th.line_1)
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
        .into_any_element()
}

fn resist_tile(th: &Theme, label: &str, value: f64, max: Option<f64>, base_color: Hsla) -> AnyElement {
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
        .into_any_element()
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
