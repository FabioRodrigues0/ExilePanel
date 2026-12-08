//! Deltas legíveis por secção («If you remove this you lose:»).
//!
//! - [`stat_label`]: chave interna do calc → nome legível traduzido
//!   (`MovementSpeedInc` → «Movement Speed»). Mapa genérico com fallback que
//!   separa CamelCase em palavras — nunca mostra a chave colada.
//! - [`section_of`]: agrupa cada stat numa secção (Ofensivo, Vida e Mana, …).
//! - [`delta_sections`]: as linhas prontas por secção, com as resistências
//!   resumidas a uma linha por elemento (overcap / efectiva abaixo do máximo).
//! - [`delta_sections_block`]: o bloco com cabeçalhos clicáveis que
//!   colapsam/expandem (o estado vem de fora — o host grava-o nas settings).

use std::rc::Rc;

use gpui::prelude::*;
use gpui::{div, px, AnyElement, App, SharedString, Window};

use crate::contrib::{format_delta, ContribEntry, ContribState};
use crate::i18n::{t, tf, tr};
use crate::theme::{Theme, FONT};

const ELEMENTS: [&str; 4] = ["Fire", "Cold", "Lightning", "Chaos"];
const DAMAGE_TYPES: [&str; 5] = ["Physical", "Fire", "Cold", "Lightning", "Chaos"];

fn type_name(t_: &str) -> &'static str {
    match t_ {
        "Physical" => t("Physical"),
        "Fire" => t("Fire"),
        "Cold" => t("Cold"),
        "Lightning" => t("Lightning"),
        "Chaos" => t("Chaos"),
        _ => "",
    }
}

/// Nomes fixos das chaves mais comuns (texto inglês = chave i18n).
fn fixed_label(stat: &str) -> Option<&'static str> {
    Some(match stat {
        "CombinedDPS" => t("Total DPS"),
        "EffectiveDPS" => t("Effective DPS"),
        "TotalDPS" => t("Hit DPS"),
        "DPS" => "DPS",
        "AverageDamage" => t("Average damage"),
        "AverageHit" => t("Average hit"),
        "EffectiveAverageDamage" => t("Effective average damage"),
        "TotalDot" => t("Damage over time (DoT)"),
        "TotalDotDPS" => t("Damage over time (DoT)"),
        "CritChance" => t("Crit chance"),
        "CritMultiplier" => t("Crit multiplier"),
        "Speed" => t("Attack/cast speed"),
        "HitChance" => t("Hit chance"),
        "Accuracy" => t("Accuracy"),
        "Life" => t("Life"),
        "LifeUnreserved" => t("Unreserved life"),
        "LifeRegen" => t("Life regen"),
        "LifeRegenRecovery" => t("Life regen"),
        "LifeLeechRate" => t("Life leech"),
        "Mana" => "Mana",
        "ManaUnreserved" => t("Unreserved mana"),
        "ManaRegen" => t("Mana regen"),
        "ManaRegenRecovery" => t("Mana regen"),
        "ManaCost" => t("Mana cost"),
        "Spirit" => t("Spirit"),
        "EnergyShield" => t("Energy shield"),
        "EnergyShieldRegen" => t("Energy shield regen"),
        "EnergyShieldRecharge" => t("Energy shield recharge"),
        "EnergyShieldRechargeDelay" => t("Energy shield recharge delay"),
        "Armour" => t("Armour"),
        "Evasion" => t("Evasion"),
        "Ward" => "Ward",
        "BlockChance" => t("Block chance"),
        "SpellBlockChance" => t("Spell block chance"),
        "SpellSuppressionChance" => t("Spell suppression"),
        "MovementSpeedInc" | "MovementSpeed" | "EffectiveMovementSpeedMod" => t("Movement Speed"),
        "TotalEHP" => "EHP",
        "EHPSurvivalTime" => t("EHP survival time"),
        "Str" => t("Strength"),
        "Dex" => t("Dexterity"),
        "Int" => t("Intelligence"),
        "Devotion" => t("Devotion"),
        _ => return None,
    })
}

