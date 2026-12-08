//! Painel de upgrades do stash — Stashes (completo) + Items (por slot).

use std::path::PathBuf;
use std::sync::Arc;

use core::account::pricing::{EXCHANGE_STASH_TYPES, ITEM_STASH_TYPES};
use core::account::stash::StashTab;
use core::account::upgrades::{UpgradeItem, UpgradePreset, UpgradeRules};
use core::build_view::{ItemView, ModLineView};
use gpui::{div, prelude::*, px, AnyElement, Context, Entity, IntoElement, SharedString};
use ui::{
    badge, button, error_text, muted_hint, panel_container, spinner, upgrade_badge, upgrade_card,
    upgrade_list, UpgradeBadgeData, UpgradeCardData, UpgradeCardTooltip, UpgradeDeltaLine,
    UpgradeListState, FONT,
};
use ui::theme::Theme;

use crate::items_screen::ItemTip;
use crate::stash_screen::{TabsLoad, UpgradesLoad};
use crate::ExileApp;

/// Tabs com gear (não currency/map/fragment/…). A 1ª tab do Fábio é `$$`
/// CurrencyStash — varrer só essa dava sempre lista vazia.
pub fn upgrade_scan_tab_ids(tabs: &[StashTab]) -> Vec<String> {
    tabs.iter()
        .filter(|t| is_upgrade_scan_tab(t))
        .map(|t| t.id.clone())
        .collect()
}

fn is_upgrade_scan_tab(t: &StashTab) -> bool {
    let ty = t.type_line.as_str();
    if ty.is_empty() || ty == "Folder" {
        return false;
    }
    if EXCHANGE_STASH_TYPES.contains(&ty) {
        return false;
    }
    // Maps/gems não trazem upgrades de equipamento.
    if matches!(ty, "MapStash" | "GemStash") {
        return false;
    }
    ITEM_STASH_TYPES.contains(&ty)
        || matches!(
            ty,
            "PremiumStash" | "NormalStash" | "QuadStash" | "UniqueStash" | "FlaskStash"
        )
}

fn rarity_from_frame(frame: u8) -> &'static str {
    match frame {
        1 => "magic",
        2 => "rare",
        3 | 9 => "unique",
        _ => "normal",
    }
}

fn push_mod_texts(out: &mut Vec<ModLineView>, kind: &str, texts: &[String], start: &mut i64) {
    for text in texts {
        out.push(ModLineView {
            line_index: *start,
            kind: kind.to_string(),
            text: text.clone(),
            template: text.clone(),
            values: "[]".into(),
            active: true,
            ..Default::default()
        });
        *start += 1;
    }
}

/// `UpgradeItem` → `ItemView` p/ reutilizar `ItemTip` (sem contrib).
fn upgrade_to_item_view(u: &UpgradeItem, idx: usize) -> ItemView {
    let mut mods = Vec::new();
    let mut i = 0i64;
    push_mod_texts(&mut mods, "implicit", &u.implicit_mods, &mut i);
    push_mod_texts(&mut mods, "explicit", &u.explicit_mods, &mut i);
    let named = !u.name.is_empty() && u.name != u.type_line;
    ItemView {
        item_id: format!("upg:{idx}:{}", u.name),
        slot: u.slot.clone(),
        rarity: Some(rarity_from_frame(u.frame_type).to_string()),
        name: named.then(|| u.name.clone()),
        base_type: u
            .base_type
            .clone()
            .or_else(|| Some(u.type_line.clone())),
        ilvl: Some(u.ilvl as i64),
        quality: None,
        corrupted: false,
        icon: u.icon.clone(),
        properties: vec![],
        requirements: vec![],
        mods,
        // Stash PoE1: cor + grupo de links (sem o que está encaixado).
        sockets: u
            .sockets
            .iter()
            .map(|s| core::build_view::SocketView {
                group: s.group as i64,
                colour: (!s.s_colour.is_empty()).then(|| s.s_colour.clone()),
                kind: None,
                item: None,
            })
            .collect(),
        container: "pool".into(),
        x: None,
    }
}

