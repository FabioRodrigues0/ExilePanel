//! Ecrã Stashes — wealth da conta + sell-finder por tab.
//!
//! Extrai estado/fetch/render de `main.rs`. Gate PoE2 na orquestração (API de
//! stash da GGG ainda PoE1-only). Cálculo via `core::account::wealth`.
//! UI composta com componentes `ui` (panel, button, badge, spinner, …).

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use core::account::pricing::{self, CurrencyValueResult, NinjaCache, PricedItem};
use core::account::ggg_limit;
use core::account::stash::{self, list_tabs, StashTab};
use core::account::stashsage;
use core::account::wealth::{
    self, AccountValueSnapshot, CachedSnapshot, SellItem, SellTabResult,
};
use core::account::upgrades::UpgradeItem;
use core::build_view::{ItemView, ModLineView, PropView};

use gpui::{
    div, prelude::*, px, AnyElement, Context, Entity, SharedString,
};
use ui::{
    badge, bar_chart, button, error_text, kv_row, muted_hint, panel_container, section_label,
    selectable_row, selectable_row_labels, spinner, valued_item_grid, valued_item_list,
    wealth_totals, BarDatum, ValuedItem, ValuedItemTooltip, FONT,
};
use ui::theme::Theme;

use crate::auth;
use crate::items_screen::ItemTip;
use crate::ExileApp;

fn ninja_cache() -> &'static NinjaCache {
    static CACHE: OnceLock<NinjaCache> = OnceLock::new();
    CACHE.get_or_init(pricing::new_cache)
}

pub enum TabsLoad {
    Idle,
    /// PoE2: API de stash ainda fechada — mensagem, sem pedido HTTP.
    BlockedPoE2,
    Loading,
    Done(Vec<StashTab>),
    Err(String),
}

pub enum WealthLoad {
    Idle,
    Loading,
    Done(CurrencyValueResult),
    Err(String),
}

pub enum SellLoad {
    Idle,
    Loading,
    Done(SellTabResult),
    Err(String),
}

/// Resultado de `stash_upgrades` (Stashes + filtro no Items).
#[derive(Clone)]
pub enum UpgradesLoad {
    Idle,
    /// Scan em curso: `progress` é o texto "N/M tabs", `items` já encontrados
    /// (ou cache da última pesquisa, até a primeira tab nova chegar).
    Loading {
        progress: String,
        items: Vec<UpgradeItem>,
    },
    Done(Vec<UpgradeItem>),
    Err(String),
}

impl UpgradesLoad {
    pub fn is_running(&self) -> bool {
        matches!(self, Self::Loading { .. })
    }

    pub fn items(&self) -> &[UpgradeItem] {
        match self {
            Self::Loading { items, .. } | Self::Done(items) => items,
            _ => &[],
        }
    }
}

/// Preço temporário dos rares (StashSage, só PoE2) para a tab escolhida.
#[derive(Clone, Debug, PartialEq)]
pub enum TempPriceStatus {
    Idle,
    /// Sem chave: nada vai à rede.
    NoKey,
    /// A liga activa não tem modelo no StashSage.
    NoLeague,
    Running,
    Done(usize),
    Err(String),
}

#[derive(Default)]
struct TempSnap {
    status: Option<TempPriceStatus>,
    /// Janelas terminadas com combinações novas (a UI reavalia a tab).
    new_prices: usize,
}

type TabsSlot = Arc<Mutex<Option<Result<Vec<StashTab>, String>>>>;
type WealthSlot = Arc<Mutex<Option<Result<CurrencyValueResult, String>>>>;
type SellSlot = Arc<Mutex<Option<Result<SellTabResult, String>>>>;

pub struct StashScreen {
    pub tabs: TabsLoad,
    pub wealth: WealthLoad,
    pub history: Vec<AccountValueSnapshot>,
    pub latest: Option<CachedSnapshot>,
    pub sell: SellLoad,
    pub selected_tab_id: Option<String>,
    pub selected_tab_name: Option<String>,
    pub upgrades: UpgradesLoad,
    /// Última tab usada em `start_stash_upgrades` (ecrã Items).
    pub upgrades_tab_id: Option<String>,
    /// Já correu o load inicial (snapshot + tabs) nesta sessão do ecrã.
    entered: bool,
    /// `EXILEPANEL_START_STASH_TAB` já foi aplicado (só uma vez).
    start_stash_tab_applied: bool,
    /// Progresso do valor da conta: (tab actual, total).
    wealth_progress: Arc<Mutex<Option<(usize, usize)>>>,
    /// Preço temporário dos rares (PoE2).
    pub temp_price: TempPriceStatus,
    temp_running: Arc<AtomicBool>,
    /// Tabs já cotadas no StashSage nesta sessão (jogo|liga|tab).
    temp_done: HashSet<String>,
    /// Há chave StashSage (lida ao entrar no ecrã; nunca mostrada).
    stashsage_key: bool,
}

