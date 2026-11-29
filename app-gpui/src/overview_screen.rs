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

use core::build_view::ItemView;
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
    items: &[ItemView],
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

    // GEAR (interativo, vem de fora): boneco com o tamanho da grelha (não
    // estica na horizontal) + lista dos items equipados ao lado, como o
    // `equip-layout` do Tauri.
    root = root
        .child(section_heading(th, "EQUIPAMENTO"))
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_start()
                .gap_3()
                .child(inventory_card(th, gear))
                .child(equip_list(th, items)),
        );

    // SKILLS (interativo, vem de fora).
    root = root
        .child(section_heading(th, "SKILLS"))
        .child(skills_card);

    if let Some(def) = defences_card(th, r) {
        root = root.child(section_heading(th, "DEFESAS")).child(def);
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
                    .child(format!("Nv {} · {}{}", r.level, r.class, asc)),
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

/// Ordem/rótulo dos slots na lista de equipamento.
const SLOT_ORDER: &[(&str, &str)] = &[
    ("Weapon", "Arma"),
    ("Offhand", "Secundária"),
    ("Helm", "Elmo"),
    ("BodyArmour", "Peito"),
    ("Gloves", "Luvas"),
    ("Boots", "Botas"),
    ("Belt", "Cinto"),
    ("Amulet", "Amuleto"),
    ("Ring", "Anel E"),
    ("Ring2", "Anel D"),
    ("Ring3", "Anel 3"),
    ("Weapon2", "Arma (II)"),
    ("Offhand2", "Sec. (II)"),
];

fn slot_rank(slot: &str) -> usize {
    SLOT_ORDER
        .iter()
        .position(|(s, _)| *s == slot)
        .unwrap_or(SLOT_ORDER.len())
}

fn slot_label(it: &ItemView) -> String {
    let slot = it.slot.as_deref().unwrap_or("?");
    if let Some((_, l)) = SLOT_ORDER.iter().find(|(s, _)| *s == slot) {
        return (*l).to_string();
    }
    let charm = it.base_type.as_deref().is_some_and(|b| b.trim().ends_with("Charm"));
    match slot {
        "Flask" if charm => format!("Charm {}", it.x.unwrap_or(0) + 1),
        "Flask" => format!("Frasco {}", it.x.unwrap_or(0) + 1),
        s if s.starts_with("Incursion") => "Viscera".to_string(),
        s => s.to_string(),
    }
}

/// Lista compacta dos items equipados (slot · nome por raridade · base), ao
/// lado do boneco — mesma ideia do `equip-list` do Tauri. Pura (sem `cx`).
fn equip_list(th: &Theme, items: &[ItemView]) -> AnyElement {
    let mut eq: Vec<&ItemView> = items.iter().filter(|i| i.container == "equipment").collect();
    eq.sort_by_key(|i| {
        let s = i.slot.as_deref().unwrap_or("");
        let flask = (s == "Flask") as usize;
        (flask, slot_rank(s), i.x.unwrap_or(0))
    });
    let mut list = div()
        .flex_1()
        .min_w(px(280.0))
        .max_w(px(560.0))
        .flex()
        .flex_col()
        .py_1()
        .bg(th.bg_1)
        .border_1()
        .border_color(th.line_1)
        .rounded_sm();
    if eq.is_empty() {
        return list
            .px_3()
            .text_color(th.ramp_3)
            .font_family(FONT)
            .text_size(px(12.0))
            .child("Sem equipamento.")
            .into_any_element();
    }
    let mut last_flask = false;
    for it in eq {
        let is_flask = it.slot.as_deref() == Some("Flask");
        if is_flask && !last_flask {
            list = list.child(
                div()
                    .px_3()
                    .pt_2()
                    .pb_0p5()
                    .text_color(th.ramp_3)
                    .font_family(FONT)
                    .text_size(px(10.0))
                    .child("FRASCOS E CHARMS"),
            );
        }
        last_flask = is_flask;
        let rarity = it.rarity.as_deref().unwrap_or("normal");
        let name = it
            .name
            .clone()
            .filter(|n| !n.is_empty())
            .or_else(|| it.base_type.clone())
            .unwrap_or_else(|| "?".into());
        let base = it
            .base_type
            .clone()
            .filter(|b| it.name.as_deref().is_some_and(|n| !n.is_empty() && n != b));
        let mut row = div()
            .flex()
            .items_baseline()
            .gap_3()
            .px_3()
            .py_0p5()
            .child(
                div()
                    .w(px(78.0))
                    .flex_shrink_0()
                    .text_color(th.ramp_3)
                    .font_family(FONT)
                    .text_size(px(11.0))
                    .child(slot_label(it)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(th.rarity(rarity))
                    .font_family(FONT)
                    .text_size(px(12.5))
                    .child(name),
            );
        if let Some(b) = base {
            row = row.child(
                div()
                    .flex_shrink_0()
                    .text_color(th.ramp_3)
                    .font_family(FONT)
                    .text_size(px(11.0))
                    .child(b),
            );
        }
        list = list.child(row);
    }
    list.into_any_element()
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