fn icon_cached_path(raw: Option<&str>) -> Option<std::path::PathBuf> {
    raw.and_then(crate::icons::resolve)
        .and_then(|r| crate::icons::cached(&r))
}

fn upgrade_tip(u: &UpgradeItem, idx: usize, host: Entity<ExileApp>) -> UpgradeCardTooltip {
    let tip = upgrade_to_item_view(u, idx);
    Arc::new(move |_window, app| {
        let th = host.read_with(app, |exile, _| exile.theme.clone());
        let tip = tip.clone();
        app.new(|cx| ItemTip::new(tip, th, None, "", None, cx))
            .into()
    })
}

fn card_data_at(
    u: &UpgradeItem,
    idx: usize,
    host: Option<&Entity<ExileApp>>,
) -> UpgradeCardData {
    // Mesma formatação dos outros deltas (pares mín./máx. numa linha, …).
    let entries: Vec<ui::ContribEntry> = u
        .deltas
        .iter()
        .filter(|d| d.delta.abs() > 0.05)
        .map(|d| ui::ContribEntry { stat: d.stat.clone(), base: d.base, delta: d.delta, pct: d.pct })
        .collect();
    let deltas: Vec<UpgradeDeltaLine> =
        ui::delta_rows(&entries).into_iter().take(8).map(UpgradeDeltaLine::from).collect();
    UpgradeCardData {
        id: SharedString::from(format!("upg-card-{idx}-{}", u.name)),
        name: SharedString::from(u.name.clone()),
        rarity: SharedString::from(rarity_from_frame(u.frame_type)),
        slot: u.slot.as_ref().map(|s| SharedString::from(s.clone())),
        replaces: u
            .replaces_name
            .as_ref()
            .map(|s| SharedString::from(s.clone())),
        deltas,
        lines_matched: u.lines_matched,
        lines_total: u.lines_total,
        icon_path: icon_cached_path(u.icon.as_deref()),
        tooltip: host.map(|h| upgrade_tip(u, idx, h.clone())),
    }
}

/// Lista filtrada por slot no detalhe de Items (substitui o placeholder).
pub fn for_slot(
    th: &Theme,
    slot: Option<&str>,
    snap: &UpgradesLoad,
    cx: &mut Context<ExileApp>,
) -> AnyElement {
    // `snap` vem por referência do ExileApp::render — não ler a entidade
    // aqui (panic: ExileApp já está em update durante o render).

    let mut col = div().flex().flex_col().gap_1().pt_1();
    col = col.child(
        div()
            .text_color(th.ramp_2)
            .font_family(FONT)
            .text_size(px(11.0))
            .child(ui::t("Stash upgrades")),
    );

    match snap {
        UpgradesLoad::Idle => {
            col = col.child(muted_hint(
                th,
                ui::t("The app looks for upgrades on its own once the tabs are ready."),
            ));
            col = col.child(
                div()
                    .id("items-slot-find-upgrades")
                    .cursor_pointer()
                    .on_click(cx.listener(|app, _, _, cx| {
                        start_items_upgrade_search(app, cx);
                    }))
                    .child(button(th, ui::t("Refresh upgrades"), true)),
            );
        }
        UpgradesLoad::Loading { progress, items } => {
            let label = ui::tf("Looking for upgrades… {}", &[&progress]);
            col = col.child(spinner(th, Some(label.as_str())));
            col = append_slot_upgrade_cards(col, th, slot, items, cx);
        }
        UpgradesLoad::Err(e) => {
            col = col.child(error_text(th, e.clone()));
        }
        UpgradesLoad::Done(items) => {
            let filtered: Vec<&UpgradeItem> = match slot {
                Some(s) => items
                    .iter()
                    .filter(|u| u.slot.as_deref() == Some(s))
                    .collect(),
                None => items.iter().collect(),
            };
            if filtered.is_empty() {
                col = col.child(muted_hint(
                    th,
                    ui::t("No upgrade for this slot in the last search."),
                ));
            } else {
                col = col.child(
                    badge(
                        th,
                        ui::tf("{} in this slot", &[&filtered.len()]),
                        Some(th.ok),
                    ),
                );
                let host = cx.entity();
                for (i, u) in filtered.iter().take(8).enumerate() {
                    col = col.child(upgrade_card(th, &card_data_at(u, i, Some(&host))));
                }
            }
        }
    }

    col.into_any_element()
}