impl Default for StashScreen {
    fn default() -> Self {
        Self::new()
    }
}

impl StashScreen {
    pub fn new() -> Self {
        Self {
            tabs: TabsLoad::Idle,
            wealth: WealthLoad::Idle,
            history: vec![],
            latest: None,
            sell: SellLoad::Idle,
            selected_tab_id: None,
            selected_tab_name: None,
            upgrades: UpgradesLoad::Idle,
            upgrades_tab_id: None,
            entered: false,
            start_stash_tab_applied: false,
            wealth_progress: Arc::new(Mutex::new(None)),
            temp_price: TempPriceStatus::Idle,
            temp_running: Arc::new(AtomicBool::new(false)),
            temp_done: HashSet::new(),
            stashsage_key: false,
        }
    }

    /// Lazy-load ao abrir o separador Stashes.
    pub fn on_enter(&mut self, cx: &mut Context<ExileApp>) {
        if !self.entered {
            self.entered = true;
            self.reload_cached();
            self.stashsage_key = stashsage::read_api_key().is_some();
        }
        if matches!(self.tabs, TabsLoad::Idle) {
            self.start_tabs_fetch(cx);
        }
        self.maybe_auto_start_stash_tab(cx);
    }

    /// Dev: `EXILEPANEL_START_STASH_TAB` = id, nome ou índice → avalia a tab
    /// uma vez (prints no Wayland sem clicar). Não corre em loop.
    fn maybe_auto_start_stash_tab(&mut self, cx: &mut Context<ExileApp>) {
        if self.start_stash_tab_applied {
            return;
        }
        let Ok(raw) = std::env::var("EXILEPANEL_START_STASH_TAB") else {
            return;
        };
        let key = raw.trim();
        if key.is_empty() {
            return;
        }
        let TabsLoad::Done(tabs) = &self.tabs else {
            return;
        };
        let pick = resolve_start_stash_tab(tabs, key);
        self.start_stash_tab_applied = true;
        match pick {
            Some((id, name)) => {
                self.start_sell_eval(id, name, cx);
            }
            None => {
                eprintln!(
                    "[stash] EXILEPANEL_START_STASH_TAB={raw:?} não corresponde a nenhuma tab"
                );
            }
        }
    }

    fn reload_cached(&mut self) {
        crate::perf::time("stash.reload_cached", || {
            let game = auth::game();
            let league = auth::league();
            if let Ok(conn) = core::db::open_file(auth::user_db_path()) {
                self.latest = wealth::get_latest_snapshot(&conn, &game, &league)
                    .ok()
                    .flatten();
                self.history = wealth::get_value_history(&conn, &game, &league).unwrap_or_default();
            }
        });
    }

