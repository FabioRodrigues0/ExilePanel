//! Ecrã Overview — resumo estilo PoB Redux da personagem ativa.
//!
//! ESTRUTURA (de cima p/ baixo), inspirada no painel do PoB Redux:
//!   1. Header       — nome/nível/classe + DPS grande da skill principal + badge.
//!   2. OFENSIVA     — hit + dano por tipo da skill principal (se disponível).
//!   3. DEFESAS      — tudo o que é defensivo junto, por grupos:
//!        Effective Hit Pool + Max Hit por tipo · pools (Life/ES/Mana/Ward/
//!        Spirit) · resistências · mitigação (armour/evasion/block/...).
//!   4. EQUIPAMENTO | SKILLS — boneco (reutilizado do ecrã Items) e, ao lado,
//!        a lista de skills (só a principal mostra o dano; clicável).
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
    if let Some(def) = defences_section(th, r) {
        root = root.child(section_heading(th, ui::t("DEFENCES"))).child(def);
    }

    // EQUIPAMENTO (boneco, largura da grelha) e SKILLS lado a lado: a lista
    // ocupa o espaço à direita do boneco; em janelas estreitas passa para baixo.
    let gear_col = div()
        .flex_none()
        .flex()
        .flex_col()
        .gap_3()
        .child(section_heading(th, ui::t("EQUIPMENT")))
        .child(inventory_card(th, gear));
    let skills_col = div()
        .flex_1()
        .min_w(px(300.0))
        .flex()
        .flex_col()
        .gap_3()
        .child(section_heading(th, "SKILLS"))
        .child(skills_card);
    root = root.child(
        div()
            .flex()
            .flex_wrap()
            .items_start()
            .gap_3()
            .child(gear_col)
            .child(skills_col),
    );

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
                // Pisca ao mudar (chave = skill + métrica: trocar de skill
                // principal não conta como mudança do mesmo número).
                let num = div().child(ui::flash_value(
                    th,
                    &format!("dps:{}:{label}", sk.name),
                    val,
                    fmt_num(val),
                    th.c_rare,
                    34.0,
                    true,
                ));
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
                    .bg(th.surface_card_header)
                    .border_1()
                    .border_color(th.border_subtle)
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
        .bg(th.surface_card)
        .border_1()
        .border_color(th.border_subtle)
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
                    .bg(th.surface_card_header)
                    .border_1()
                    .border_color(th.border_subtle)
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
            .bg(th.surface_card)
            .border_1()
            .border_color(th.border_subtle)
            .rounded_sm()
            .child(col)
            .into_any_element(),
    )
}

/// Bloco DEFESAS: todas as stats defensivas juntas, por grupos (sem repetir
/// números). `None` se o cálculo não tiver nenhuma.
fn defences_section(th: &Theme, r: &CalcResult) -> Option<AnyElement> {
    let groups: Vec<(&str, AnyElement)> = [
        (ui::t("Pools"), pools_row(th, r)),
        (ui::t("Effective Hit Pool & Max Hit"), hit_pool_row(th, r)),
        (ui::t("Mitigation & Resistances"), mitigation_resist_row(th, r)),
    ]
    .into_iter()
    .filter_map(|(label, row)| Some((label, row?)))
    .collect();
    if groups.is_empty() {
        return None;
    }
    let mut col = div().flex().flex_col().gap_2();
    for (label, row) in groups {
        col = col.child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_color(th.ramp_3)
                        .font_family(FONT)
                        .text_size(px(10.0))
                        .child(label.to_string()),
                )
                .child(row),
        );
    }
    Some(col.into_any_element())
}

/// Chaves da linha Effective Hit Pool + Max Hit: sempre um Max Hit por tipo
/// (Fire/Cold/Lightning separados mesmo com valores iguais).
const HIT_POOL_KEYS: [&str; 6] = [
    "TotalEHP",
    "PhysicalMaximumHitTaken",
    "FireMaximumHitTaken",
    "ColdMaximumHitTaken",
    "LightningMaximumHitTaken",
    "ChaosMaximumHitTaken",
];

/// As chaves da linha que o cálculo tem, pela ordem de [`HIT_POOL_KEYS`].
fn hit_pool_keys(stats: &HashMap<String, Stat>) -> Vec<&'static str> {
    HIT_POOL_KEYS.iter().copied().filter(|k| stats.contains_key(*k)).collect()
}

/// Effective Hit Pool + Max Hit por tipo (contra o inimigo da Configuração).
fn hit_pool_row(th: &Theme, r: &CalcResult) -> Option<AnyElement> {
    let specs: Vec<(&str, &str, Hsla, bool)> = hit_pool_keys(&r.stats)
        .into_iter()
        .map(|k| {
            let (label, color) = match k {
                "TotalEHP" => (ui::t("Effective Hit Pool"), th.fg_0),
                "PhysicalMaximumHitTaken" => (ui::t("Phys Max Hit"), th.ramp_1),
                "FireMaximumHitTaken" => (ui::t("Fire Max Hit"), th.c_fire),
                "ColdMaximumHitTaken" => (ui::t("Cold Max Hit"), th.c_cold),
                "LightningMaximumHitTaken" => (ui::t("Lightning Max Hit"), th.c_lightning),
                _ => (ui::t("Chaos Max Hit"), th.c_chaos),
            };
            (k, label, color, false)
        })
        .collect();
    tiles_row(th, r, &specs)
}