/// Separa CamelCase em palavras: `EHPSurvivalTime` → «EHP Survival Time».
pub fn split_camel(key: &str) -> String {
    let chars: Vec<char> = key.chars().collect();
    let mut out = String::with_capacity(key.len() + 8);
    for (i, &c) in chars.iter().enumerate() {
        if i > 0 && c != '_' {
            let prev = chars[i - 1];
            let next_lower = chars.get(i + 1).is_some_and(|n| n.is_lowercase());
            let boundary = (c.is_uppercase() && (prev.is_lowercase() || prev.is_ascii_digit()))
                || (c.is_uppercase() && prev.is_uppercase() && next_lower)
                || (c.is_ascii_digit() && prev.is_alphabetic());
            if boundary && !out.ends_with(' ') {
                out.push(' ');
            }
        }
        if c == '_' {
            if !out.ends_with(' ') {
                out.push(' ');
            }
        } else {
            out.push(c);
        }
    }
    out.trim().to_string()
}

/// `GemLevel:<keywords>` / `GemQuality:<keywords>` → (tipo, keywords).
/// Keywords vazias = todas as gems.
fn gem_stat(stat: &str) -> Option<(&str, &str)> {
    stat.split_once(':').filter(|(k, _)| matches!(*k, "GemLevel" | "GemQuality"))
}

/// Keywords do PoB que não dizem nada ao jogador (o grupo é «as gems»).
const GENERIC_GEM_KEYWORDS: [&str; 5] = ["skill", "grants_active_skill", "all", "gem", "active_skill"];

/// Label do grupo dum bónus de gem: «Gem level», «Chaos skill gem level»,
/// «Support gem level», «Socketed gem level» (traduzidos).
pub fn gem_group_label(level: bool, keywords: &str) -> String {
    let mut socketed = false;
    let mut support = false;
    let mut words: Vec<String> = vec![];
    for k in keywords.split(',').map(str::trim).filter(|k| !k.is_empty()) {
        match k {
            "socketed" => socketed = true,
            "support" => support = true,
            k if GENERIC_GEM_KEYWORDS.contains(&k) => {}
            k => {
                // "chaos" → "Chaos" (traduzido se houver a chave), "non-vaal" → "Non-vaal".
                let mut c = k.chars();
                let cap: String = c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default();
                words.push(tr(&cap));
            }
        }
    }
    if socketed && words.is_empty() && !support {
        return if level { t("Socketed gem level") } else { t("Socketed gem quality") }.to_string();
    }
    if socketed {
        words.insert(0, t("Socketed").to_string());
    }
    let group = words.join(" ");
    match (level, support, group.is_empty()) {
        (true, true, true) => t("Support gem level").to_string(),
        (true, true, false) => tf("{} support gem level", &[&group]),
        (true, false, true) => t("Gem level").to_string(),
        (true, false, false) => tf("{} skill gem level", &[&group]),
        (false, true, true) => t("Support gem quality").to_string(),
        (false, true, false) => tf("{} support gem quality", &[&group]),
        (false, false, true) => t("Gem quality").to_string(),
        (false, false, false) => tf("{} skill gem quality", &[&group]),
    }
}

/// Nome legível e traduzido duma chave de stat do calc.
pub fn stat_label(stat: &str) -> String {
    // Nível/qualidade de gem por grupo do mod (`GemLevel:chaos`).
    if let Some((kind, kws)) = gem_stat(stat) {
        return gem_group_label(kind == "GemLevel", kws);
    }
    if let Some(l) = fixed_label(stat) {
        return l.to_string();
    }
    for ty in DAMAGE_TYPES {
        if let Some(rest) = stat.strip_prefix(ty) {
            let name = type_name(ty);
            match rest {
                "MaximumHitTaken" => return tf("{} Max Hit", &[&name]),
                "Resist" => return tf("{} Res", &[&name]),
                "ResistTotal" => return tf("{} Res (total)", &[&name]),
                "ResistMax" => return tf("Max {} Res", &[&name]),
                "ResistOverCap" => return tf("{} overcap", &[&name]),
                "Damage" => return tf("{} damage", &[&name]),
                "DamageTaken" => return tf("{} damage taken", &[&name]),
                "DamageReduction" => return tf("{} damage reduction", &[&name]),
                _ => {}
            }
        }
    }
    // Fallback: palavras separadas, traduzidas se existir a chave.
    tr(&split_camel(stat))
}

/// Secções do painel, pela ordem em que aparecem.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DeltaSectionKind {
    Offence,
    LifeMana,
    EnergyShield,
    Defences,
    Resistances,
    /// Effective HP, tempo de sobrevivência e Max Hit por tipo.
    Survival,
    Utility,
}