    pub fn start_tabs_fetch(&mut self, cx: &mut Context<ExileApp>) {
        if auth::game() != "poe1" {
            self.tabs = TabsLoad::BlockedPoE2;
            cx.notify();
            return;
        }
        self.tabs = TabsLoad::Loading;
        let slot: TabsSlot = Arc::new(Mutex::new(None));
        let worker_slot = slot.clone();
        std::thread::spawn(move || {
            let rt = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(rt) => rt,
                Err(e) => {
                    *worker_slot.lock().unwrap() = Some(Err(format!("runtime: {e}")));
                    return;
                }
            };
            let res = rt.block_on(async {
                let client = reqwest::Client::new();
                let token = auth::access_token(&client).await?;
                let league = auth::league();
                list_tabs(&client, &token, &league).await
            });
            if let Ok(mut g) = worker_slot.lock() {
                *g = Some(res);
            }
        });

        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(300))
                .await;
            let taken = slot.lock().ok().and_then(|mut g| g.take());
            if taken.is_none() {
                // Repinta para a mensagem «à espera do limite» contar.
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
                continue;
            }
            if let Some(res) = taken {
                let _ = this.update(cx, |app, cx| {
                    match res {
                        Ok(tabs) => {
                            app.stashes.tabs = TabsLoad::Done(tabs);
                            app.stashes.maybe_auto_start_stash_tab(cx);
                        }
                        Err(e) => app.stashes.tabs = TabsLoad::Err(e),
                    }
                    cx.notify();
                });
                break;
            }
        })
        .detach();
    }

    pub fn start_wealth_calc(&mut self, cx: &mut Context<ExileApp>) {
        if auth::game() != "poe1" {
            self.wealth = WealthLoad::Err(
                ui::t("stash only works in PoE1 for now (the official GGG API is PoE1-only) — switch the game in Settings")
                    .into(),
            );
            cx.notify();
            return;
        }
        if matches!(self.wealth, WealthLoad::Loading) {
            return;
        }
        self.wealth = WealthLoad::Loading;
        if let Ok(mut p) = self.wealth_progress.lock() {
            *p = None;
        }
        let progress = self.wealth_progress.clone();
        let slot: WealthSlot = Arc::new(Mutex::new(None));
        let worker_slot = slot.clone();
        std::thread::spawn(move || {
            let rt = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(rt) => rt,
                Err(e) => {
                    *worker_slot.lock().unwrap() = Some(Err(format!("runtime: {e}")));
                    return;
                }
            };
            let res = rt.block_on(async {
                let client = reqwest::Client::new();
                let token = auth::access_token(&client).await?;
                let league = auth::league();
                let game = auth::game();
                let mut conn = core::db::open_file(auth::user_db_path())?;
                wealth::get_currency_value(
                    &client,
                    &token,
                    &league,
                    &game,
                    ninja_cache(),
                    &mut conn,
                    &|i, n| {
                        if let Ok(mut p) = progress.lock() {
                            *p = Some((i, n));
                        }
                    },
                )
                .await
            });
            if let Ok(mut g) = worker_slot.lock() {
                *g = Some(res);
            }
        });

        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(400))
                .await;
            let taken = slot.lock().ok().and_then(|mut g| g.take());
            if taken.is_none() {
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
                continue;
            }
            if let Some(res) = taken {
                let _ = this.update(cx, |app, cx| {
                    match res {
                        Ok(result) => {
                            app.stashes.wealth = WealthLoad::Done(result);
                            app.stashes.reload_cached();
                        }
                        Err(e) => app.stashes.wealth = WealthLoad::Err(e),
                    }
                    cx.notify();
                });
                break;
            }
        })
        .detach();
    }

    pub fn start_sell_eval(&mut self, tab_id: String, tab_name: String, cx: &mut Context<ExileApp>) {
        if auth::game() != "poe1" {
            self.sell = SellLoad::Err(
                ui::t("stash only works in PoE1 for now (the official GGG API is PoE1-only)").into(),
            );
            cx.notify();
            return;
        }
        let same_tab = self.selected_tab_id.as_deref() == Some(tab_id.as_str());
        self.selected_tab_id = Some(tab_id.clone());
        self.selected_tab_name = Some(tab_name);
        // Reavaliar a mesma tab (preços temporários novos) não apaga a grelha.
        if !(same_tab && matches!(self.sell, SellLoad::Done(_))) {
            self.sell = SellLoad::Loading;
        }
        if !same_tab {
            self.temp_price = TempPriceStatus::Idle;
        }
        let slot: SellSlot = Arc::new(Mutex::new(None));
        let worker_slot = slot.clone();
        std::thread::spawn(move || {
            let rt = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(rt) => rt,
                Err(e) => {
                    *worker_slot.lock().unwrap() = Some(Err(format!("runtime: {e}")));
                    return;
                }
            };
            let res = rt.block_on(async {
                let client = reqwest::Client::new();
                let token = auth::access_token(&client).await?;
                let league = auth::league();
                let game = auth::game();
                let conn = core::db::open_file(auth::user_db_path())?;
                wealth::evaluate_tab_for_sale(
                    &client,
                    &token,
                    &league,
                    &game,
                    &tab_id,
                    ninja_cache(),
                    &conn,
                )
                .await
            });
            if let Ok(mut g) = worker_slot.lock() {
                *g = Some(res);
            }
        });

        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(300))
                .await;
            let taken = slot.lock().ok().and_then(|mut g| g.take());
            if taken.is_none() {
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
                continue;
            }
            if let Some(res) = taken {
                let _ = this.update(cx, |app, cx| {
                    app.stashes.sell = match res {
                        Ok(r) => {
                            prefetch_sell_icons(&r, cx);
                            SellLoad::Done(r)
                        }
                        Err(e) => SellLoad::Err(e),
                    };
                    app.stashes.maybe_start_temp_prices(cx);
                    cx.notify();
                });
                break;
            }
        })
        .detach();
    }
}