/// Pools: Life · Energy Shield · Mana · Ward · Spirit.
fn pools_row(th: &Theme, r: &CalcResult) -> Option<AnyElement> {
    let specs: &[(&str, &str, Hsla, bool)] = &[
        ("Life", "Life", th.c_life, false),
        ("EnergyShield", "Energy Shield", th.c_es, false),
        ("Mana", "Mana", th.c_mana, false),
        ("Ward", "Ward", th.c_magic, false),
        ("Spirit", "Spirit", th.c_currency, false),
    ];
    tiles_row(th, r, specs)
}

/// Linha de tiles com breakdown, só com as stats que existem
/// (`(chave, rótulo, cor, é percentagem)`).
fn tiles_row(th: &Theme, r: &CalcResult, specs: &[(&str, &str, Hsla, bool)]) -> Option<AnyElement> {
    let mut row = div().flex().flex_wrap().gap_2();
    let mut has = false;
    for (key, label, color, pct) in specs {
        if let Some(st) = r.stats.get(*key) {
            has = true;
            let val = if *pct { format!("{}%", fmt_num(st.value)) } else { fmt_num(st.value) };
            row = row.child(stat_tile_bd(th, key, label, val, *color, Some(st)));
        }
    }
    has.then(|| row.into_any_element())
}

/// Armour/Evasion (e o resto da mitigação) e as 4 resistências na mesma
/// linha. `None` se não houver nenhuma.
fn mitigation_resist_row(th: &Theme, r: &CalcResult) -> Option<AnyElement> {
    let mit = mitigation_tiles(th, r);
    let res = resist_tiles(th, r);
    if mit.is_empty() && res.is_empty() {
        return None;
    }
    // Armour e Evasion primeiro, depois as resistências, depois o resto.
    let (lead, rest): (Vec<_>, Vec<_>) =
        mit.into_iter().partition(|(k, _)| matches!(*k, "Armour" | "Evasion"));
    let row = div()
        .flex()
        .flex_wrap()
        .gap_2()
        .children(lead.into_iter().map(|(_, e)| e))
        .children(res)
        .children(rest.into_iter().map(|(_, e)| e));
    Some(row.into_any_element())
}

/// Tiles das 4 resistências (só as que existem).
fn resist_tiles(th: &Theme, r: &CalcResult) -> Vec<AnyElement> {
    let specs: &[(&str, &str, &str, &str, Hsla)] = &[
        ("Fire", "FireResist", "FireResistTotal", "FireResistMax", th.c_fire),
        ("Cold", "ColdResist", "ColdResistTotal", "ColdResistMax", th.c_cold),
        ("Lightning", "LightningResist", "LightningResistTotal", "LightningResistMax", th.c_lightning),
        ("Chaos", "ChaosResist", "ChaosResistTotal", "ChaosResistMax", th.c_chaos),
    ];
    let mut out = Vec::new();
    for (label, key, total_key, max_key, color) in specs {
        let Some(st) = r.stats.get(*key) else { continue };
        let max_val = r.stats.get(*max_key).map(|m| m.value);
        // Efectiva = já limitada ao máximo (o cálculo dá-a assim; o `min`
        // só protege de fontes que tragam o valor sem limite).
        let value = max_val.map_or(st.value, |m| st.value.min(m));
        let total = r.stats.get(*total_key).map_or(st.value, |t| t.value);
        let over = max_val.map(|m| total - m).filter(|o| *o >= 0.5);
        let tile = resist_tile_div(th, label, value, max_val, over, *color);
        out.push(with_breakdown(
            th,
            tile,
            key,
            label,
            format!("{:.0}%", value),
            *color,
            Some(st),
        ));
    }
    out
}