impl DeltaSectionKind {
    pub const ALL: [DeltaSectionKind; 7] = [
        Self::Offence,
        Self::LifeMana,
        Self::EnergyShield,
        Self::Defences,
        Self::Resistances,
        Self::Survival,
        Self::Utility,
    ];

    /// Id estável (gravado nas settings p/ lembrar o colapso).
    pub fn id(self) -> &'static str {
        match self {
            Self::Offence => "offence",
            Self::LifeMana => "life_mana",
            Self::EnergyShield => "energy_shield",
            Self::Defences => "defences",
            Self::Resistances => "resistances",
            Self::Survival => "survival",
            Self::Utility => "utility",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Offence => t("Offence / DPS"),
            Self::LifeMana => t("Life and Mana"),
            Self::EnergyShield => t("Energy shield"),
            Self::Defences => t("Defences"),
            Self::Resistances => t("Resistances"),
            Self::Survival => t("Effective HP and Max Hit"),
            Self::Utility => t("Utility"),
        }
    }
}

/// Secção de uma chave de stat (genérico, por padrões no nome).
pub fn section_of(stat: &str) -> DeltaSectionKind {
    use DeltaSectionKind::*;
    let has = |s: &str| stat.contains(s);
    if gem_stat(stat).is_some() {
        return Offence;
    }
    if has("MaximumHitTaken") {
        return Survival;
    }
    // Pares de dano por tipo (PhysicalMin/Max, FireAddedMin/Max…).
    if DAMAGE_TYPES.iter().any(|t_| {
        stat.strip_prefix(t_)
            .is_some_and(|r| matches!(r, "Min" | "Max" | "AddedMin" | "AddedMax"))
    }) {
        return Offence;
    }
    if has("Resist") && !has("Penetration") {
        return Resistances;
    }
    if has("EHP") || has("DamageTaken") || has("Bypass") || has("Survival") {
        return Survival;
    }
    if stat.starts_with("EnergyShield") || has("EnergyShield") {
        return EnergyShield;
    }
    if has("Armour")
        || has("Evasion")
        || has("Evade")
        || has("Block")
        || has("Suppress")
        || has("Deflect")
        || has("DamageReduction")
        || stat == "Ward"
    {
        return Defences;
    }
    if stat.starts_with("Life")
        || stat.starts_with("Mana")
        || stat.starts_with("Spirit")
        || has("Regen")
        || has("Leech")
        || has("Recoup")
        || has("Reserved")
        || has("Reservation")
        || has("Cost")
    {
        return LifeMana;
    }
    if has("Movement") || matches!(stat, "Str" | "Dex" | "Int" | "Devotion") || has("Charges") || has("Rage") {
        return Utility;
    }
    const OFFENCE: [&str; 16] = [
        "DPS", "Damage", "Dot", "Crit", "Speed", "Accuracy", "Hit", "Impale", "Penetration", "Exposure",
        "Bleed", "Ignite", "Poison", "Shock", "Chill", "Freeze",
    ];
    if OFFENCE.iter().any(|k| has(k)) {
        return Offence;
    }
    Utility
}

/// Uma linha pronta a mostrar.
#[derive(Clone, Debug, PartialEq)]
pub struct DeltaRow {
    pub label: String,
    pub value: String,
    /// `true` = a fonte contribui (verde); `false` = tirar ganha (vermelho).
    pub good: bool,
}

/// Uma secção com as suas linhas.
#[derive(Clone, Debug, PartialEq)]
pub struct DeltaSection {
    pub kind: DeltaSectionKind,
    pub rows: Vec<DeltaRow>,
}

fn pct(v: f64) -> String {
    let r = (v * 10.0).round() / 10.0;
    if (r - r.round()).abs() < 1e-9 {
        format!("{}%", r.round() as i64)
    } else {
        format!("{r}%").replace('.', ",")
    }
}

/// «−43%» / «+5%» (sinal tipográfico).
fn signed_pct(v: f64) -> String {
    if v >= 0.0 {
        format!("+{}", pct(v))
    } else {
        format!("−{}", pct(-v))
    }
}