impl StashScreen {
    /// PoE2: depois de avaliar uma tab, cota os rares no StashSage em
    /// background (30 pedidos / 60 s, sem bloquear a UI) e reavalia a tab
    /// (da cache, sem voltar à GGG) quando chegam preços novos. PoE1 e sem
    /// chave: nada vai à rede.
    fn maybe_start_temp_prices(&mut self, cx: &mut Context<ExileApp>) {
        let game = auth::game();
        if !stashsage::game_supported(&game) {
            return;
        }
        if !self.stashsage_key {
            self.temp_price = TempPriceStatus::NoKey;
            return;
        }
        let Some(tab_id) = self.selected_tab_id.clone() else {
            return;
        };
        let league = auth::league();
        let done_key = format!("{game}|{league}|{tab_id}");
        if self.temp_done.contains(&done_key) || self.temp_running.load(Ordering::SeqCst) {
            return;
        }
        let items: Vec<stashsage::RareInput> = match stash::tab_cache().lock().ok().and_then(|c| {
            c.get(&game, &league, &tab_id, stash::TAB_CACHE_TTL, std::time::SystemTime::now())
        }) {
            Some((tab, _)) => tab
                .items
                .unwrap_or_default()
                .iter()
                .filter_map(stashsage::RareInput::from_stash)
                .collect(),
            None => return,
        };
        if items.is_empty() {
            return;
        }
        self.temp_done.insert(done_key);
        self.temp_running.store(true, Ordering::SeqCst);
        self.temp_price = TempPriceStatus::Running;

        let snap: Arc<Mutex<TempSnap>> = Arc::new(Mutex::new(TempSnap::default()));
        let worker = snap.clone();
        let running = self.temp_running.clone();
        std::thread::spawn(move || {
            let set = |st: TempPriceStatus| {
                if let Ok(mut g) = worker.lock() {
                    g.status = Some(st);
                }
            };
            let rt = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
                Ok(rt) => rt,
                Err(e) => {
                    set(TempPriceStatus::Err(format!("runtime: {e}")));
                    running.store(false, Ordering::SeqCst);
                    return;
                }
            };
            let res = rt.block_on(async {
                let http = reqwest::Client::builder()
                    .timeout(Duration::from_secs(30))
                    .build()
                    .map_err(|e| e.to_string())?;
                let Some(client) = stashsage::StashSageClient::from_env(http) else {
                    return Ok(stashsage::BackgroundOutcome::NoApiKey);
                };
                let known = client.leagues().await.map_err(|e| e.to_string())?;
                let ss_league = stashsage::match_league(&league, &known);
                let conn = core::db::open_file(auth::user_db_path())?;
                stashsage::price_rares_background(
                    &conn,
                    Some(&client),
                    &game,
                    ss_league.as_deref(),
                    &items,
                    |n| {
                        if n > 0 {
                            if let Ok(mut g) = worker.lock() {
                                g.new_prices += 1;
                            }
                        }
                    },
                )
                .await
            });
            set(match res {
                Ok(stashsage::BackgroundOutcome::Done { priced_combos }) => TempPriceStatus::Done(priced_combos),
                Ok(stashsage::BackgroundOutcome::NoApiKey) => TempPriceStatus::NoKey,
                Ok(stashsage::BackgroundOutcome::NoLeague) => TempPriceStatus::NoLeague,
                Ok(stashsage::BackgroundOutcome::Unsupported) => TempPriceStatus::Idle,
                Err(e) => TempPriceStatus::Err(e),
            });
            running.store(false, Ordering::SeqCst);
        });