fn append_slot_upgrade_cards(
    mut col: gpui::Div,
    th: &Theme,
    slot: Option<&str>,
    items: &[UpgradeItem],
    cx: &mut Context<ExileApp>,
) -> gpui::Div {
    let filtered: Vec<&UpgradeItem> = match slot {
        Some(s) => items
            .iter()
            .filter(|u| u.slot.as_deref() == Some(s))
            .collect(),
        None => items.iter().collect(),
    };
    if filtered.is_empty() {
        return col;
    }
    col = col.child(badge(
        th,
        ui::tf("{} in this slot", &[&filtered.len()]),
        Some(th.ok),
    ));
    let host = cx.entity();
    for (i, u) in filtered.iter().take(8).enumerate() {
        col = col.child(upgrade_card(th, &card_data_at(u, i, Some(&host))));
    }
    col
}

// ── Items: indicadores por slot + painel «Upgrades sugeridos» ───────────────

/// «+5.0% DPS · +1.2% EHP» (só os termos com valor; senão o score).
fn best_gain_label(u: &UpgradeItem) -> SharedString {
    let mut parts: Vec<String> = Vec::new();
    if let Some(p) = u.dps_pct.filter(|p| p.abs() >= 0.05) {
        parts.push(format!("{p:+.1}% DPS"));
    }
    if let Some(p) = u.ehp_pct.filter(|p| p.abs() >= 0.05) {
        parts.push(format!("{p:+.1}% EHP"));
    }
    if parts.is_empty() {
        parts.push(format!("{:.1}", u.score));
    }
    SharedString::from(parts.join(" · "))
}

/// Dados do badge para um slot (None = sem upgrades nesse slot / sem Done).
pub fn slot_badge_data(slot: &str, snap: &UpgradesLoad) -> Option<UpgradeBadgeData> {
    let items = snap.items();
    if items.is_empty() {
        return None;
    }
    let mut for_slot: Vec<&UpgradeItem> = items
        .iter()
        .filter(|u| u.slot.as_deref() == Some(slot))
        .collect();
    if for_slot.is_empty() {
        return None;
    }
    for_slot.sort_by(|a, b| b.score.total_cmp(&a.score));
    let best = for_slot[0];
    let tip_lines: Vec<SharedString> = for_slot
        .iter()
        .take(5)
        .map(|u| {
            SharedString::from(format!(
                "{} · {}",
                u.name,
                best_gain_label(u)
            ))
        })
        .collect();
    Some(UpgradeBadgeData {
        count: for_slot.len(),
        best_gain_label: best_gain_label(best),
        tip_lines,
    })
}

/// Tooltip simples (lista de linhas) p/ o badge do slot.
struct UpgradeBadgeTip {
    th: Theme,
    title: SharedString,
    lines: Vec<SharedString>,
}

impl gpui::Render for UpgradeBadgeTip {
    fn render(&mut self, _w: &mut gpui::Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let mut col = div()
            .flex()
            .flex_col()
            .gap_0p5()
            .bg(self.th.bg_0)
            .border_1()
            .border_color(self.th.line_2)
            .rounded_xs()
            .px_2()
            .py_1()
            .max_w(px(280.0))
            .child(
                div()
                    .text_color(self.th.c_rare)
                    .font_family(FONT)
                    .text_size(px(11.0))
                    .child(self.title.clone()),
            );
        for line in &self.lines {
            col = col.child(
                div()
                    .text_color(self.th.fg_0)
                    .font_family(FONT)
                    .text_size(px(11.0))
                    .child(line.clone()),
            );
        }
        col
    }
}