/// Linha da resistência dum elemento, a partir das entradas do diff
/// (`base` = com a fonte, `delta` = com − sem). `None` se nada mudou.
///
/// - Continua no máximo sem a fonte → só a perda de overcap.
/// - Fica abaixo do máximo → a diferença da efectiva e a perda de overcap.
pub fn resist_row(el: &str, entries: &[ContribEntry]) -> Option<DeltaRow> {
    let get = |suffix: &str| {
        let key = format!("{el}{suffix}");
        entries.iter().find(|e| e.stat == key && e.delta.abs() > 1e-6)
    };
    let eff = get("Resist");
    let total = get("ResistTotal");
    // Overcap perdido: do stat próprio; senão total − efectiva (o que não
    // passou para a efectiva estava acima do máximo).
    let over_loss = get("ResistOverCap")
        .map(|o| o.delta)
        .or_else(|| total.map(|t_| t_.delta - eff.map_or(0.0, |e| e.delta)))
        .filter(|d| d.abs() > 1e-6);
    let name = type_name(el);
    match eff {
        Some(e) => {
            // Só a diferença da efectiva (a perda abaixo do máximo).
            let mut value = signed_pct(-e.delta);
            if let Some(o) = over_loss {
                value.push_str(&format!(" · {}", tf("overcap {}", &[&signed_pct(-o)])));
            }
            Some(DeltaRow { label: tf("{} Res", &[&name]), value, good: e.delta >= 0.0 })
        }
        None => over_loss.map(|o| DeltaRow {
            label: tf("{} overcap", &[&name]),
            value: signed_pct(-o),
            good: o >= 0.0,
        }),
    }
}

/// Stats de resistência que a linha por elemento já resume (não se repetem).
fn folded_resist(stat: &str) -> bool {
    ELEMENTS.iter().any(|el| {
        stat.strip_prefix(el)
            .is_some_and(|r| matches!(r, "Resist" | "ResistTotal" | "ResistOverCap"))
    })
}

/// Número dum extremo do par (sem «+», vírgula decimal como os outros deltas).
fn range_num(v: f64) -> String {
    let abs = v.abs();
    let n = if abs >= 100.0 { abs.round() } else { (abs * 10.0).round() / 10.0 };
    let s = format!("{n}").replace('.', ",");
    if v < 0.0 { format!("-{s}") } else { s }
}

/// Par mínimo/máximo numa linha: «1111 - 2333 (+5%)», com a % da variação
/// da média (`base` = com a fonte, como nas outras linhas).
pub fn min_max_row(prefix: &str, min: &ContribEntry, max: &ContribEntry) -> DeltaRow {
    let label = if DAMAGE_TYPES.contains(&prefix) {
        tf("{} damage", &[&type_name(prefix)])
    } else {
        stat_label(prefix)
    };
    let d_avg = (min.delta + max.delta) / 2.0;
    let b_avg = (min.base + max.base) / 2.0;
    let mut value = format!("{} - {}", range_num(min.delta), range_num(max.delta));
    if b_avg.abs() > 1e-9 {
        let p = d_avg / b_avg * 100.0;
        value.push_str(&format!(" ({}{}%)", if p >= 0.0 { "+" } else { "-" }, p.abs().round() as i64));
    }
    DeltaRow { label, value, good: d_avg >= 0.0 }
}

/// Prefixo do par `*Min`/`*Max` a que a chave pertence, se o outro extremo
/// também está nas entradas.
fn min_max_prefix<'a>(stat: &'a str, entries: &[ContribEntry]) -> Option<&'a str> {
    let (prefix, other) = match (stat.strip_suffix("Min"), stat.strip_suffix("Max")) {
        (Some(p), _) => (p, "Max"),
        (_, Some(p)) => (p, "Min"),
        _ => return None,
    };
    let other = format!("{prefix}{other}");
    (!prefix.is_empty() && entries.iter().any(|e| e.stat == other)).then_some(prefix)
}