        cx.spawn(async move |this, cx| {
            let mut seen = 0usize;
            loop {
                cx.background_executor().timer(Duration::from_millis(1000)).await;
                let (status, new_prices) = match snap.lock() {
                    Ok(g) => (g.status.clone(), g.new_prices),
                    Err(_) => break,
                };
                let revalue = new_prices > seen;
                seen = new_prices;
                let finished = status.is_some();
                let alive = this.update(cx, |app, cx| {
                    if let Some(st) = status {
                        app.stashes.temp_price = st;
                    }
                    if revalue || finished {
                        if let (Some(id), Some(name)) =
                            (app.stashes.selected_tab_id.clone(), app.stashes.selected_tab_name.clone())
                        {
                            app.stashes.start_sell_eval(id, name, cx);
                        }
                    }
                    cx.notify();
                });
                if finished || alive.is_err() {
                    break;
                }
            }
        })
        .detach();
    }
}

/// «à espera do limite da GGG (Ns)» se um pedido à stash está parado no limite.
pub fn ggg_wait_hint() -> Option<String> {
    ggg_limit::stash_wait_secs().map(|s| ui::tf("waiting for the GGG rate limit ({}s)", &[&s]))
}

fn age_label(secs: u64) -> String {
    if secs < 60 {
        ui::t("tab loaded just now").to_string()
    } else {
        ui::tf("tab loaded {} min ago", &[&(secs / 60)])
    }
}

/// Resolve `EXILEPANEL_START_STASH_TAB` contra a lista de tabs.
fn resolve_start_stash_tab(tabs: &[StashTab], key: &str) -> Option<(String, String)> {
    if let Some(t) = tabs.iter().find(|t| t.id == key) {
        return Some((t.id.clone(), t.name.clone()));
    }
    let key_l = key.to_lowercase();
    if let Some(t) = tabs.iter().find(|t| t.name.to_lowercase() == key_l) {
        return Some((t.id.clone(), t.name.clone()));
    }
    if let Ok(idx) = key.parse::<usize>() {
        if let Some(t) = tabs.get(idx) {
            return Some((t.id.clone(), t.name.clone()));
        }
    }
    None
}

fn icon_cached_path(raw: Option<&str>) -> Option<std::path::PathBuf> {
    raw.and_then(crate::icons::resolve)
        .and_then(|r| crate::icons::cached(&r))
}

fn prefetch_sell_icons(r: &SellTabResult, cx: &mut Context<ExileApp>) {
    let urls: Vec<String> = r
        .items
        .iter()
        .filter_map(|it| it.icon.as_deref())
        .filter_map(crate::icons::resolve)
        .filter(|u| crate::icons::cached(u).is_none())
        .collect();
    if urls.is_empty() {
        return;
    }
    let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let d2 = done.clone();
    std::thread::spawn(move || {
        crate::icons::download_all(&urls);
        d2.store(true, std::sync::atomic::Ordering::SeqCst);
    });
    cx.spawn(async move |this, cx| loop {
        cx.background_executor()
            .timer(Duration::from_millis(400))
            .await;
        if done.load(std::sync::atomic::Ordering::SeqCst) {
            let _ = this.update(cx, |_, cx| cx.notify());
            break;
        }
    })
    .detach();
}

pub fn render(
    th: &Theme,
    screen: &StashScreen,
    cx: &mut Context<ExileApp>,
) -> AnyElement {
    let mut root = div()
        .id("stash-screen")
        .flex()
        .flex_col()
        .gap_3()
        .p_3()
        .size_full()
        .overflow_y_scroll()
        .font_family(FONT)
        .text_color(th.fg_0)
        .child(
            div()
                .text_color(th.c_rare)
                .font_family(FONT)
                .text_size(px(18.0))
                .child("Stashes"),
        );

    // Upgrades só no ecrã Items (feedback 28 nov 12:01).
    root = root.child(wealth_section(th, screen, cx));
    root = root.child(history_section(th, screen));
    root = root.child(tabs_and_sell(th, screen, cx));
    root.into_any_element()
}