/// Tiles de mitigação: armour, evasion, block, suppression, redução física
/// (`(chave, tile)`, só as que existem).
fn mitigation_tiles(th: &Theme, r: &CalcResult) -> Vec<(&'static str, AnyElement)> {
    let specs: [(&'static str, &str, Hsla, bool); 6] = [
        ("Armour", ui::t("Armour"), th.ramp_1, false),
        ("Evasion", ui::t("Evasion"), th.ok, false),
        ("Block", ui::t("Block"), th.c_rare, true),
        ("SpellBlock", ui::t("Spell block"), th.c_rare, true),
        ("SpellSuppressionChance", ui::t("Suppression"), th.c_magic, true),
        ("PhysicalDamageReduction", ui::t("Phys. red."), th.ramp_1, true),
    ];
    specs
        .into_iter()
        .filter_map(|(key, label, color, pct)| {
            let st = r.stats.get(key)?;
            let val = if pct { format!("{}%", fmt_num(st.value)) } else { fmt_num(st.value) };
            Some((key, stat_tile_bd(th, key, label, val, color, Some(st))))
        })
        .collect()
}

/// Moldura do boneco de equipamento: largura = grelha (`flex_none`, não
/// estica), fundo escuro e borda quente como o `.poe-inventory` do Tauri.
fn inventory_card(th: &Theme, inner: AnyElement) -> AnyElement {
    div()
        .flex_none()
        .flex()
        .flex_col()
        .items_center()
        .px_4()
        .py_3()
        // Fundo do boneco: camada funda do tema (segue o preset).
        .bg(th.surface_input)
        .border_1()
        .border_color(th.border_subtle)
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
    stat_tile_div(th, label, value, color, None).into_any_element()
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
    let tile = stat_tile_div(th, label, value.clone(), color, st.map(|s| (key, s.value)));
    with_breakdown(th, tile, key, label, value, color, st)
}

/// Largura fixa dos cards defensivos. Não esticam pela linha (sem `flex_1`):
/// cabe o rótulo mais longo («Effective Hit Pool (EHP)», ~123px a 11px) com
/// folga, e fica perto de metade da largura que tinham a esticar.
const DEF_TILE_W: f32 = 176.0;

/// `flash` = (chave do stat, valor numérico): o número pisca verde/vermelho
/// quando muda (`ui::flash_value`).
fn stat_tile_div(
    th: &Theme,
    label: &str,
    value: String,
    color: Hsla,
    flash: Option<(&str, f64)>,
) -> gpui::Div {
    let value_el = match flash {
        Some((key, v)) => ui::flash_value(th, key, v, value, color, 18.0, true),
        None => div()
            .text_color(color)
            .font_family(FONT)
            .text_size(px(18.0))
            .child(value)
            .into_any_element(),
    };
    div()
        .flex()
        .flex_col()
        .gap_0p5()
        .flex_none()
        .w(px(DEF_TILE_W))
        .px_3()
        .py_2()
        .bg(th.surface_card)
        .border_1()
        .border_color(th.border_subtle)
        .rounded_sm()
        .child(
            div()
                .text_color(th.ramp_2)
                .font_family(FONT)
                .text_size(px(11.0))
                .child(label.to_string()),
        )
        .child(value_el)
}

/// Card de resistência: número grande = resistência efectiva (no máximo,
/// mostra o máximo); em pequeno, «+X% acima · máx Y%» quando passa do
/// máximo, ou só «máx Y%» (com o número a vermelho) quando está abaixo.
fn resist_tile_div(
    th: &Theme,
    label: &str,
    value: f64,
    max: Option<f64>,
    over: Option<f64>,
    base_color: Hsla,
) -> gpui::Div {
    // Vermelho se abaixo do cap (max), senão cor do elemento.
    let val_color = max.map_or(false, |m| value < m).then_some(th.bad).unwrap_or(base_color);
    let mut val_col = div().flex().flex_col().child(ui::flash_value(
        th,
        label,
        value,
        format!("{:.0}%", value),
        val_color,
        18.0,
        true,
    ));
    if let Some(m) = max {
        let note = match over {
            Some(o) => ui::tf("+{}% above · max {}%", &[&format!("{:.0}", o), &format!("{:.0}", m)]),
            None => ui::tf("max {}%", &[&format!("{:.0}", m)]),
        };
        val_col = val_col.child(
            div()
                .text_color(th.ramp_3)
                .font_family(FONT)
                .text_size(px(11.0))
                .child(note),
        );
    }
    div()
        .flex()
        .flex_col()
        .gap_0p5()
        .flex_none()
        .w(px(DEF_TILE_W))
        .px_3()
        .py_2()
        .bg(th.surface_card)
        .border_1()
        .border_color(th.border_subtle)
        .rounded_sm()
        .child(
            div()
                .text_color(th.ramp_2)
                .font_family(FONT)
                .text_size(px(11.0))
                .child(label.to_string()),
        )
        .child(val_col)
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

#[cfg(test)]
mod hit_pool_tests {
    use super::*;

    fn stats(vals: &[(&str, f64)]) -> HashMap<String, Stat> {
        vals.iter()
            .map(|(k, v)| (k.to_string(), Stat { value: *v, breakdown: vec![] }))
            .collect()
    }

    #[test]
    fn elemental_max_hit_always_split() {
        // Fire/Cold/Lightning iguais (antes viravam «Elemental Max Hit»).
        let s = stats(&[
            ("TotalEHP", 20000.0),
            ("PhysicalMaximumHitTaken", 9000.0),
            ("FireMaximumHitTaken", 15000.0),
            ("ColdMaximumHitTaken", 15000.0),
            ("LightningMaximumHitTaken", 15000.0),
            ("ChaosMaximumHitTaken", 7000.0),
        ]);
        assert_eq!(hit_pool_keys(&s), HIT_POOL_KEYS.to_vec());
        // Valores diferentes: a mesma linha.
        let s = stats(&[
            ("FireMaximumHitTaken", 15000.0),
            ("ColdMaximumHitTaken", 12000.0),
            ("LightningMaximumHitTaken", 14000.0),
        ]);
        assert_eq!(
            hit_pool_keys(&s),
            vec!["FireMaximumHitTaken", "ColdMaximumHitTaken", "LightningMaximumHitTaken"]
        );
    }
}