/// Linhas prontas a mostrar, pela ordem de `ordered` (a chave é a do stat
/// que dá a linha, p/ a secção): par `*Min`/`*Max` numa só linha (no lugar
/// do primeiro), nível/qualidade de gem só com a diferença, o resto com
/// [`format_delta`]. `all` = todas as entradas (p/ achar o outro do par).
/// Única formatação dos deltas — painel do item, tooltips, previews, cartões.
fn rows_for<'a>(ordered: &[&'a ContribEntry], all: &'a [ContribEntry]) -> Vec<(&'a str, DeltaRow)> {
    let mut out = vec![];
    let mut pairs_done: Vec<&str> = vec![];
    for e in ordered {
        // Par Min/Max: uma só linha, no lugar do primeiro dos dois.
        if let Some(prefix) = min_max_prefix(&e.stat, all) {
            if pairs_done.contains(&prefix) {
                continue;
            }
            pairs_done.push(prefix);
            let find = |suffix: &str| all.iter().find(|x| x.stat == format!("{prefix}{suffix}"));
            if let (Some(mn), Some(mx)) = (find("Min"), find("Max")) {
                if mn.delta.abs() >= 1e-6 || mx.delta.abs() >= 1e-6 {
                    out.push((e.stat.as_str(), min_max_row(prefix, mn, mx)));
                }
            }
            continue;
        }
        if e.delta.abs() < 1e-6 {
            continue;
        }
        // Nível/qualidade de gem: só a diferença («+1»), sem %.
        let value = if gem_stat(&e.stat).is_some() {
            let n = e.delta.round() as i64;
            if n >= 0 { format!("+{n}") } else { format!("−{}", -n) }
        } else {
            format_delta(e)
        };
        out.push((e.stat.as_str(), DeltaRow { label: stat_label(&e.stat), value, good: e.delta >= 0.0 }));
    }
    out
}

/// Linhas dos deltas numa lista simples (tooltips, previews, cartões), com a
/// mesma formatação do painel do item (pares mín./máx. numa linha, …).
pub fn delta_rows(entries: &[ContribEntry]) -> Vec<DeltaRow> {
    let ordered: Vec<&ContribEntry> = entries.iter().collect();
    rows_for(&ordered, entries).into_iter().map(|(_, r)| r).collect()
}

/// Linhas por secção (só as secções com linhas, pela ordem de
/// [`DeltaSectionKind::ALL`]; dentro de cada uma, a ordem das entradas).
pub fn delta_sections(entries: &[ContribEntry]) -> Vec<DeltaSection> {
    let mut out: Vec<DeltaSection> = DeltaSectionKind::ALL
        .iter()
        .map(|&kind| DeltaSection { kind, rows: vec![] })
        .collect();
    let mut push = |kind: DeltaSectionKind, row: DeltaRow| {
        if let Some(s) = out.iter_mut().find(|s| s.kind == kind) {
            s.rows.push(row);
        }
    };
    for el in ELEMENTS {
        if let Some(r) = resist_row(el, entries) {
            push(DeltaSectionKind::Resistances, r);
        }
    }
    // Na secção Effective HP e Max Hit: EHP e tempo de sobrevivência
    // primeiro, depois os Max Hit por tipo, depois o resto (ordem estável).
    let rank = |stat: &str| -> usize {
        match stat {
            "TotalEHP" => 0,
            "EHPSurvivalTime" => 1,
            _ => match DAMAGE_TYPES.iter().position(|t_| stat == format!("{t_}MaximumHitTaken")) {
                Some(i) => 2 + i,
                None => 2 + DAMAGE_TYPES.len(),
            },
        }
    };
    let mut ordered: Vec<&ContribEntry> = entries.iter().collect();
    ordered.sort_by_key(|e| if section_of(&e.stat) == DeltaSectionKind::Survival { rank(&e.stat) } else { 0 });
    ordered.retain(|e| !folded_resist(&e.stat));
    for (stat, row) in rows_for(&ordered, entries) {
        push(section_of(stat), row);
    }
    out.retain(|s| !s.rows.is_empty());
    out
}