fn wealth_section(th: &Theme, screen: &StashScreen, cx: &mut Context<ExileApp>) -> AnyElement {
    let calc_btn = div()
        .id("stash-calc-wealth")
        .on_click(cx.listener(|app, _, _, cx| {
            app.stashes.start_wealth_calc(cx);
            cx.notify();
        }))
        .child(button(th, ui::t("Calculate value"), true));

    let mut box_ = panel_container(th)
        .gap_2()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(section_label(th, ui::t("Account value")))
                .child(calc_btn),
        );

    match &screen.wealth {
        WealthLoad::Loading => {
            let progress = screen.wealth_progress.lock().ok().and_then(|g| *g);
            let text = ggg_wait_hint()
                .or_else(|| progress.map(|(i, n)| ui::tf("loading tab {} of {}", &[&i, &n])))
                .unwrap_or_else(|| ui::t("Calculating… (may take minutes — GGG rate limit)").to_string());
            box_ = box_.child(spinner(th, Some(text.as_str())));
        }
        WealthLoad::Err(e) => {
            box_ = box_.child(error_text(th, e.clone()));
        }
        WealthLoad::Done(r) => {
            box_ = box_.child(wealth_totals(
                th,
                r.total_primary,
                &r.primary_currency,
                r.total_secondary,
                &r.secondary_currency,
                None,
            )); // caption: Option<SharedString>
            box_ = box_.child(priced_items_list(th, &r.items, &r.primary_currency));
            if !r.tabs.is_empty() {
                box_ = box_.child(tabs_breakdown(th, r));
            }
        }
        WealthLoad::Idle => {
            if let Some(snap) = &screen.latest {
                box_ = box_.child(wealth_totals(
                    th,
                    snap.total_primary,
                    &snap.primary_currency,
                    snap.total_secondary,
                    &snap.secondary_currency,
                    Some(SharedString::from(ui::tf("last snapshot · {}", &[&snap.taken_at]))),
                ));
                box_ = box_.child(priced_items_list(
                    th,
                    &snap.items,
                    &snap.primary_currency,
                ));
            } else {
                box_ = box_.child(muted_hint(
                    th,
                    ui::t("No snapshot — click «Calculate value» (PoE1)."),
                ));
            }
        }
    }

    box_.into_any_element()
}

fn rarity_from_frame(frame: u8) -> &'static str {
    match frame {
        1 => "magic",
        2 => "rare",
        3 | 9 => "unique",
        5 => "currency",
        6 => "divination",
        _ => "normal",
    }
}