/// Badge «▲ N» no canto do slot; hover = top upgrades desse slot.
pub fn slot_upgrade_badge(
    th: &Theme,
    slot: &str,
    snap: &UpgradesLoad,
    cx: &mut Context<ExileApp>,
) -> Option<AnyElement> {
    let data = slot_badge_data(slot, snap)?;
    let tip_title = SharedString::from(ui::tf("{} · best {}", &[&data.count, &data.best_gain_label]));
    let tip_lines = data.tip_lines.clone();
    let th_tip = th.clone();
    let _ = cx; // tooltip usa App, não Context<ExileApp>
    Some(
        div()
            .id(SharedString::from(format!("upg-badge-{slot}")))
            .child(upgrade_badge(th, &data))
            .tooltip(move |_w, app| {
                let th = th_tip.clone();
                let title = tip_title.clone();
                let lines = tip_lines.clone();
                app.new(|_| UpgradeBadgeTip {
                    th,
                    title,
                    lines,
                })
                .into()
            })
            .into_any_element(),
    )
}

const SUGGESTED_TOP_N: usize = 12;

fn list_state_from_load(
    game: &str,
    tabs: &TabsLoad,
    upgrades: &UpgradesLoad,
    host: &Entity<ExileApp>,
) -> UpgradeListState {
    if game != "poe1" || matches!(tabs, TabsLoad::BlockedPoE2) {
        return UpgradeListState::Blocked(SharedString::from(
            ui::t("PoE2 stash API still closed — upgrades only in PoE1 for now."),
        ));
    }
    match upgrades {
        UpgradesLoad::Idle => UpgradeListState::NotSearched,
        UpgradesLoad::Loading { progress, items } => UpgradeListState::Loading {
            progress: SharedString::from(progress.clone()),
            total: items.len(),
            cards: items
                .iter()
                .take(SUGGESTED_TOP_N)
                .enumerate()
                .map(|(i, u)| card_data_at(u, i, Some(host)))
                .collect(),
        },
        UpgradesLoad::Err(e) => UpgradeListState::Error(SharedString::from(ui::i18n::tr(e))),
        UpgradesLoad::Done(items) if items.is_empty() => UpgradeListState::Empty,
        UpgradesLoad::Done(items) => {
            let cards: Vec<UpgradeCardData> = items
                .iter()
                .take(SUGGESTED_TOP_N)
                .enumerate()
                .map(|(i, u)| card_data_at(u, i, Some(host)))
                .collect();
            UpgradeListState::Ready {
                total: items.len(),
                cards,
            }
        }
    }
}

/// Refresh manual (o auto-scan corre em `ExileApp::ensure_upgrades_scan`).
fn start_items_upgrade_search(app: &mut ExileApp, cx: &mut Context<ExileApp>) {
    app.ensure_upgrades_scan(true, cx);
}

fn preset_label(p: UpgradePreset) -> &'static str {
    match p {
        UpgradePreset::Balanced => ui::t("Balanced"),
        UpgradePreset::Mapping => ui::t("Mapping"),
        UpgradePreset::Bossing => ui::t("Bossing"),
    }
}

/// Margens de perda de EHP/Max Hit oferecidas no selector (fracção).
const LOSS_CHOICES: [f64; 4] = [0.0, 0.02, 0.05, 0.10];

/// Selector de preset + margem de perda tolerada (gravado por personagem).
fn rules_controls(th: &Theme, rules: &UpgradeRules, cx: &mut Context<ExileApp>) -> gpui::Div {
    let label = |text: &'static str| {
        div()
            .text_color(th.ramp_2)
            .font_family(FONT)
            .text_size(px(11.0))
            .child(ui::t(text))
    };
    let mut presets = div().flex().flex_wrap().items_center().gap_1().child(label("Ranking"));
    for p in UpgradePreset::ALL {
        let next = rules.with_preset(p);
        presets = presets.child(
            div()
                .id(SharedString::from(format!("upg-preset-{p:?}")))
                .cursor_pointer()
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.set_upgrade_rules(next.clone(), cx);
                }))
                .child(button(th, preset_label(p), rules.preset == p)),
        );
    }
    let mut margin = div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_1()
        .child(label("Max EHP / Max Hit loss"));
    for m in LOSS_CHOICES {
        let next = UpgradeRules { max_defence_loss: m, ..rules.clone() };
        let selected = (rules.max_defence_loss - m).abs() < 1e-9;
        margin = margin.child(
            div()
                .id(SharedString::from(format!("upg-loss-{}", (m * 100.0).round() as i64)))
                .cursor_pointer()
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.set_upgrade_rules(next.clone(), cx);
                }))
                .child(button(th, format!("{:.0}%", m * 100.0), selected)),
        );
    }
    div().flex().flex_col().gap_1().child(presets).child(margin)
}