/// Callback do clique num cabeçalho (id da secção).
pub type SectionToggle = Rc<dyn Fn(&'static str, &mut Window, &mut App)>;

/// Bloco de deltas por secção colapsável. `collapsed` = ids fechados.
pub fn delta_sections_block(
    theme: &Theme,
    header: &str,
    state: &ContribState,
    collapsed: &[String],
    on_toggle: SectionToggle,
) -> AnyElement {
    let mut col = div().flex().flex_col().gap_1().font_family(FONT).text_size(px(11.5));
    let entries = match state {
        ContribState::None => return col.into_any_element(),
        ContribState::Pending => {
            return col
                .child(div().text_color(theme.ramp_3).child(SharedString::from(t("Contribution…"))))
                .into_any_element()
        }
        ContribState::Ready(e) => e,
    };
    let sections = delta_sections(entries);
    if sections.is_empty() {
        return col
            .child(div().text_color(theme.ramp_3).child(SharedString::from(t("no measurable effect"))))
            .into_any_element();
    }
    col = col.child(
        div()
            .text_color(theme.ramp_3)
            .text_size(px(10.5))
            .child(SharedString::from(header.to_string())),
    );
    for s in sections {
        let id = s.kind.id();
        let open = !collapsed.iter().any(|c| c == id);
        let toggle = on_toggle.clone();
        let head = div()
            .id(SharedString::from(format!("delta-sec-{id}")))
            .flex()
            .items_center()
            .justify_between()
            .px_2()
            .py_0p5()
            .bg(theme.bg_2)
            .border_1()
            .border_color(theme.line_1)
            .rounded_xs()
            .cursor_pointer()
            .hover(|st| st.bg(theme.surface_hover))
            .on_click(move |_, w, cx| toggle(id, w, cx))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .text_color(theme.ramp_2)
                            .text_size(px(9.0))
                            .child(if open { "▼" } else { "▶" }),
                    )
                    .child(
                        div()
                            .text_color(theme.fg_0)
                            .text_size(px(11.5))
                            .child(SharedString::from(s.kind.title())),
                    ),
            )
            .child(
                div()
                    .text_color(theme.ramp_3)
                    .text_size(px(10.5))
                    .child(SharedString::from(s.rows.len().to_string())),
            );
        col = col.child(head);
        if open {
            let mut body = div().flex().flex_col().pl_2();
            for r in &s.rows {
                body = body.child(
                    div()
                        .flex()
                        .justify_between()
                        .items_baseline()
                        .gap_2()
                        .py_0p5()
                        .child(div().text_color(theme.ramp_2).child(SharedString::from(r.label.clone())))
                        .child(
                            div()
                                .text_color(if r.good { theme.ok } else { theme.bad })
                                .child(SharedString::from(r.value.clone())),
                        ),
                );
            }
            col = col.child(body);
        }
    }
    col.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(stat: &str, base: f64, delta: f64) -> ContribEntry {
        ContribEntry { stat: stat.into(), base, delta, pct: if base != 0.0 { delta / base * 100.0 } else { 0.0 } }
    }

    fn lock() -> std::sync::MutexGuard<'static, ()> {
        crate::i18n::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner())
    }

    #[test]
    fn labels_are_readable() {
        let _g = lock();
        crate::i18n::set_language("en");
        assert_eq!(stat_label("MovementSpeedInc"), "Movement Speed");
        assert_eq!(stat_label("PhysicalMaximumHitTaken"), "Physical Max Hit");
        assert_eq!(stat_label("EHPSurvivalTime"), "EHP survival time");
        assert_eq!(stat_label("FireResistOverCap"), "Fire overcap");
        // Fallback CamelCase: nunca a chave colada.
        assert_eq!(split_camel("ColdDamageTakenOverTime"), "Cold Damage Taken Over Time");
        assert_eq!(split_camel("EHPSurvivalTime"), "EHP Survival Time");
        assert_eq!(split_camel("Weapon2Speed"), "Weapon 2 Speed");
        assert_eq!(stat_label("SomeNewThingRate"), "Some New Thing Rate");
        crate::i18n::set_language("pt-PT");
        assert_eq!(stat_label("PhysicalMaximumHitTaken"), "Max Hit Físico");
        assert_eq!(stat_label("MovementSpeedInc"), "Velocidade de movimento");
        crate::i18n::set_language("en");
    }

    #[test]
    fn grouped_by_section() {
        let _g = lock();
        crate::i18n::set_language("en");
        use DeltaSectionKind::*;
        assert_eq!(section_of("CombinedDPS"), Offence);
        assert_eq!(section_of("CritChance"), Offence);
        assert_eq!(section_of("Life"), LifeMana);
        assert_eq!(section_of("ManaRegen"), LifeMana);
        assert_eq!(section_of("EnergyShield"), EnergyShield);
        assert_eq!(section_of("Armour"), Defences);
        assert_eq!(section_of("BlockChance"), Defences);
        assert_eq!(section_of("ColdResistMax"), Resistances);
        assert_eq!(section_of("FireMaximumHitTaken"), Survival);
        assert_eq!(section_of("PhysicalMaximumHitTaken"), Survival);
        assert_eq!(section_of("TotalEHP"), Survival);
        assert_eq!(section_of("EHPSurvivalTime"), Survival);
        assert_eq!(section_of("MovementSpeedInc"), Utility);
        assert_eq!(section_of("Str"), Utility);
        // Max Hit antes do EHP nas entradas: na secção, EHP e survival
        // time vêm primeiro e os Max Hit por tipo a seguir.
        let secs = delta_sections(&[
            e("CombinedDPS", 1000.0, 100.0),
            e("ColdMaximumHitTaken", 8000.0, 200.0),
            e("Life", 5000.0, 80.0),
            e("PhysicalMaximumHitTaken", 9000.0, 300.0),
            e("EHPSurvivalTime", 12.0, 1.0),
            e("TotalEHP", 20000.0, 900.0),
            e("MovementSpeedInc", 30.0, 10.0),
        ]);
        let kinds: Vec<_> = secs.iter().map(|s| s.kind).collect();
        assert_eq!(kinds, vec![Offence, LifeMana, Survival, Utility]);
        assert_eq!(Survival.title(), "Effective HP and Max Hit");
        let labels: Vec<&str> = secs[2].rows.iter().map(|r| r.label.as_str()).collect();
        assert_eq!(labels, vec!["EHP", "EHP survival time", "Physical Max Hit", "Cold Max Hit"]);
        assert_eq!(secs[3].rows[0].label, "Movement Speed");

        // Max Hit elementais iguais: sempre uma linha por elemento, nunca
        // uma «Elemental» combinada.
        let secs = delta_sections(&[
            e("FireMaximumHitTaken", 15000.0, 500.0),
            e("ColdMaximumHitTaken", 15000.0, 500.0),
            e("LightningMaximumHitTaken", 15000.0, 500.0),
        ]);
        let labels: Vec<&str> = secs[0].rows.iter().map(|r| r.label.as_str()).collect();
        assert_eq!(labels, vec!["Fire Max Hit", "Cold Max Hit", "Lightning Max Hit"]);
    }

    #[test]
    fn min_max_pairs_in_one_line() {
        let _g = lock();
        crate::i18n::set_language("en");
        let secs = delta_sections(&[
            e("PhysicalMax", 46660.0, 2333.0),
            e("CombinedDPS", 100000.0, 5000.0),
            e("PhysicalMin", 22220.0, 1111.0),
            e("FireResistMax", 76.0, 1.0),
            e("ChainMin", 2.0, 1.0),
            e("ChainMax", 4.0, 1.0),
        ]);
        let off = secs.iter().find(|s| s.kind == DeltaSectionKind::Offence).unwrap();
        // Uma linha no lugar do primeiro do par; % = variação da média.
        assert_eq!(off.rows[0], DeltaRow { label: "Physical damage".into(), value: "1111 - 2333 (+5%)".into(), good: true });
        assert_eq!(off.rows.len(), 2);
        assert!(off.rows.iter().all(|r| !r.label.ends_with("Min") && !r.label.ends_with("Max")));
        // Qualquer par genérico (sem o outro extremo não junta: ResistMax).
        let all: Vec<&DeltaRow> = secs.iter().flat_map(|s| &s.rows).collect();
        assert!(all.iter().any(|r| r.label == "Chain" && r.value == "1 - 1 (+33%)"));
        assert!(all.iter().any(|r| r.label == "Max Fire Res"));
        // Perda: sinais e cor.
        let r = min_max_row("Cold", &e("ColdMin", 100.0, -10.0), &e("ColdMax", 200.0, -20.0));
        assert_eq!((r.label.as_str(), r.value.as_str(), r.good), ("Cold damage", "-10 - -20 (-10%)", false));
    }

    #[test]
    fn gem_level_one_line_per_group() {
        let _g = lock();
        crate::i18n::set_language("en");
        // Uma linha por grupo do mod (o core agrega), nunca por gem.
        let secs = delta_sections(&[
            e("CombinedDPS", 1200.0, 200.0),
            e("GemLevel:chaos", 0.0, 1.0),
            e("GemLevel:", 0.0, 2.0),
            e("GemQuality:", 0.0, -3.0),
        ]);
        assert_eq!(secs.len(), 1);
        assert_eq!(secs[0].kind, DeltaSectionKind::Offence);
        assert_eq!(secs[0].rows.len(), 4);
        assert_eq!(secs[0].rows[1], DeltaRow { label: "Chaos skill gem level".into(), value: "+1".into(), good: true });
        assert_eq!(secs[0].rows[2], DeltaRow { label: "Gem level".into(), value: "+2".into(), good: true });
        assert_eq!(secs[0].rows[3], DeltaRow { label: "Gem quality".into(), value: "−3".into(), good: false });
        // Keywords genéricas do PoB caem; várias juntam-se; suporte e encaixadas.
        assert_eq!(gem_group_label(true, "chaos,skill,spell"), "Chaos Spell skill gem level");
        assert_eq!(gem_group_label(true, "grants_active_skill,melee"), "Melee skill gem level");
        assert_eq!(gem_group_label(true, "skill"), "Gem level");
        assert_eq!(gem_group_label(true, "elemental,support"), "Elemental support gem level");
        assert_eq!(gem_group_label(false, "socketed"), "Socketed gem quality");
        crate::i18n::set_language("pt-PT");
        assert_eq!(stat_label("GemLevel:chaos"), "Nível das gemas de skill Caos");
        assert_eq!(stat_label("GemLevel:"), "Nível da gem");
        crate::i18n::set_language("en");
    }

    #[test]
    fn flat_rows_share_the_panel_format() {
        let _g = lock();
        crate::i18n::set_language("en");
        // Lista simples (tooltips/previews/cartões): mesma linha do painel.
        let rows = delta_rows(&[
            e("PhysicalMax", 46660.0, 2333.0),
            e("Life", 5000.0, 80.0),
            e("PhysicalMin", 22220.0, 1111.0),
            e("GemLevel:chaos", 0.0, 1.0),
            e("Mana", 1000.0, 0.0),
        ]);
        let vals: Vec<(&str, &str)> = rows.iter().map(|r| (r.label.as_str(), r.value.as_str())).collect();
        assert_eq!(
            vals,
            vec![
                ("Physical damage", "1111 - 2333 (+5%)"),
                ("Life", "+80 (+2%)"),
                ("Chaos skill gem level", "+1"),
            ]
        );
    }

    #[test]
    fn resist_still_capped_shows_only_overcap() {
        let _g = lock();
        crate::i18n::set_language("en");
        // 118% total, máx 75: o item dá 43% e a efectiva não muda.
        let entries = [e("FireResistTotal", 118.0, 43.0), e("FireResistOverCap", 43.0, 43.0)];
        let secs = delta_sections(&entries);
        assert_eq!(secs.len(), 1);
        assert_eq!(secs[0].kind, DeltaSectionKind::Resistances);
        assert_eq!(secs[0].rows, vec![DeltaRow { label: "Fire overcap".into(), value: "−43%".into(), good: true }]);
        // Sem o stat de overcap (cache antiga) dá o mesmo pelo total.
        let r = resist_row("Fire", &[e("FireResistTotal", 118.0, 43.0)]).unwrap();
        assert_eq!(r.value, "−43%");
    }

    #[test]
    fn resist_falls_below_max_shows_effective_and_overcap() {
        let _g = lock();
        crate::i18n::set_language("en");
        // 87% total (12 de overcap), o item dá 19%: fica 68% (< 75).
        let entries = [
            e("ColdResist", 75.0, 7.0),
            e("ColdResistTotal", 87.0, 19.0),
            e("ColdResistOverCap", 12.0, 12.0),
            e("Life", 4000.0, 0.0),
        ];
        let secs = delta_sections(&entries);
        assert_eq!(secs.len(), 1, "uma só linha por elemento, sem *ResistTotal");
        assert_eq!(secs[0].rows.len(), 1);
        assert_eq!(secs[0].rows[0].label, "Cold Res");
        assert_eq!(secs[0].rows[0].value, "−7% · overcap −12%");
        // Genérico: o mesmo para os outros elementos.
        for el in ["Fire", "Lightning", "Chaos"] {
            let r = resist_row(el, &[e(&format!("{el}Resist"), 75.0, 8.0), e(&format!("{el}ResistOverCap"), 5.0, 5.0)]).unwrap();
            assert_eq!(r.value, "−8% · overcap −5%");
            assert!(r.label.ends_with(" Res"));
        }
        // Sem overcap antes: só a diferença.
        let r = resist_row("Fire", &[e("FireResist", 75.0, 8.0), e("FireResistTotal", 75.0, 8.0)]).unwrap();
        assert_eq!(r.value, "−8%");
    }
}