fn push_mods(out: &mut Vec<ModLineView>, kind: &str, texts: &[String], start: &mut i64) {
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

/// `SellItem` → `ItemView` p/ reutilizar `ItemTip` (sem contrib).
fn sell_item_to_view(it: &SellItem, idx: usize) -> ItemView {
    let mut mods = Vec::new();
    let mut i = 0i64;
    push_mods(&mut mods, "enchant", &it.enchant_mods, &mut i);
    push_mods(&mut mods, "implicit", &it.implicit_mods, &mut i);
    push_mods(&mut mods, "rune", &it.rune_mods, &mut i);
    push_mods(&mut mods, "explicit", &it.explicit_mods, &mut i);
    let named = !it.name.is_empty() && it.name != it.type_line;
    ItemView {
        item_id: format!("sell:{idx}:{}", it.name),
        slot: None,
        rarity: Some(rarity_from_frame(it.frame_type).to_string()),
        name: named.then(|| it.name.clone()),
        base_type: it
            .base_type
            .clone()
            .or_else(|| Some(it.type_line.clone())),
        ilvl: Some(it.ilvl as i64),
        quality: None,
        corrupted: it.corrupted,
        icon: it.icon.clone(),
        properties: it
            .temp_origin
            .iter()
            .map(|o| PropView {
                name: ui::t("Temporary estimate (StashSage)").to_string(),
                values: vec![o.clone()],
                display_mode: 0,
            })
            .collect(),
        requirements: vec![],
        mods,
        sockets: vec![],
        container: "pool".into(),
        x: None,
    }
}

fn sell_item_tooltip(it: &SellItem, idx: usize, host: Entity<ExileApp>) -> ValuedItemTooltip {
    let tip = sell_item_to_view(it, idx);
    Arc::new(move |_window, app| {
        let th = host.read_with(app, |exile, _| exile.theme.clone());
        let tip = tip.clone();
        app.new(|cx| ItemTip::new(tip, th, None, "", None, cx))
            .into()
    })
}

fn priced_items_list(th: &Theme, items: &[PricedItem], currency: &str) -> AnyElement {
    let rows: Vec<ValuedItem> = items
        .iter()
        .take(40)
        .map(|it| ValuedItem {
            name: SharedString::from(it.name.clone()),
            subtitle: Some(SharedString::from(format!("×{}", it.quantity))),
            source: None,
            value_label: SharedString::from(format!("{:.1} {}", it.total_value, currency)),
            tooltip: None,
            rarity: None,
            icon_path: icon_cached_path(it.icon.as_deref()),
        })
        .collect();

    let mut col = div()
        .flex()
        .flex_col()
        .gap_1()
        .mt_1()
        .child(section_label(th, ui::t("Items (aggregated)")))
        .child(valued_item_list(th, "stash-items-breakdown", &rows, 180.0));
    if items.len() > 40 {
        col = col.child(muted_hint(
            th,
            ui::tf("… +{} items", &[&(items.len() - 40)]),
        ));
    }
    col.into_any_element()
}

fn tabs_breakdown(th: &Theme, r: &CurrencyValueResult) -> AnyElement {
    let mut col = div()
        .flex()
        .flex_col()
        .gap_0p5()
        .mt_2()
        .child(section_label(th, ui::t("By tab")));
    for t in r.tabs.iter().filter(|t| t.value > 0.0).take(20) {
        col = col.child(kv_row(
            th,
            t.tab_name.clone(),
            format!("{:.1} {}", t.value, r.primary_currency),
        ));
    }
    col.into_any_element()
}

fn history_section(th: &Theme, screen: &StashScreen) -> AnyElement {
    let mut box_ = panel_container(th)
        .gap_2()
        .child(section_label(th, ui::t("History")));

    if screen.history.is_empty() {
        box_ = box_.child(muted_hint(th, ui::t("No snapshots in this league yet.")));
        return box_.into_any_element();
    }

    let start = screen.history.len().saturating_sub(12);
    let bars: Vec<BarDatum> = screen.history[start..]
        .iter()
        .map(|h| {
            let label = h.taken_at.get(..16).unwrap_or(&h.taken_at);
            BarDatum {
                label: SharedString::from(label.to_string()),
                value: h.total_primary,
                value_label: SharedString::from(format!(
                    "{:.0} {}",
                    h.total_primary, h.primary_currency
                )),
            }
        })
        .collect();

    box_ = box_.child(bar_chart(th, &bars, 200.0));
    box_.into_any_element()
}

fn tabs_and_sell(th: &Theme, screen: &StashScreen, cx: &mut Context<ExileApp>) -> AnyElement {
    let mut row = div().flex().gap_3().w_full().min_h(px(220.0));

    // Coluna de tabs estreita — o espaço vai para a grelha de items.
    let mut left = panel_container(th)
        .gap_1()
        .w(px(148.0))
        .flex_shrink_0()
        .child(section_label(th, "Tabs"));

    match &screen.tabs {
        TabsLoad::Idle | TabsLoad::Loading => {
            let text = ggg_wait_hint().unwrap_or_else(|| ui::t("Loading…").to_string());
            left = left.child(spinner(th, Some(text.as_str())));
        }
        TabsLoad::BlockedPoE2 => {
            left = left.child(muted_hint(
                th,
                ui::t("PoE2 stash API closed — switch to PoE1 in Settings."),
            ));
        }
        TabsLoad::Err(e) => {
            left = left.child(error_text(th, e.clone()));
        }
        TabsLoad::Done(tabs) => {
            left = left.child(
                badge(th, format!("{}", tabs.len()), Some(th.c_rare)).into_any_element(),
            );
            let mut list = div()
                .id("stash-tabs-list")
                .flex()
                .flex_col()
                .gap_0p5()
                .max_h(px(420.0))
                .overflow_y_scroll();
            for t in tabs {
                let id = t.id.clone();
                let name = t.name.clone();
                let type_line = t.type_line.clone();
                let selected = screen.selected_tab_id.as_deref() == Some(id.as_str());
                // Nome truncado; type_line em texto pequeno (coluna estreita).
                let short_type = if type_line.len() > 10 {
                    format!("{}…", &type_line[..10])
                } else {
                    type_line
                };
                list = list.child(
                    selectable_row(th, selected)
                        .id(SharedString::from(format!("stash-tab-{id}")))
                        .overflow_hidden()
                        .on_click(cx.listener({
                            let id = id.clone();
                            let name = name.clone();
                            move |app, _, _, cx| {
                                app.stashes.start_sell_eval(id.clone(), name.clone(), cx);
                                cx.notify();
                            }
                        }))
                        .child(selectable_row_labels(th, name, short_type, selected)),
                );
            }
            left = left.child(list);
        }
    }

    let title = match &screen.selected_tab_name {
        Some(n) => format!("Sell-finder · {n}"),
        None => "Sell-finder".into(),
    };
    let mut right = panel_container(th)
        .gap_1()
        .flex_1()
        .min_w(px(0.0))
        .child(section_label(th, title))
        .child(muted_hint(th, rares_hint(screen)));

    match &screen.sell {
        SellLoad::Idle => {
            right = right.child(muted_hint(th, ui::t("Pick a tab on the left.")));
        }
        SellLoad::Loading => {
            let text = ggg_wait_hint().unwrap_or_else(|| ui::t("Valuing tab…").to_string());
            right = right.child(spinner(th, Some(text.as_str())));
        }
        SellLoad::Err(e) => {
            right = right.child(error_text(th, e.clone()));
        }
        SellLoad::Done(r) => {
            let priced = r.items.len().saturating_sub(r.unpriced);
            right = right.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(badge(
                        th,
                        format!("{} items", r.items.len()),
                        Some(th.ramp_2),
                    ))
                    .child(badge(
                        th,
                        ui::tf("{} valued", &[&priced]),
                        Some(th.ok),
                    ))
                    .child(badge(
                        th,
                        ui::tf("{} without value", &[&r.unpriced]),
                        Some(th.warn),
                    ))
                    .child(muted_hint(th, age_label(r.tab_age_secs))),
            );
            let host = cx.entity();
            let currency = r.primary_currency.as_str();
            let cards: Vec<ValuedItem> = r
                .items
                .iter()
                .enumerate()
                .map(|(idx, it)| {
                    let has_value = it.source != "none" && it.value > 0.0;
                    let temporary = it.source == "temporary";
                    ValuedItem {
                        name: SharedString::from(it.name.clone()),
                        subtitle: Some(SharedString::from(if temporary {
                            ui::tf("ilvl {} · temporary estimate", &[&it.ilvl])
                        } else {
                            format!("ilvl {}", it.ilvl)
                        })),
                        source: None,
                        value_label: SharedString::from(if has_value && temporary {
                            format!("~{:.1} {currency}", it.value)
                        } else if has_value {
                            format!("{:.1} {currency}", it.value)
                        } else {
                            "sem valor".into()
                        }),
                        tooltip: Some(sell_item_tooltip(it, idx, host.clone())),
                        rarity: Some(SharedString::from(rarity_from_frame(it.frame_type))),
                        icon_path: icon_cached_path(it.icon.as_deref()),
                    }
                })
                .collect();
            right = right.child(valued_item_grid(th, "stash-sell-grid", &cards, 420.0));
        }
    }

    row = row.child(left).child(right);
    row.into_any_element()
}

/// Texto do sell-finder sobre como os rares são avaliados.
fn rares_hint(screen: &StashScreen) -> String {
    if !stashsage::game_supported(&auth::game()) {
        return ui::t("Rares: base floor (ninja) + saved price-check — mod-based estimate paused.").to_string();
    }
    let base = ui::t("Rares: saved price-check > temporary estimate (StashSage) > base floor.");
    let extra = match &screen.temp_price {
        _ if !screen.stashsage_key => Some(ui::t("no StashSage key").to_string()),
        TempPriceStatus::NoKey => Some(ui::t("no StashSage key").to_string()),
        TempPriceStatus::NoLeague => Some(ui::t("this league has no StashSage model").to_string()),
        TempPriceStatus::Running => Some(ui::t("pricing rares in the background (StashSage)…").to_string()),
        TempPriceStatus::Done(n) => Some(ui::tf("{} temporary prices", &[n])),
        TempPriceStatus::Err(e) => Some(ui::tf("StashSage: {}", &[e])),
        TempPriceStatus::Idle => None,
    };
    match extra {
        Some(x) => format!("{base} · {x}"),
        None => base.to_string(),
    }
}