/// Painel visível no Items: auto-scan + botão só como refresh.
pub fn suggested_panel(
    th: &Theme,
    game: &str,
    tabs: &TabsLoad,
    upgrades: &UpgradesLoad,
    rules: &UpgradeRules,
    cx: &mut Context<ExileApp>,
) -> AnyElement {
    let host = cx.entity();
    let state = list_state_from_load(game, tabs, upgrades, &host);
    let waiting_tabs = matches!(tabs, TabsLoad::Idle | TabsLoad::Loading) && game == "poe1";

    // Topo fixo (selector de preset/margem + refresh + estado das tabs); só a
    // lista por baixo faz scroll, para o selector nunca sair do ecrã.
    let mut header = div().flex().flex_col().gap_2().flex_none();
    let can_search = game == "poe1" && !matches!(tabs, TabsLoad::BlockedPoE2);
    if can_search {
        let btn_label = if upgrades.is_running() {
            ui::t("Searching…")
        } else {
            ui::t("Refresh upgrades")
        };
        header = header.child(rules_controls(th, rules, cx)).child(
            div()
                .id("items-find-upgrades")
                .cursor_pointer()
                .on_click(cx.listener(|app, _, _, cx| {
                    start_items_upgrade_search(app, cx);
                }))
                .child(button(th, btn_label, !upgrades.is_running())),
        );
    }
    if waiting_tabs && matches!(upgrades, UpgradesLoad::Idle) {
        header = header.child(spinner(
            th,
            Some(ui::t("Loading stash tabs — the scan runs on its own…")),
        ));
    } else if matches!(tabs, TabsLoad::Loading) {
        header = header.child(spinner(th, Some(ui::t("Loading stash tabs…"))));
    }

    let list = div()
        .id("items-upgrades-suggested-list")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .child(upgrade_list(th, ui::t("Suggested upgrades"), &state));

    let box_ = panel_container(th)
        .id("items-upgrades-suggested")
        .gap_2()
        .flex_1()
        .min_h_0()
        .child(header)
        .child(list);

    box_.into_any_element()
}


#[derive(serde::Serialize, serde::Deserialize)]
struct UpgradesCacheFile {
    game: String,
    character: String,
    league: String,
    items: Vec<UpgradeItem>,
}

fn cache_path(game: &str, character: &str) -> PathBuf {
    let safe: String = character
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".into());
    PathBuf::from(home)
        .join(".cache/exilepanel")
        .join(format!("upgrades-{game}-{safe}.json"))
}

/// Cache da última pesquisa desta personagem (mesmo league). Instantâneo no reopen.
pub fn load_upgrades_cache(game: &str, character: &str, league: &str) -> Option<Vec<UpgradeItem>> {
    let raw = std::fs::read_to_string(cache_path(game, character)).ok()?;
    let file: UpgradesCacheFile = serde_json::from_str(&raw).ok()?;
    if file.game != game || file.character != character || file.league != league {
        return None;
    }
    Some(file.items)
}

pub fn save_upgrades_cache(game: &str, character: &str, league: &str, items: &[UpgradeItem]) {
    let path = cache_path(game, character);
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let file = UpgradesCacheFile {
        game: game.to_string(),
        character: character.to_string(),
        league: league.to_string(),
        items: items.to_vec(),
    };
    if let Ok(json) = serde_json::to_string(&file) {
        let _ = std::fs::write(path, json);
    }
}
