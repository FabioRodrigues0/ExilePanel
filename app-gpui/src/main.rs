//! ExilePanel — app GPUI nativo (Wave 2).
//!
//! Liga a UI nativa (crate `ui`, componentes reutilizáveis) à lógica pura
//! (crate `core`, sem Tauri) por chamada de função direta — sem IPC. O ecrã
//! Price Check renderiza um item REAL parseado por `core::price_check::parser`.

mod auth;
mod brand_icon;
mod config_screen;
mod gems_screen;
mod icons;
mod item_editor;
mod items_screen;
mod overview_screen;
mod alt_tree;
mod passive_tree;
mod perf;
mod select_preview_ui;
mod stash_screen;
mod upgrades_panel;

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::cell::RefCell;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use core::account::character::{
    list_builds, list_characters, list_saved, most_recent_build, touch_last_opened, BuildEntry,
    CharacterSummary,
};
use core::calc::{calculate, CalcResult, StatDelta};
use core::gamedata;
use core::settings::AppSettings;

use gpui::{
    div, prelude::*, px, size, AnyElement, App, Bounds, Context, Entity, IntoElement,
    ParentElement, Render, SharedString, Styled, Window, WindowBackgroundAppearance, WindowBounds,
    WindowDecorations, WindowKind, WindowOptions,
};
use gpui_platform::application;

use core::price_check::parser::{is_gem, parse_item_text, ParsedItem};
use core::leagues::{fetch_leagues, merge_character_leagues, League};
use core::price_check::trade::{
    search_by_type_fuzzy, search_gem_price, search_item_price_with_ranges, GemFilterInput,
    PriceListing, SocketFilterInput, StatRangeInput, TradeSearch,
};
use ui::{
    components::*, path_summary_line, theme::Theme, ContribEntry, ContribState,
    NumberInput, NumberInputEvent, Select, SelectEvent, SelectOption, TextEdit, TextEditEvent,
    FONT,
};

const FONTIN: &[u8] = include_bytes!("../../src/fonts/fontin-smallcaps.ttf");

// Item de exemplo (texto de clipboard do jogo) para o ecrã renderizar sem o
// jogo a correr. Em runtime o clipboard-watcher (R3) substitui isto.
#[allow(dead_code)] // item de referência p/ dev; não usado em runtime
const SAMPLE_ITEM: &str = "Item Class: Boots\n\
Rarity: Rare\n\
Rage Hoof\n\
Serpentscale Boots\n\
--------\n\
Requirements:\n\
Level: 55\n\
Str: 40\n\
Dex: 40\n\
--------\n\
Sockets: R-G-B W\n\
--------\n\
Item Level: 72\n\
--------\n\
+86 to maximum Life\n\
58% increased Armour and Evasion\n\
+34% to Cold Resistance\n\
+28% to Lightning Resistance\n\
30% increased Movement Speed\n";

// Ordem da sidebar: Builds em cima, Overview a seguir, Settings sempre em baixo
// (renderizado colado ao fundo). O dispatch do conteúdo é por NOME (não índice),
// logo reordenar aqui é seguro.
const NAV_ITEMS: &[(&str, &str)] = &[
    ("🧱", "Builds"),
    ("📊", "Overview"),
    ("🛡", "Items"),
    ("💎", "Gems"),
    ("🎛", "Config"),
    ("💰", "Price Check"),
    ("📦", "Stashes"),
    ("🌳", "Árvore"),
    ("⚙", "Settings"),
];

/// Nome mostrado de uma tab (o de `NAV_ITEMS` é a chave interna, não traduzir
/// lá — o dispatch compara por nome).
fn nav_label(key: &'static str) -> &'static str {
    match key {
        "Árvore" => ui::t("Tree"),
        k => ui::t(k),
    }
}

/// Índice de uma tab pelo nome (0 se não existir). Desacopla a ordem da sidebar
/// da identidade do ecrã.
pub(crate) fn nav_index(label: &str) -> usize {
    NAV_ITEMS.iter().position(|(_, l)| *l == label).unwrap_or(0)
}

struct ExileApp {
    theme: Theme,
    active_tab: usize,
    // Price Check: tab ativa (false = card do item, true = resultados do trade).
    pc_show_trades: bool,
    price: Entity<PriceCheck>,
    stashes: stash_screen::StashScreen,
    char_load: CharLoad,
    calc_load: CalcLoad,
    /// Ecrã Gems: skill seleccionada `(group_index, active_position)`.
    /// O read-model pode ter vários cards com o mesmo `group_index` (multi-activa).
    selected_skill: Option<(i64, i64)>,
    /// Snapshot JSON de `character_skills` na 1ª abertura do ecrã Gems desta
    /// personagem (só memória — espelha `imported_allocated` da árvore).
    imported_skills: Option<(String, String)>,
    /// Scan de candidatos a support (add/swap), com progresso.
    support_cand: SupportCandState,
    /// Geração do scan de candidatos (cancela scans antigos).
    support_cand_gen: u64,
    /// Gems → um `Select` por support a trocar (`"{group}:{position}"`).
    pub(crate) support_swap_selects: std::collections::HashMap<String, Entity<Select>>,
    /// Fingerprint dos selects de swap (evita re-sync a fechar o menu).
    pub(crate) support_swap_selects_fp: String,
    // Ecrã Overview: a skill principal escolhida vive em
    // `settings.main_skills` (por personagem, persistida) — ver
    // `main_skill_group` / `main_skill_ref`.
    /// Ecrã Items: item selecionado (mostra o detalhe/edição ao lado).
    selected_item: Option<String>,
    /// Ecrã Items: sub-tab ativa (0 = Equipar, 1 = Disponíveis).
    items_subtab: u8,
    /// Ecrã Items: modal de edição e sockets do item seleccionado.
    pub(crate) item_editing: item_editor::ItemEditing,
    passive_tree: passive_tree::PassiveTree,
    /// Personagem cuja árvore real está carregada (p/ recarregar só quando muda).
    /// Sentinela inicial garante que o 1º abrir do separador Árvore carrega a real.
    tree_for_char: Option<String>,
    /// Última posição do rato durante o arrasto da árvore (pan). None = não arrasta.
    tree_pan_last: Option<gpui::Point<gpui::Pixels>>,
    /// Origem do press (p/ distinguir click de pan — editar caminho no futuro).
    tree_press_origin: Option<gpui::Point<gpui::Pixels>>,
    /// Nó sob o rato (índice em `passive_tree.nodes`); hit-test partilhado c/ click.
    hovered_node: Option<usize>,
    /// Posição do tooltip em coords locais do viewport da árvore.
    tree_hover_pos: Option<(f32, f32)>,
    /// Preview do caminho (índices locais, true=alocar / false=remover).
    tree_preview: Option<(Vec<usize>, bool)>,
    /// Cache `node_power_compute`, chave `"add:1,2"` / `"rem:4,5"`.
    tree_power_cache: HashMap<String, ContribLoad>,
    /// Base partilhada entre pedidos de power no hover.
    tree_power_base: Arc<core::gamedata::BaseCache>,
    /// Overrides Timeless/GGG/manual por personagem (node power).
    tree_power_overrides: Arc<core::gamedata::NodeOverrideCache>,
    /// Geração do debounce 150 ms (descarta settles antigos).
    tree_hover_settle_gen: u64,
    /// Geração do scan F2 (partilha `gamedata::SCAN_GEN`).
    tree_scan_id: u64,
    tree_scan_done: usize,
    tree_scan_total: usize,
    tree_scan_finished: bool,
    /// Erro / estado do scan («sem cálculo», falha node_power, …).
    tree_scan_status: Option<String>,
    /// Toggle «Mostrar power» (heatmap).
    tree_show_power: bool,
    /// Nível da personagem da árvore (p/ pontos disponíveis).
    tree_char_level: Option<u64>,
    /// Painel «Resumo de stats da árvore» expandido?
    tree_stats_open: bool,
    /// Painel «não mapeados / conhecidos sem posição» (árvore feita à mão).
    tree_data_open: bool,
    /// Ecrã Árvore (PoE2): a mostrar a pré-visualização 1.0 em vez da atual.
    tree_alt_on: bool,
    /// Pré-visualização 1.0 carregada (só em memória; nunca gravada).
    alt_tree: Option<alt_tree::AltTree>,
    alt_tree_loading: bool,
    alt_tree_err: Option<String>,
    /// Vista ativa: 0 = árvore principal, 1.. = ascendências.
    alt_tree_view: usize,
    alt_hover: Option<usize>,
    alt_hover_pos: Option<(f32, f32)>,
    /// Caminho que um clique no nó sob o rato alocaria.
    alt_path_preview: Vec<usize>,
    settings: AppSettings,
    theme_name: String,
    /// Ecrã Builds: builds guardadas, ordenadas por última abertura.
    builds: Vec<BuildEntry>,
    /// Conta GGG ligada (nome), se houver login.
    account: Option<String>,
    /// Linha de estado do ecrã Builds (erro de login/import ou "A importar…").
    builds_status: Option<String>,
    /// Login ou import a decorrer → desativa botões + mostra spinner.
    busy: bool,
    /// Caixa de pesquisa do ecrã Builds (criada à 1ª vez que se abre a tab).
    builds_filter_input: Option<Entity<TextEdit>>,
    /// Texto de filtro atual das builds (nome/classe, case-insensitive).
    builds_filter: String,
    /// Build à espera de confirmação de apagar (mostra Sim/Não na linha).
    pending_delete: Option<String>,
    /// Caixa de pesquisa da lista de personagens da conta (import API).
    api_filter_input: Option<Entity<TextEdit>>,
    api_filter: String,
    /// A lista de personagens da conta (import) está expandida? Separa a
    /// visibilidade no ecrã Builds do `char_load` (partilhado com Personagens).
    api_list_open: bool,
    /// Settings: campo editável da liga activa (criado à 1ª vez que se abre Settings).
    /// Fallback quando o fetch das ligas falha ou vem vazio.
    league_input: Option<Entity<TextEdit>>,
    /// Settings: dropdown das ligas ativas (API da GGG + personagens da conta).
    league_select: Option<Entity<Select>>,
    /// Settings: dropdown de idioma (en/pt).
    language_select: Option<Entity<Select>>,
    /// Cache em memória das ligas por jogo (poe1 / poe2).
    leagues_cache_poe1: Option<Vec<League>>,
    leagues_cache_poe2: Option<Vec<League>>,
    /// Estado do fetch das ligas p/ o jogo actual.
    leagues_load: LeaguesLoad,
    /// Items → aba Equipar: um `Select` por slot de equipamento.
    pub(crate) slot_selects: std::collections::HashMap<String, Entity<Select>>,
    /// Fingerprint dos items/equipados — evita re-sync (e fechar o menu) a cada frame.
    pub(crate) slot_selects_fp: String,
    /// Items → jewels da árvore: um `Select` por socket (`Jewel#x`).
    pub(crate) jewel_selects: std::collections::HashMap<String, Entity<Select>>,
    /// Fingerprint dos sockets/candidatas de jewel.
    pub(crate) jewel_selects_fp: String,
    /// Jewels vistas no scan de stashes (candidatas ao seletor).
    pub(crate) stash_jewel_cands: Vec<core::account::jewel_edit::JewelCand>,
    /// Cache de contribuição no hover, chaveada por `owner_type:owner_id`.
    /// Invalida por completo sempre que a build é recalculada (start_calc).
    pub(crate) contrib_cache: HashMap<String, ContribLoad>,
    /// Cache de preview nos Selects (BRIEF_TREE_ROUND5 A). Chave =
    /// `core::select_preview::cache_key`. Invalida com `select_preview_version++`
    /// em start_calc / edit.
    pub(crate) select_preview_cache: HashMap<String, select_preview_ui::SelectPreviewLoad>,
    pub(crate) select_preview_version: u64,
    /// Debounce hover (~120 ms): geraçao + pedido pendente.
    select_preview_gen: u64,
    /// Gancho `EXILEPANEL_DEBUG_SELECT_PREVIEW` já aplicado nesta sessão?
    select_preview_debug_done: bool,
    /// `EXILEPANEL_DEBUG_TREE_HOVER` activo: o hover fica preso ao nó pedido
    /// (o rato real/XWayland não o troca pelo vizinho) + tentativas de centrar
    /// até o canvas ter tamanho.
    debug_tree_hover_lock: Option<usize>,
    debug_tree_hover_tries: u8,
    /// Dono (`"{jogo}:{personagem}"`) do último scan de upgrades (auto/manual).
    /// O poller dum scan só escreve resultados enquanto este for o seu dono.
    upgrades_scanned_for: Option<String>,
    /// Cancela o worker do scan em curso (troca de personagem).
    upgrades_cancel: Option<Arc<AtomicBool>>,
    /// Conexões sqlite persistentes (só no thread da UI).
    user_db: RefCell<Option<core::rusqlite::Connection>>,
    game_db: RefCell<Option<core::rusqlite::Connection>>,
    /// Cache de read-models (invalidar em edit / calc / troca / import).
    vc_char: Option<String>,
    vc_items: Option<Vec<core::build_view::ItemView>>,
    vc_sets: Option<Vec<(String, bool)>>,
    vc_gem_groups: Option<Vec<core::build_view::GemGroup>>,
    vc_gem_icons: Option<HashMap<String, String>>,
    /// Cor/atributo das gems (granted_effect_id → skills.color), por personagem.
    vc_gem_colors: Option<HashMap<String, i64>>,
    // Toggles `enableGlobal1/2` das gems Vaal (PoE1), por granted_effect_id.
    vc_gem_effects: Option<HashMap<String, Vec<(i64, String, bool)>>>,
    /// Ecrã Config: campos numéricos por opção (criados fora do render),
    /// fingerprint e "mostrar todas".
    pub(crate) config_inputs: HashMap<String, Entity<ui::NumberInput>>,
    pub(crate) config_inputs_fp: String,
    pub(crate) config_show_all: bool,
    /// Gems: candidata em hover no select de troca de cada support
    /// (chave `group:position` → nome, delta, %), p/ o delta no fim da linha.
    pub(crate) support_swap_hover: HashMap<String, (String, f64, f64)>,
    vc_jewel_rows: Option<Vec<core::account::jewel_edit::JewelSocketRow>>,
    /// Árvores já carregadas, por personagem (a corrente não está aqui).
    tree_cache: HashMap<String, passive_tree::PassiveTree>,
    tree_loading: bool,
    tree_load_err: Option<String>,
    tree_load_gen: u64,
}

/// Estado de um pedido de contribuição no hover (estilo `CalcLoad`).
#[derive(Clone, Debug)]
enum ContribLoad {
    Calculating,
    Ready(Vec<ContribEntry>),
    Empty,
}

/// Modo do painel de candidatos a support (Gems).
#[derive(Clone, Debug)]
pub(crate) enum SupportCandMode {
    Add { group: i64 },
    Swap { group: i64, position: i64 },
}

impl SupportCandMode {
    pub(crate) fn group(&self) -> i64 {
        match self {
            Self::Add { group } | Self::Swap { group, .. } => *group,
        }
    }
}

/// Uma linha da lista de candidatos (já pontuada).
#[derive(Clone, Debug)]
pub(crate) struct SupportCandView {
    pub name: String,
    pub granted_effect_id: String,
    pub natural_max_level: i64,
    pub delta: f64,
    pub pct: f64,
    pub compatible: bool,
}

/// Estado do scan de candidatos a support.
#[derive(Clone, Debug)]
pub(crate) enum SupportCandState {
    Idle,
    Scanning {
        mode: SupportCandMode,
        done: usize,
        total: usize,
        list: Vec<SupportCandView>,
    },
    Ready {
        mode: SupportCandMode,
        list: Vec<SupportCandView>,
    },
}

impl Default for SupportCandState {
    fn default() -> Self {
        Self::Idle
    }
}

/// Carregamento da lista de ligas (Settings dropdown).
enum LeaguesLoad {
    Idle,
    Loading,
    Ready,
    Err(String),
}

enum TradeLoad {
    Idle,
    Loading,
    Done(TradeSearch),
    Err(String),
}

type TradeSlot = Arc<Mutex<Option<Result<TradeSearch, String>>>>;

/// Direção do filtro de um stat na pesquisa: `Min` = itens com pelo menos aquele
/// valor, `Max` = no máximo. Default `Min`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum StatMode {
    Min,
    Max,
}

/// Seleção de pesquisa de um stat: direção (min/max) + valor pesquisado. O valor
/// arranca no roll do item; clicar [min]/[max] troca-o pela banda do tier.
#[derive(Clone, Copy)]
struct StatSel {
    /// `None` = mod incluído na pesquisa SEM valor (procura "tem este mod",
    /// qualquer valor). `Some(Min/Max)` = com limite (min=valor / só topo-tier).
    bound: Option<StatMode>,
    value: f64,
}

/// Estado partilhado do price-check entre a janela principal (tab 0) e a janela
/// overlay (PopUp sobre o jogo). Um só clipboard-watcher alimenta ambas.
struct PriceCheck {
    item: Option<ParsedItem>,
    parse_error: Option<String>,
    trade_load: TradeLoad,
    /// Mods INCLUÍDOS na pesquisa (índice → direção + valor). Ausente = desmarcado.
    /// Reset a cada item novo; só mods com `stat_id` entram. Default = (Min, roll).
    stat_modes: std::collections::HashMap<usize, StatSel>,
    /// Banda do tier (lo, hi) por mod filtrável (resolvida da game DB no load).
    /// Usada p/ os botões [min]/[max] porem o valor no fundo/topo do tier.
    tier_bands: std::collections::HashMap<usize, (f64, f64)>,
    /// Caixa de valor EDITÁVel por mod filtrável (ui::NumberInput). Criada no
    /// load; o valor é a fonte da verdade da UI, sincronizado com stat_modes.
    mod_inputs: std::collections::HashMap<usize, gpui::Entity<NumberInput>>,
    /// Filtros de sockets / links do item (direção + quantidade). None = off.
    sockets_sel: Option<(StatMode, u32)>,
    links_sel: Option<(StatMode, u32)>,
    quality_on: bool,
    /// Campos de topo como toggle: incluir ou não na pesquisa. `base_on` liga o
    /// tipo-base exato (default ligado); `ilvl_on`/`rarity_on` começam desligados.
    /// Desligar o base → pesquisa só por stats (resultados muito mais largos).
    base_on: bool,
    class_on: bool,
    ilvl_on: bool,
    rarity_on: bool,
    /// Filtros mudaram desde a última pesquisa (mostra "pesquisar de novo" no
    /// botão). Evita re-pesquisar a cada clique (rate-limit).
    filters_dirty: bool,
    /// Weapon Filters: campo ("dps"/"pdps"/"edps"/"crit"/"aps"/"damage") →
    /// (direção, valor do item). Ausente = não filtra por esse campo.
    weapon_filters: std::collections::HashMap<&'static str, (StatMode, f64)>,
    /// Filtros de GEM: nível / qualidade / corrupção (checkbox on/off).
    gem_level_on: bool,
    gem_quality_on: bool,
    gem_corrupted_on: bool,
    gem_imbued_on: bool,
    /// Delta do item vs o equipado da personagem ativa (ponto 2).
    delta_load: DeltaLoad,
    /// Personagem contra quem se compara (definida no Calculator). None = sem delta.
    active_char: Option<String>,
    /// Skill principal da personagem ativa (`SkillRef` do core) p/ o delta
    /// global usar a mesma skill que o Overview. `(None, None, None)` = auto.
    main_skill: core::gamedata::SkillRef,
    theme: Theme,
}

/// Resultado do delta HÍBRIDO (igual ao PoB): `local` = comparação item-vs-item
/// dos stats LOCAIS do item (armour/evasion/ES, flat/increased locais) — ver
/// `equipped_compare`; `build` = recalc da build com o item trocado p/ os stats
/// GLOBAIS (DPS, dano, EHP, vida, resist…) cujo valor real depende da build —
/// ver `item_delta_from_parsed`.
struct DeltaResult {
    local: Option<core::gamedata::EquippedCompare>,
    build: Option<core::gamedata::ItemDelta>,
    /// Delta inline por linha de mod (índice em ParsedItem.mods → (delta, pct)).
    /// LOCAL → item-vs-item; GLOBAL → impacto na personagem (recalc). Linhas de
    /// defesa local e globais não-aditivas (dano/DoT) não entram (o resumo cobre).
    line_deltas: std::collections::HashMap<usize, (f64, f64)>,
}

/// Estado do cálculo do delta vs equipado.
enum DeltaLoad {
    Idle,
    Computing,
    Done(Box<DeltaResult>),
    Err(String),
}

type DeltaSlot = Arc<Mutex<Option<Result<DeltaResult, String>>>>;

impl DeltaLoad {
    /// Comparação LOCAL item-vs-item (inline no card), quando calculada e existe.
    fn compare(&self) -> Option<&core::gamedata::EquippedCompare> {
        match self {
            DeltaLoad::Done(d) => d.local.as_ref(),
            _ => None,
        }
    }
    /// Recalc da build (impacto global), quando calculado e existe.
    fn build(&self) -> Option<&core::gamedata::ItemDelta> {
        match self {
            DeltaLoad::Done(d) => d.build.as_ref(),
            _ => None,
        }
    }
    /// Delta inline (delta, pct) da linha de mod `i`, já resolvido local/global.
    fn line_delta_at(&self, i: usize) -> Option<(f64, f64)> {
        match self {
            DeltaLoad::Done(d) => d.line_deltas.get(&i).copied(),
            _ => None,
        }
    }
}

impl PriceCheck {
    fn new(theme: Theme) -> Self {
        // Começa VAZIO (sem item de teste): o overlay só aparece ao copiar um
        // item no jogo, e a tab mostra o aviso "Copia um item (Ctrl+C)…".
        Self {
            item: None,
            parse_error: None,
            trade_load: TradeLoad::Idle,
            stat_modes: std::collections::HashMap::new(),
            tier_bands: std::collections::HashMap::new(),
            mod_inputs: std::collections::HashMap::new(),
            sockets_sel: None,
            links_sel: None,
            quality_on: false,
            base_on: true,
            class_on: true,
            ilvl_on: false,
            rarity_on: false,
            filters_dirty: false,
            weapon_filters: std::collections::HashMap::new(),
            gem_level_on: false,
            gem_quality_on: false,
            gem_corrupted_on: false,
            gem_imbued_on: false,
            delta_load: DeltaLoad::Idle,
            active_char: None,
            main_skill: (None, None, None),
            theme,
        }
    }

    /// Parseia texto de clipboard do jogo e atualiza o item mostrado.
    fn set_item_from_text(&mut self, text: &str, cx: &mut Context<Self>) {
        match parse_item_text(text, &auth::game()) {
            Ok(it) => {
                // Resolve a banda do tier de cada mod filtrável (game DB) e mete
                // todos em Min com o valor = roll. property.* (defesas) também.
                let game = auth::game();
                let db = core::db::open_file(auth::game_db_path()).ok();
                self.stat_modes.clear();
                self.tier_bands.clear();
                self.mod_inputs.clear();
                self.filters_dirty = false;
                for (i, m) in it.mods.iter().enumerate() {
                    let (Some(sid), Some(roll)) = (m.stat_id.as_deref(), m.value) else {
                        continue;
                    };
                    // Banda do tier: 1º a game DB; senão a gama mostrada no texto
                    // ("9(6-13)%" com advanced mod descriptions ligado); senão o
                    // roll (sem banda → max = min). Sem isto, o botão [max] não
                    // tinha para onde saltar e ficava igual ao [min].
                    let band = db
                        .as_ref()
                        .and_then(|d| core::gamedata::tier_range_for_stat(d, &game, sid, roll))
                        .or_else(|| parse_shown_band(&m.text))
                        .unwrap_or((roll, roll));
                    self.tier_bands.insert(i, band);
                    // Mod LIGADO por defeito mas SEM valor (bound None) = procura
                    // "tem este mod", qualquer valor. (Antes metia min=roll →
                    // exigia todos os mods ≥ roll = ~0 resultados.) O user mete
                    // valor clicando [min]/[max].
                    self.stat_modes.insert(
                        i,
                        StatSel {
                            bound: None,
                            value: roll,
                        },
                    );
                    // Caixa editável com o roll. Changed → atualiza o valor;
                    // Committed (Enter) → repesquisa.
                    let input = NumberInput::new(cx, roll);
                    cx.subscribe(&input, move |pc, inp, ev, cx| {
                        let v = match ev {
                            NumberInputEvent::Changed(v) => (*v, false),
                            NumberInputEvent::Committed(v) => (*v, true),
                        };
                        if let (Some(val), commit) = v {
                            if let Some(sel) = pc.stat_modes.get_mut(&i) {
                                sel.value = val;
                            }
                            if commit {
                                if let Some(item) = pc.item.clone() {
                                    pc.start_trade_search(item, cx);
                                }
                            }
                        }
                        let _ = inp;
                    })
                    .detach();
                    self.mod_inputs.insert(i, input);
                }
                self.sockets_sel = None;
                self.links_sel = None;
                self.quality_on = false;
                self.weapon_filters.clear();
                self.gem_level_on = it.gem_level.is_some();
                self.gem_quality_on = false;
                self.gem_corrupted_on = true; // filtra sempre pela corrupção do item
                self.gem_imbued_on = it.imbued; // só filtra imbued se a gem o for
                self.item = Some(it);
                self.parse_error = None;
                self.trade_load = TradeLoad::Idle;
                self.delta_load = DeltaLoad::Idle;
            }
            Err(e) => {
                self.item = None;
                self.parse_error = Some(e);
                self.delta_load = DeltaLoad::Idle;
            }
        }
    }

    /// Se já houve pesquisa, repesquisa com a seleção atual (lista só muda ao
    /// mexer num filtro). Depois `cx.notify()`.
    /// Mudança de filtro (checkbox / min-max / toggle de topo): só atualiza a UI.
    /// NÃO re-pesquisa — antes re-pesquisava a cada mudança e dava rate-limit
    /// (429) na trade API. Agora cada nova pesquisa é explícita (botão
    /// "Pesquisar no Trade"). Marca que os filtros mudaram desde a última busca.
    fn research_if_searched(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.trade_load, TradeLoad::Idle) {
            self.filters_dirty = true;
        }
        cx.notify();
    }

    /// Valor inicial (roll) de um mod filtrável — p/ repor ao marcar.
    fn mod_roll(&self, i: usize) -> f64 {
        self.item
            .as_ref()
            .and_then(|it| it.mods.get(i))
            .and_then(|m| m.value)
            .unwrap_or(0.0)
    }

    /// Alterna um mod (checkbox): inclui (Min, roll) / exclui o índice `i`.
    fn toggle_mod(&mut self, i: usize, cx: &mut Context<Self>) {
        if self.stat_modes.remove(&i).is_none() {
            let value = self.mod_roll(i);
            self.stat_modes.insert(i, StatSel { bound: None, value });
        }
        self.research_if_searched(cx);
    }

    /// Alterna um GRUPO de mods (linhas do mesmo affix, um só checkbox): se
    /// alguma está incluída → tira todas; senão → inclui todas (Min, roll).
    fn toggle_group(&mut self, indices: &[usize], cx: &mut Context<Self>) {
        let any = indices.iter().any(|i| self.stat_modes.contains_key(i));
        for &i in indices {
            if any {
                self.stat_modes.remove(&i);
            } else {
                let value = self.mod_roll(i);
                self.stat_modes.insert(i, StatSel { bound: None, value });
            }
        }
        self.research_if_searched(cx);
    }

    /// Botão [min]/[max] de um mod. AMBOS procuram itens com o stat PELO MENOS no
    /// valor (bound `min` na API) — a diferença é o VALOR: `min` usa o roll do
    /// item; `max` usa o TOPO do tier (só itens com o roll no máximo). Antes o
    /// `max` punha o bound `max`=topo → trazia tudo (incl. abaixo) — bug.
    fn set_mode(&mut self, i: usize, mode: StatMode, cx: &mut Context<Self>) {
        let value = match mode {
            StatMode::Min => self.mod_roll(i),
            StatMode::Max => self
                .tier_bands
                .get(&i)
                .map(|(_, hi)| *hi)
                .unwrap_or_else(|| self.mod_roll(i)),
        };
        self.stat_modes.insert(
            i,
            StatSel {
                bound: Some(mode),
                value,
            },
        );
        // Sincroniza a caixa editável com o novo valor.
        if let Some(input) = self.mod_inputs.get(&i).cloned() {
            input.update(cx, |f, cx| f.set_value(value, cx));
        }
        self.research_if_searched(cx);
    }

    /// Toggle dos campos de topo (tipo-base / item level / raridade): incluir ou
    /// não na pesquisa. Desligar o base alarga muito (só por stats).
    fn toggle_base(&mut self, cx: &mut Context<Self>) {
        self.base_on = !self.base_on;
        self.research_if_searched(cx);
    }
    fn toggle_class(&mut self, cx: &mut Context<Self>) {
        self.class_on = !self.class_on;
        self.research_if_searched(cx);
    }
    fn toggle_ilvl(&mut self, cx: &mut Context<Self>) {
        self.ilvl_on = !self.ilvl_on;
        self.research_if_searched(cx);
    }
    fn toggle_rarity(&mut self, cx: &mut Context<Self>) {
        self.rarity_on = !self.rarity_on;
        self.research_if_searched(cx);
    }

    /// Checkbox dos sockets: liga (Min, nº de sockets) / desliga.
    fn toggle_sockets(&mut self, cx: &mut Context<Self>) {
        self.sockets_sel = match self.sockets_sel {
            Some(_) => None,
            None => Some((
                StatMode::Min,
                self.item.as_ref().map_or(0, |i| i.socket_count),
            )),
        };
        self.research_if_searched(cx);
    }
    fn set_sockets_mode(&mut self, mode: StatMode, cx: &mut Context<Self>) {
        let n = self.item.as_ref().map_or(0, |i| i.socket_count);
        self.sockets_sel = Some((mode, n));
        self.research_if_searched(cx);
    }
    fn toggle_links(&mut self, cx: &mut Context<Self>) {
        self.links_sel = match self.links_sel {
            Some(_) => None,
            None => Some((
                StatMode::Min,
                self.item.as_ref().map_or(0, |i| i.link_count),
            )),
        };
        self.research_if_searched(cx);
    }
    fn set_links_mode(&mut self, mode: StatMode, cx: &mut Context<Self>) {
        let n = self.item.as_ref().map_or(0, |i| i.link_count);
        self.links_sel = Some((mode, n));
        self.research_if_searched(cx);
    }
    fn toggle_quality(&mut self, cx: &mut Context<Self>) {
        self.quality_on = !self.quality_on;
        self.research_if_searched(cx);
    }
    /// Weapon filter: liga (Min, valor do item) / desliga o campo.
    fn toggle_weapon(&mut self, field: &'static str, value: f64, cx: &mut Context<Self>) {
        if self.weapon_filters.remove(field).is_none() {
            self.weapon_filters.insert(field, (StatMode::Min, value));
        }
        self.research_if_searched(cx);
    }
    /// Weapon filter: define a direção (min/max) do campo, incluindo-o.
    fn set_weapon_mode(
        &mut self,
        field: &'static str,
        mode: StatMode,
        value: f64,
        cx: &mut Context<Self>,
    ) {
        self.weapon_filters.insert(field, (mode, value));
        self.research_if_searched(cx);
    }
    fn toggle_gem_level(&mut self, cx: &mut Context<Self>) {
        self.gem_level_on = !self.gem_level_on;
        self.research_if_searched(cx);
    }
    fn toggle_gem_quality(&mut self, cx: &mut Context<Self>) {
        self.gem_quality_on = !self.gem_quality_on;
        self.research_if_searched(cx);
    }
    fn toggle_gem_imbued(&mut self, cx: &mut Context<Self>) {
        self.gem_imbued_on = !self.gem_imbued_on;
        self.research_if_searched(cx);
    }
    fn toggle_gem_corrupted(&mut self, cx: &mut Context<Self>) {
        self.gem_corrupted_on = !self.gem_corrupted_on;
        self.research_if_searched(cx);
    }

    /// Mods incluídos na pesquisa → (stat_id, valor, direção). Valor e banda já
    /// resolvidos (não precisa de DB no worker).
    fn selected_mods(&self) -> Vec<(String, f64, Option<StatMode>)> {
        let Some(item) = &self.item else {
            return vec![];
        };
        self.stat_modes
            .iter()
            .filter_map(|(i, sel)| {
                let id = item.mods.get(*i)?.stat_id.clone()?;
                Some((id, sel.value, sel.bound))
            })
            .collect()
    }

    /// Calcula o delta do item atual vs o equipado da personagem ativa (thread,
    /// ~260ms — não bloqueia a UI). Precisa de `active_char`.
    fn start_delta(&mut self, cx: &mut Context<Self>) {
        let (Some(name), Some(item)) = (self.active_char.clone(), self.item.clone()) else {
            return;
        };
        // Flasks/gems não são gear equipável num slot comparável → comparar à
        // build não faz sentido (comparava à arma por defeito). Sem delta.
        let class = item.item_class.to_lowercase();
        if class.contains("flask") || class.contains("gem") {
            self.delta_load = DeltaLoad::Idle;
            return;
        }
        self.delta_load = DeltaLoad::Computing;
        let slot: DeltaSlot = Arc::new(Mutex::new(None));
        let worker = slot.clone();
        let game = auth::game();
        let main_skill = self.main_skill.clone();
        std::thread::spawn(move || {
            let res = (|| {
                let conn = core::db::open_file(auth::user_db_path())?;
                let game_db = core::db::open_file(auth::game_db_path())?;
                // Report híbrido por-linha: LOCAL (item-vs-item) + GLOBAL (recalc
                // da build, com weapon set corrigido + DoT/skill principal).
                let rep = core::gamedata::item_line_deltas(
                    &conn,
                    &game_db,
                    &game,
                    &item,
                    &name,
                    0,
                    None,
                    main_skill.0,
                    main_skill.1.as_deref(),
                    main_skill.2.as_deref(),
                )?;
                // Lookup inline por linha: defesas locais ficam de fora (já no
                // total property.*); locais → item-vs-item; globais → char_delta.
                let mut line_deltas = std::collections::HashMap::new();
                for ld in &rep.lines {
                    if is_local_defence(&ld.text) {
                        continue;
                    }
                    let d = if ld.local {
                        ld.local_delta
                    } else {
                        ld.char_delta.as_ref().map(|s| (s.delta, s.pct))
                    };
                    if let Some(v) = d {
                        line_deltas.insert(ld.index, v);
                    }
                }
                Ok(DeltaResult {
                    local: rep.local,
                    build: Some(rep.build),
                    line_deltas,
                })
            })();
            if let Ok(mut g) = worker.lock() {
                *g = Some(res);
            }
        });
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(300))
                .await;
            let taken = slot.lock().ok().and_then(|mut g| g.take());
            if let Some(res) = taken {
                let _ = this.update(cx, |pc, cx| {
                    pc.delta_load = match res {
                        Ok(r) => DeltaLoad::Done(Box::new(r)),
                        Err(e) => DeltaLoad::Err(e),
                    };
                    cx.notify();
                });
                break;
            }
        })
        .detach();
    }

    /// R3 — observa o clipboard: a cada 700ms lê; se mudou e parece item do jogo
    /// ("Rarity:"), re-parseia via `core` e notifica. Sem IPC. Corre uma vez.
    fn start_clipboard_watch(&mut self, cx: &mut Context<Self>) {
        // Tempo que o overlay fica visível após o último item (a não ser que o
        // rato esteja por cima — pausa a leitura).
        const OVERLAY_TIMEOUT: Duration = Duration::from_secs(12);
        // Partilhado com a OverlayView: true enquanto o rato está sobre o card.
        let hovered = Arc::new(AtomicBool::new(false));
        // Contador de "copiou agora" (XFIXES). Sobe a cada Ctrl+C mesmo com texto
        // igual → re-check do mesmo item re-dispara. Se o XFIXES falhar, o
        // contador fica a 0 e cai-se no dedup de texto (itens diferentes ok).
        let clip_gen = spawn_clipboard_monitor();

        cx.spawn(async move |this, cx| {
            let mut last = String::new();
            let mut last_gen = clip_gen.load(Ordering::Relaxed);
            let mut overlay: Option<gpui::WindowHandle<OverlayView>> = None;
            let mut shown_at: Option<Instant> = None;

            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(300))
                    .await;

                // Se o overlay foi fechado pelo utilizador (botão ✕), o handle
                // fica morto → limpa p/ poder reabrir no próximo item copiado.
                if let Some(h) = overlay.as_ref() {
                    let alive = cx.update(|app| h.update(app, |_, _, _| ()).is_ok());
                    if !alive {
                        overlay = None;
                        shown_at = None;
                    }
                }

                // Auto-hide: fecha o overlay passado o timeout (se não estiver sob o rato).
                if let (Some(h), Some(t)) = (overlay.as_ref(), shown_at) {
                    if t.elapsed() > OVERLAY_TIMEOUT && !hovered.load(Ordering::Relaxed) {
                        let h = *h;
                        let _ = cx.update(|app| {
                            let _ = h.update(app, |_, window, _| window.remove_window());
                        });
                        overlay = None;
                        shown_at = None;
                    }
                }

                let text = cx.update(|app| app.read_from_clipboard().and_then(|c| c.text()));
                let Some(t) = text else { continue };
                // Dispara se: o clipboard foi RE-COPIADO (gen subiu, via XFIXES —
                // apanha o mesmo item outra vez) OU o texto mudou (fallback sem
                // XFIXES). Idle (nada mudou) não dispara.
                let gen = clip_gen.load(Ordering::Relaxed);
                let triggered = gen != last_gen || t != last;
                last_gen = gen;
                // "Item Class:" está em TODOS os items copiados (até os sem
                // "Rarity:", ex. Viscera) → marcador universal de texto de item.
                if !triggered || !t.contains("Item Class:") {
                    continue;
                }
                last = t.clone();
                if this
                    .update(cx, |pc, cx| {
                        pc.set_item_from_text(&t, cx);
                        pc.start_delta(cx); // delta vs equipado (se houver char ativa)
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }

                // Abre o overlay (sobre o jogo) se ainda não estiver aberto.
                if overlay.is_none() {
                    let Some(price) = this.upgrade() else { break };
                    let hov = hovered.clone();
                    overlay = cx.update(|app| {
                        app.open_window(overlay_window_options(app), move |_, cx| {
                            cx.new(|cx| OverlayView::new(price, hov, cx))
                        })
                        .ok()
                    });
                }
                shown_at = Some(Instant::now());
            }
        })
        .detach();
    }

    /// Busca preços no Trade oficial (sem auth) p/ o item atual, filtrando pelos
    /// mods MARCADOS (checkboxes). Desmarcar um mod → repesquisa sem ele.
    fn start_trade_search(&mut self, parsed: ParsedItem, cx: &mut Context<Self>) {
        self.trade_load = TradeLoad::Loading;
        self.filters_dirty = false;
        let mods = self.selected_mods();
        let item_type = parsed
            .base_type
            .clone()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| parsed.name.clone());
        // Modo de pesquisa: gem (misc_filters por nome), por-nome (base não é um
        // `type` válido, ex. Viscera), ou normal (base + ranges por tier).
        let gem_mode = is_gem(&parsed.item_class);
        // Viscera (PoE1, mecânica Wickerman): o NOME é a base pesquisável no
        // trade ("Goatman's Horn"); a linha a seguir ("Head") é a parte do
        // corpo, NÃO um `type` válido. Pesquisa-se por NOME mas COM os filtros
        // de stat (o implicit) — por isso vai pelo caminho normal (stats), não
        // pelo fuzzy (que ignora stats).
        let is_viscera = parsed.item_class.to_lowercase().contains("viscera");
        let has_base = parsed.base_type.as_deref().is_some_and(|s| !s.is_empty());
        let gem_name = parsed.name.clone();
        let gem_filter = GemFilterInput {
            gem_level: self.gem_level_on.then_some(parsed.gem_level).flatten(),
            quality: self.gem_quality_on.then_some(parsed.quality).flatten(),
            corrupted: self.gem_corrupted_on.then_some(parsed.corrupted),
            imbued: self.gem_imbued_on.then_some(parsed.imbued),
        };
        // Sockets/links do item (checkbox + min/max): monta se algum ligado. A
        // trade API usa um só modo p/ os dois → usa o dos sockets se existir.
        let socket_filter = (self.sockets_sel.is_some() || self.links_sel.is_some()).then(|| {
            let mode = self
                .sockets_sel
                .or(self.links_sel)
                .map(|(m, _)| m)
                .unwrap_or(StatMode::Min);
            SocketFilterInput {
                sockets: self.sockets_sel.map(|(_, n)| n),
                links: self.links_sel.map(|(_, n)| n),
                mode: match mode {
                    StatMode::Min => "min",
                    StatMode::Max => "max",
                }
                .into(),
            }
        });
        // Ranges dos mods (valor já resolvido com a banda do tier no load/clique):
        // Min → só `min`, Max → só `max`.
        // bound None → sem valor (só "tem este mod"). Some(Min/Max) → min=valor
        // (o valor já vem resolvido: Min=roll, Max=topo do tier). Assim "max" =
        // só itens com o roll no máximo; checked sem min/max = qualquer valor.
        let ranges: Vec<StatRangeInput> = mods
            .iter()
            .map(|(id, value, bound)| StatRangeInput {
                id: id.clone(),
                min: bound.map(|_| *value),
                max: None,
            })
            .collect();
        // Filtro de qualidade do ITEM (checkbox) → misc_filters.quality (reusa
        // GemFilterInput, que só preenche misc_filters; o type continua a base).
        let item_misc = self.quality_on.then(|| GemFilterInput {
            gem_level: None,
            quality: parsed.quality,
            corrupted: None,
            imbued: None,
        });
        // Weapon Filters (DPS/pDPS/eDPS/APS/Crit/Damage) a partir do estado.
        let weapon_filter = (!self.weapon_filters.is_empty()).then(|| {
            let mut wf = core::price_check::trade::WeaponFilterInput::default();
            for (field, (mode, value)) in &self.weapon_filters {
                let range = match mode {
                    StatMode::Min => (Some(*value), None),
                    StatMode::Max => (None, Some(*value)),
                };
                match *field {
                    "dps" => wf.dps = Some(range),
                    "pdps" => wf.pdps = Some(range),
                    "edps" => wf.edps = Some(range),
                    "crit" => wf.crit = Some(range),
                    "aps" => wf.aps = Some(range),
                    "damage" => wf.damage = Some(range),
                    _ => {}
                }
            }
            wf
        });
        // Campos de topo como toggle: base só entra se `base_on`; ilvl só se
        // `ilvl_on` (mínimo = ilvl do item).
        // Viscera: o `type` de trade é o NOME ("Goatman's Horn"), não a base
        // "Head" (que o parser lê na linha a seguir). As partes Viscera são
        // `type` válidos na categoria "viscera" (confirmado na API PoE1), por
        // isso NÃO é name_search — vai no campo `type`, com os stats.
        let base_type_arg = if is_viscera {
            self.base_on.then(|| parsed.name.clone())
        } else {
            self.base_on.then(|| item_type.clone())
        };
        let name_search = false;
        let ilvl_filter = self
            .ilvl_on
            .then_some(parsed.item_level)
            .flatten()
            .map(|lv| core::price_check::trade::IlvlFilterInput {
                value: lv as u32,
                mode: "min".into(),
            });
        // Categoria (ex. "weapon.wand") p/ manter a pesquisa no mesmo tipo de
        // item mesmo sem o base exato — senão uma arma trazia amuletos.
        let category_arg = self
            .class_on
            .then(|| {
                core::price_check::trade::category_for_class(&auth::game(), &parsed.item_class)
            })
            .flatten();
        let slot: TradeSlot = Arc::new(Mutex::new(None));
        let worker_slot = slot.clone();
        let league = auth::league();
        let game = auth::game();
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
                if gem_mode {
                    search_gem_price(&client, &league, &game, &gem_name, &gem_filter).await
                } else if !has_base {
                    search_by_type_fuzzy(&client, &league, &game, &gem_name).await
                } else {
                    search_item_price_with_ranges(
                        &client,
                        &league,
                        &game,
                        base_type_arg.as_deref(),
                        &ranges,
                        ilvl_filter.as_ref(),
                        socket_filter.as_ref(),
                        item_misc.as_ref(),
                        weapon_filter.as_ref(),
                        category_arg,
                        name_search,
                    )
                    .await
                }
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
            if let Some(res) = taken {
                let _ = this.update(cx, |pc, cx| {
                    pc.trade_load = match res {
                        Ok(v) => TradeLoad::Done(v),
                        Err(e) => TradeLoad::Err(e),
                    };
                    cx.notify();
                });
                break;
            }
        })
        .detach();
    }
}

/// Estado do ecrã Calculator: escolher personagem (DB local) → calcular (core::calc).
pub(crate) enum CalcLoad {
    Idle,
    Pick(Vec<CharacterSummary>),
    Calculating(String),
    Done(Box<CalcResult>),
    Err(String),
}

type CalcSlot = Arc<Mutex<Option<Result<CalcResult, String>>>>;

/// Rodapé da árvore enquanto o node power espera pelo cálculo base (comparado
/// por igualdade p/ relançar o scan no fim do `start_calc`).
// Chave i18n (comparada com o estado, por isso traduz-se onde se usa).
const TREE_SCAN_WAITING_CALC: &str = "calculating the build — node power starts next";

/// Slot de um pedido de contribuição em voo (resulta em Vec<StatDelta> ou erro).
type ContribSlot = Arc<Mutex<Option<Result<Vec<StatDelta>, String>>>>;

/// Delta de equipar um item do pool (`equip:<item_id>`): reconstrói um
/// `ParsedItem` a partir das tabelas normalizadas e chama
/// `item_delta_from_parsed` (vs o item actualmente no mesmo slot).
fn equip_item_deltas(
    conn: &core::rusqlite::Connection,
    game_db: &core::rusqlite::Connection,
    game: &str,
    character: &str,
    item_id: &str,
    ws: i64,
) -> Result<Vec<StatDelta>, String> {
    use core::price_check::parser::{ModLine, ParsedItem};

    let (slot, rarity, name, base_type, ilvl, quality): (
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<i64>,
        Option<i64>,
    ) = conn
        .query_row(
            "SELECT slot, rarity, name, base_type, ilvl, quality \
             FROM character_items \
             WHERE game = ?1 AND character = ?2 AND item_id = ?3",
            core::rusqlite::params![game, character, item_id],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                ))
            },
        )
        .map_err(|e| e.to_string())?;

    let mut mods = Vec::new();
    {
        let mut st = conn
            .prepare(
                "SELECT kind, text FROM character_mod_lines \
                 WHERE game = ?1 AND character = ?2 AND owner_type = 'item' AND owner_id = ?3 \
                   AND COALESCE(active, 1) = 1 \
                 ORDER BY line_index",
            )
            .map_err(|e| e.to_string())?;
        let rows = st
            .query_map(
                core::rusqlite::params![game, character, item_id],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
            )
            .map_err(|e| e.to_string())?;
        for row in rows {
            let (kind, text) = row.map_err(|e| e.to_string())?;
            mods.push(ModLine {
                text,
                stat_id: None,
                value: None,
                group: None,
                is_implicit: kind.eq_ignore_ascii_case("implicit"),
            });
        }
    }

    let replace_id: Option<String> = slot.as_ref().and_then(|s| {
        conn.query_row(
            "SELECT item_id FROM character_items \
             WHERE game = ?1 AND character = ?2 AND container = 'equipment' AND slot = ?3 \
             LIMIT 1",
            core::rusqlite::params![game, character, s],
            |r| r.get(0),
        )
        .ok()
    });

    let parsed = ParsedItem {
        item_class: String::new(),
        rarity: rarity.unwrap_or_else(|| "Normal".into()),
        name: name.unwrap_or_default(),
        base_type,
        item_level: ilvl.map(|v| v as u32),
        mods,
        quality: quality.map(|v| v as f64),
        ..Default::default()
    };

    let delta = gamedata::item_delta_from_parsed(
        conn,
        game_db,
        game,
        &parsed,
        character,
        ws,
        replace_id.as_deref(),
        None,
        None,
        None,
    )?;
    Ok(delta.deltas)
}

enum CharLoad {
    Idle,
    Loading,
    Done(Vec<CharacterSummary>),
    Err(String),
}

type CharSlot = Arc<Mutex<Option<Result<Vec<CharacterSummary>, String>>>>;

impl ExileApp {
    fn new(price: Entity<PriceCheck>, initial_tab: usize) -> Self {
        let theme_name = auth::theme_name();
        let mut app = Self {
            theme: Theme::by_name(&theme_name),
            theme_name,
            active_tab: initial_tab,
            pc_show_trades: false,
            price,
            stashes: stash_screen::StashScreen::new(),
            char_load: CharLoad::Idle,
            calc_load: CalcLoad::Idle,
            selected_skill: None,
            imported_skills: None,
            support_cand: SupportCandState::Idle,
            support_cand_gen: 0,
            support_swap_selects: std::collections::HashMap::new(),
            support_swap_selects_fp: String::new(),
            selected_item: None,
            items_subtab: 0,
            item_editing: Default::default(),
            passive_tree: passive_tree::PassiveTree::new(),
            tree_for_char: Some("\0__unloaded__".to_string()),
            tree_pan_last: None,
            tree_press_origin: None,
            hovered_node: None,
            tree_hover_pos: None,
            tree_preview: None,
            tree_power_cache: HashMap::new(),
            tree_power_base: Arc::new(core::gamedata::BaseCache::default()),
            tree_power_overrides: Arc::new(core::gamedata::NodeOverrideCache::default()),
            tree_hover_settle_gen: 0,
            tree_scan_id: 0,
            tree_scan_done: 0,
            tree_scan_total: 0,
            tree_scan_finished: true,
            tree_scan_status: None,
            tree_show_power: false,
            tree_char_level: None,
            tree_stats_open: false,
            tree_data_open: true,
            // Dev (capturas): `EXILEPANEL_TREE_PREVIEW_VIEW` abre já na pré-visualização 1.0.
            tree_alt_on: std::env::var_os("EXILEPANEL_TREE_PREVIEW_VIEW").is_some(),
            alt_tree: None,
            alt_tree_loading: false,
            alt_tree_err: None,
            alt_tree_view: 0,
            alt_hover: None,
            alt_hover_pos: None,
            alt_path_preview: Vec::new(),
            settings: auth::settings(),
            builds: vec![],
            account: auth::account_name(),
            builds_status: None,
            busy: false,
            builds_filter_input: None,
            builds_filter: String::new(),
            pending_delete: None,
            api_filter_input: None,
            api_filter: String::new(),
            api_list_open: false,
            league_input: None,
            league_select: None,
            language_select: None,
            leagues_cache_poe1: None,
            leagues_cache_poe2: None,
            leagues_load: LeaguesLoad::Idle,
            slot_selects: std::collections::HashMap::new(),
            slot_selects_fp: String::new(),
            jewel_selects: std::collections::HashMap::new(),
            jewel_selects_fp: String::new(),
            stash_jewel_cands: Vec::new(),
            contrib_cache: HashMap::new(),
            select_preview_cache: HashMap::new(),
            select_preview_version: 0,
            select_preview_gen: 0,
            select_preview_debug_done: false,
            debug_tree_hover_lock: None,
            debug_tree_hover_tries: 0,
            upgrades_scanned_for: None,
            upgrades_cancel: None,
            user_db: RefCell::new(None),
            game_db: RefCell::new(None),
            vc_char: None,
            vc_items: None,
            vc_sets: None,
            vc_gem_groups: None,
            vc_gem_icons: None,
            vc_gem_colors: None,
            vc_gem_effects: None,
            config_inputs: HashMap::new(),
            config_inputs_fp: String::new(),
            config_show_all: false,
            support_swap_hover: HashMap::new(),
            vc_jewel_rows: None,
            tree_cache: HashMap::new(),
            tree_loading: false,
            tree_load_err: None,
            tree_load_gen: 0,
        };
        app.reload_builds();
        app
    }

    /// Relê as builds guardadas da DB local (sync, rápido). Mantém a lista do
    /// ecrã Builds ordenada por última abertura.
    fn reload_builds(&mut self) {
        let game = auth::game();
        self.builds = core::db::open_file(auth::user_db_path())
            .and_then(|conn| list_builds(&conn, &game))
            .unwrap_or_default();
    }

    /// Troca de jogo ou de conta: deita fora TUDO o que foi carregado para o
    /// jogo/conta anterior (builds, lista da conta, stashes, price-check,
    /// read models, árvore, caches de contribuição) e reabre como no arranque —
    /// última build aberta do jogo atual. `auth::game()` lê o settings.json,
    /// por isso o chamador grava as settings ANTES.
    fn reset_game_state(&mut self, cx: &mut Context<Self>) {
        self.close_db_conns();
        self.invalidate_read_models();
        self.invalidate_tree_all();
        self.tree_power_cache.clear();
        self.contrib_cache.clear();
        self.select_preview_cache.clear();
        self.select_preview_version = self.select_preview_version.wrapping_add(1);
        self.slot_selects.clear();
        self.slot_selects_fp.clear();
        self.jewel_selects.clear();
        self.jewel_selects_fp.clear();
        self.support_swap_selects.clear();
        self.support_swap_selects_fp.clear();
        self.stash_jewel_cands.clear();
        self.cancel_upgrades_scan();
        self.selected_item = None;
        self.selected_skill = None;
        self.imported_skills = None;
        self.calc_load = CalcLoad::Idle;
        self.stashes = stash_screen::StashScreen::new();
        self.char_load = CharLoad::Idle;
        self.api_list_open = false;
        self.api_filter_input = None;
        self.api_filter.clear();
        self.pending_delete = None;
        self.price.update(cx, |pc, _| *pc = PriceCheck::new(pc.theme.clone()));
        self.reload_builds();
        let game = auth::game();
        let recent = self.with_user_db(|conn| most_recent_build(conn, &game)).flatten();
        if let Some(name) = recent {
            self.start_calc(name, cx);
        }
        cx.notify();
    }

    /// Abre uma build: marca-a como aberta agora, define-a como personagem ativa,
    /// arranca o cálculo e salta para a Personagens (a "overview" da build).
    fn open_build(&mut self, name: String, cx: &mut Context<Self>) {
        let game = auth::game();
        if let Ok(conn) = core::db::open_file(auth::user_db_path()) {
            let _ = touch_last_opened(&conn, &game, &name);
        }
        self.reload_builds();
        self.start_calc(name, cx); // define active_char + calcula (p/ Overview)
        self.active_tab = nav_index("Overview");
        cx.notify();
    }

    /// Apaga uma build (snapshot + ligações + config). `pending_delete` dá a
    /// confirmação Sim/Não na linha antes de chegar aqui.
    fn delete_build(&mut self, name: String, cx: &mut Context<Self>) {
        let game = auth::game();
        if let Ok(conn) = core::db::open_file(auth::user_db_path()) {
            match core::account::character::delete_character(&conn, &game, &name) {
                Ok(_) => self.builds_status = Some(ui::tf("Build '{}' deleted.", &[&name])),
                Err(e) => self.builds_status = Some(ui::tf("Error deleting: {}", &[&ui::i18n::tr(&e.to_string())])),
            }
        }
        self.pending_delete = None;
        self.invalidate_tree_for(&name);
        self.invalidate_read_models();
        // Se era a personagem ativa, deixa de o ser.
        self.price.update(cx, |pc, _| {
            if pc.active_char.as_deref() == Some(name.as_str()) {
                pc.active_char = None;
            }
        });
        self.reload_builds();
        cx.notify();
    }

    /// Fecha a lista de personagens da conta (mostra só as builds guardadas).
    fn collapse_api_list(&mut self, cx: &mut Context<Self>) {
        self.api_list_open = false;
        self.api_filter_input = None;
        self.api_filter.clear();
        cx.notify();
    }

    /// Login OAuth (abre o browser do sistema). Numa thread com runtime tokio.
    fn start_login(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.builds_status = Some(ui::t("Opening the browser to link your GGG account…").into());
        let slot: Arc<Mutex<Option<Result<String, String>>>> = Arc::new(Mutex::new(None));
        let worker = slot.clone();
        std::thread::spawn(move || {
            let res = (|| {
                let rt = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map_err(|e| format!("runtime: {e}"))?;
                rt.block_on(auth::login())
            })();
            if let Ok(mut g) = worker.lock() {
                *g = Some(res);
            }
        });
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(300))
                .await;
            let taken = slot.lock().ok().and_then(|mut g| g.take());
            if let Some(res) = taken {
                let _ = this.update(cx, |app, cx| {
                    app.busy = false;
                    match res {
                        Ok(name) => {
                            app.account = if name.is_empty() {
                                auth::account_name()
                            } else {
                                Some(name)
                            };
                            // Outra conta → lista/stashes da anterior já não servem.
                            app.reset_game_state(cx);
                            app.builds_status = Some(ui::t("Account linked.").into());
                        }
                        Err(e) => app.builds_status = Some(ui::tf("Login failed: {}", &[&ui::i18n::tr(&e.to_string())])),
                    }
                    cx.notify();
                });
                break;
            }
        })
        .detach();
    }

    fn do_logout(&mut self, cx: &mut Context<Self>) {
        auth::logout();
        self.account = None;
        self.reset_game_state(cx);
        self.builds_status = Some(ui::t("Signed out.").into());
    }

    /// Importa a build do código PoB que está no clipboard (sem precisar de campo
    /// de texto). Nome = ascendência/classe do XML, ou timestamp se não der.
    fn import_pob_from_clipboard(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(code) = cx.read_from_clipboard().and_then(|c| c.text()) else {
            self.builds_status = Some(ui::t("Clipboard empty — copy the PoB code first.").into());
            cx.notify();
            return;
        };
        let code = code.trim().to_string();
        if code.is_empty() {
            self.builds_status = Some(ui::t("Clipboard empty — copy the PoB code first.").into());
            cx.notify();
            return;
        }
        self.busy = true;
        self.builds_status = Some(ui::t("Importing PoB build…").into());
        let slot: Arc<Mutex<Option<Result<String, String>>>> = Arc::new(Mutex::new(None));
        let worker = slot.clone();
        std::thread::spawn(move || {
            let res = (|| {
                let mut conn = core::db::open_file(auth::user_db_path())?;
                let game_db = core::db::open_file(auth::game_db_path())?;
                let xml = core::account::pob_import::decode(&code)?;
                // Nome vem do XML (ascendência/classe), único na DB.
                let name = unique_build_name(&conn, &pob_build_name(&xml));
                let mut build = core::account::pob_import::convert(&xml, &game_db, &name)?;
                core::account::pob_import::fill_icons(&conn, &build.game, &mut build.data);
                build.data["pobCode"] = serde_json::Value::String(code.clone());
                core::account::character::save_character(&conn, &build.game, &build.data)?;
                conn.execute(
                    "INSERT INTO character_config (game, character, input) VALUES (?1, ?2, ?3)
                     ON CONFLICT(game, character) DO UPDATE SET input = excluded.input",
                    (
                        &build.game,
                        &name,
                        serde_json::Value::Object(build.config.clone()).to_string(),
                    ),
                )
                .map_err(|e| e.to_string())?;
                let link = core::gamedata::link_saved_character(
                    &mut conn,
                    &game_db,
                    &build.game,
                    &name,
                    "admin",
                );
                // Marca aberta agora (fica em topo da lista).
                let _ = touch_last_opened(&conn, &build.game, &name);
                match link {
                    Ok(_) => Ok(name.clone()),
                    // A build fica guardada mesmo sem ligar (relink depois).
                    Err(e) => Err(ui::tf("build '{}' imported but not linked: {}", &[&name, &ui::i18n::tr(&e.to_string())])),
                }
            })();
            if let Ok(mut g) = worker.lock() {
                *g = Some(res);
            }
        });
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(300))
                .await;
            let taken = slot.lock().ok().and_then(|mut g| g.take());
            if let Some(res) = taken {
                let _ = this.update(cx, |app, cx| {
                    app.busy = false;
                    app.reload_builds();
                    match res {
                        Ok(name) => {
                            app.builds_status = Some(ui::tf("Build '{}' imported.", &[&name]));
                            app.invalidate_tree_for(&name);
                            app.invalidate_read_models();
                            app.open_build(name, cx);
                        }
                        Err(e) => app.builds_status = Some(e),
                    }
                    cx.notify();
                });
                break;
            }
        })
        .detach();
    }

    /// Importa uma personagem da conta GGG (API) pelo nome e liga-a.
    fn import_api_char(&mut self, name: String, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.builds_status = Some(ui::tf("Importing '{}' from the account…", &[&name]));
        let game = auth::game();
        let slot: Arc<Mutex<Option<Result<String, String>>>> = Arc::new(Mutex::new(None));
        let worker = slot.clone();
        std::thread::spawn(move || {
            let res = (|| {
                let rt = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map_err(|e| format!("runtime: {e}"))?;
                let data = rt.block_on(async {
                    let client = reqwest::Client::new();
                    let token = auth::access_token(&client).await?;
                    core::account::character::fetch_character(&client, &token, &game, &name).await
                })?;
                let mut conn = core::db::open_file(auth::user_db_path())?;
                let game_db = core::db::open_file(auth::game_db_path())?;
                core::account::character::save_character(&conn, &game, &data)?;
                let link = core::gamedata::link_saved_character(
                    &mut conn, &game_db, &game, &name, "admin",
                );
                let _ = touch_last_opened(&conn, &game, &name);
                match link {
                    Ok(_) => Ok(name.clone()),
                    Err(e) => Err(ui::tf("'{}' imported but not linked: {}", &[&name, &ui::i18n::tr(&e.to_string())])),
                }
            })();
            if let Ok(mut g) = worker.lock() {
                *g = Some(res);
            }
        });
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(300))
                .await;
            let taken = slot.lock().ok().and_then(|mut g| g.take());
            if let Some(res) = taken {
                let _ = this.update(cx, |app, cx| {
                    app.busy = false;
                    app.reload_builds();
                    match res {
                        Ok(name) => {
                            app.builds_status = Some(ui::tf("'{}' imported.", &[&name]));
                            app.invalidate_tree_for(&name);
                            app.invalidate_read_models();
                            app.collapse_api_list(cx); // fecha a lista da conta
                            app.open_build(name, cx);
                        }
                        Err(e) => app.builds_status = Some(e),
                    }
                    cx.notify();
                });
                break;
            }
        })
        .detach();
    }

    /// Fetch de personagens live (mesmo padrão thread-tokio + poll do stash).
    fn start_char_fetch(&mut self, cx: &mut Context<Self>) {
        self.char_load = CharLoad::Loading;
        let fetch_game = self.settings.game.clone();
        let slot: CharSlot = Arc::new(Mutex::new(None));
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
                let game = auth::game();
                list_characters(&client, &token, &game).await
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
            if let Some(res) = taken {
                let _ = this.update(cx, |app, cx| {
                    // Lista pedida para o jogo anterior: descartada (o reset já
                    // pôs `char_load` em Idle).
                    if app.settings.game != fetch_game {
                        return;
                    }
                    app.char_load = match res {
                        Ok(chars) => CharLoad::Done(chars),
                        Err(e) => CharLoad::Err(e),
                    };
                    // Ligas das personagens (ex.: SSF de PoE2) entram no select.
                    if app.league_select.is_some() {
                        app.sync_league_select(cx);
                    }
                    cx.notify();
                });
                break;
            }
        })
        .detach();
    }

    fn render_characters(&self) -> impl IntoElement {
        let th = &self.theme;
        match &self.char_load {
            CharLoad::Idle | CharLoad::Loading => div()
                .flex()
                .items_center()
                .justify_center()
                .size_full()
                .child(spinner(th, Some(ui::t("Loading characters…"))))
                .into_any_element(),
            CharLoad::Err(e) => div()
                .p_3()
                .text_color(th.bad)
                .font_family(FONT)
                .child(ui::i18n::tr(e))
                .into_any_element(),
            CharLoad::Done(chars) => {
                let mut col = div().flex().flex_col().gap_1().p_3().child(
                    div()
                        .text_color(th.c_rare)
                        .font_family(FONT)
                        .text_size(px(15.0))
                        .pb_1()
                        .child(ui::tf("Characters ({})", &[&chars.len()])),
                );
                for c in chars {
                    let league = c.league.clone().unwrap_or_default();
                    col = col.child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .px_2()
                            .py_1()
                            .border_b_1()
                            .border_color(th.line_0)
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .text_color(if c.current { th.c_rare } else { th.fg_0 })
                                            .font_family(FONT)
                                            .child(c.name.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_color(th.ramp_3)
                                            .font_family(FONT)
                                            .text_size(px(11.0))
                                            .child(ui::tf("Lv {} {}", &[&c.level, &c.class])),
                                    ),
                            )
                            .child(
                                div()
                                    .text_color(th.ramp_3)
                                    .font_family(FONT)
                                    .text_size(px(11.0))
                                    .child(league),
                            ),
                    );
                }
                col.into_any_element()
            }
        }
    }

    /// Ecrã Builds (estilo pob-redux): login GGG + import (API/PoB) + lista de
    /// builds guardadas ordenada por última abertura (abrir = ir à Personagens).
    fn render_builds(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let th = &self.theme;
        let busy = self.busy;

        // ── Bloco da conta (login/logout) ──
        let account_block = match &self.account {
            Some(name) => div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .font_family(FONT)
                        .text_color(th.fg_0)
                        .child(ui::tf("GGG account: {}", &[&name])),
                )
                .child(builds_btn(
                    th,
                    "logout",
                    ui::t("Sign out"),
                    !busy,
                    cx.listener(|app, _, _, cx| app.do_logout(cx)),
                )),
            None => div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .font_family(FONT)
                        .text_color(th.ramp_3)
                        .child(ui::t("No account linked")),
                )
                .child(builds_btn(
                    th,
                    "login",
                    ui::t("Link GGG account"),
                    !busy,
                    cx.listener(|app, _, _, cx| app.start_login(cx)),
                )),
        };

        // ── Bloco de import ──
        let mut import_block =
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(div().flex().items_center().gap_2().child(builds_btn(
                    th,
                    "imp-pob",
                    ui::t("Import PoB code (from clipboard)"),
                    !busy,
                    cx.listener(|app, _, _, cx| app.import_pob_from_clipboard(cx)),
                )));
        if self.account.is_some() {
            // Import da conta: lista de personagens live com botão Importar.
            let api_section = if !self.api_list_open {
                div().child(builds_btn(
                    th,
                    "load-api",
                    ui::t("Load account characters"),
                    !busy,
                    cx.listener(|app, _, _, cx| {
                        app.api_list_open = true;
                        if matches!(app.char_load, CharLoad::Idle) {
                            app.start_char_fetch(cx);
                        } else {
                            cx.notify();
                        }
                    }),
                ))
            } else {
                match &self.char_load {
                    CharLoad::Idle | CharLoad::Loading => {
                        div().child(spinner(th, Some(ui::t("Loading characters…"))))
                    }
                    CharLoad::Err(e) => div().text_color(th.bad).font_family(FONT).child(ui::i18n::tr(e)),
                    CharLoad::Done(chars) => {
                        // Muitas personagens → pesquisa + lista scrollável.
                        let f = self.api_filter.trim().to_lowercase();
                        let shown: Vec<&CharacterSummary> = chars
                            .iter()
                            .filter(|c| {
                                f.is_empty()
                                    || c.name.to_lowercase().contains(&f)
                                    || c.class.to_lowercase().contains(&f)
                            })
                            .collect();
                        let header = div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .font_family(FONT)
                                    .text_size(px(12.0))
                                    .text_color(th.ramp_3)
                                    .child(ui::tf("Account characters ({}/{})", &[&shown.len(), &chars.len()])),
                            )
                            .child(div().w(px(200.0)).child(match &self.api_filter_input {
                                Some(inp) => inp.clone().into_any_element(),
                                None => div().into_any_element(),
                            }));
                        let mut list = div()
                            .id("api-list")
                            .flex()
                            .flex_col()
                            .gap_1()
                            .max_h(px(220.0))
                            .overflow_y_scroll();
                        for c in shown {
                            let name = c.name.clone();
                            list = list.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .px_2()
                                    .py_1()
                                    .border_b_1()
                                    .border_color(th.line_0)
                                    .child(div().font_family(FONT).text_color(th.fg_0).child(
                                        ui::tf("{}  ·  Lv {} {}", &[&c.name, &c.level, &c.class]),
                                    ))
                                    .child(builds_btn(
                                        th,
                                        SharedString::from(format!("imp-api-{name}")),
                                        ui::t("Import"),
                                        !busy,
                                        cx.listener(move |app, _, _, cx| {
                                            app.import_api_char(name.clone(), cx)
                                        }),
                                    )),
                            );
                        }
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(header)
                            .child(list)
                            .child(builds_btn(
                                th,
                                "api-close",
                                ui::t("Close list"),
                                true,
                                cx.listener(|app, _, _, cx| app.collapse_api_list(cx)),
                            ))
                    }
                }
            };
            import_block = import_block.child(api_section);
        }

        // ── Topo fixo: título + conta + import + estado ──
        let mut top = div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .font_family(FONT)
                    .text_color(th.c_rare)
                    .text_size(px(16.0))
                    .child("Builds"),
            )
            .child(account_block)
            .child(sep(th))
            .child(import_block);
        if let Some(msg) = &self.builds_status {
            top = top.child(
                div()
                    .font_family(FONT)
                    .text_size(px(12.0))
                    .text_color(if {
                        // Erros nas duas línguas (as mensagens passam pelo i18n).
                        let m = msg.to_lowercase();
                        ["falh", "não lig", "erro", "fail", "not linked", "error"].iter().any(|k| m.contains(k))
                    } {
                        th.bad
                    } else {
                        th.ramp_3
                    })
                    .child(ui::i18n::tr(msg)),
            );
        }

        // ── Pesquisa + contagem ──
        let filter = self.builds_filter.trim().to_lowercase();
        let visible: Vec<&BuildEntry> = self
            .builds
            .iter()
            .filter(|b| {
                filter.is_empty()
                    || b.name.to_lowercase().contains(&filter)
                    || b.class.to_lowercase().contains(&filter)
            })
            .collect();
        let search_box = div()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                div()
                    .font_family(FONT)
                    .text_color(th.c_rare)
                    .text_size(px(14.0))
                    .child(ui::tf("Saved builds ({}/{})", &[&visible.len(), &self.builds.len()])),
            )
            .child(div().w(px(240.0)).child(match &self.builds_filter_input {
                Some(inp) => inp.clone().into_any_element(),
                None => div().into_any_element(),
            }));

        // ── Lista scrollável das builds (ordenada por recente) ──
        let mut list = div()
            .id("builds-list")
            .flex()
            .flex_col()
            .gap_1()
            .flex_1()
            .overflow_y_scroll()
            .pt_1();
        if visible.is_empty() {
            list = list.child(
                div()
                    .font_family(FONT)
                    .text_size(px(12.0))
                    .text_color(th.ramp_3)
                    .child(if self.builds.is_empty() {
                        ui::t("None yet — import from the account or by PoB code.").to_string()
                    } else {
                        ui::t("No results for the search.").to_string()
                    }),
            );
        }
        for b in visible {
            let name = b.name.clone();
            let when = b
                .last_opened
                .clone()
                .map(|t| ui::tf("opened {}", &[&(short_date(&t))]))
                .or_else(|| {
                    b.imported_at
                        .clone()
                        .map(|t| ui::tf("imported {}", &[&(short_date(&t))]))
                })
                .unwrap_or_default();
            let league = b.league.clone().unwrap_or_default();
            let tag = if b.from_pob { "PoB" } else { "API" };
            let confirming = self.pending_delete.as_deref() == Some(name.as_str());

            // Área clicável (esquerda) = abrir a build.
            let open_name = name.clone();
            let left = div()
                .id(SharedString::from(format!("open-{name}")))
                .flex()
                .flex_col()
                .flex_1()
                .cursor_pointer()
                .on_click(cx.listener(move |app, _, _, cx| app.open_build(open_name.clone(), cx)))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .font_family(FONT)
                                .text_color(th.fg_0)
                                .child(b.name.clone()),
                        )
                        .child(
                            div()
                                .px_1()
                                .rounded_xs()
                                .bg(th.bg_0)
                                .text_size(px(9.0))
                                .text_color(th.ramp_3)
                                .child(tag),
                        ),
                )
                .child(
                    div()
                        .font_family(FONT)
                        .text_size(px(11.0))
                        .text_color(th.ramp_3)
                        .child(ui::tf("Lv {} {}  ·  {}", &[&b.level, &b.class, &league])),
                );

            // Lado direito: confirmação de apagar OU data + botão 🗑.
            let right = if confirming {
                let yes = name.clone();
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .font_family(FONT)
                            .text_size(px(11.0))
                            .text_color(th.bad)
                            .child(ui::t("Delete?")),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("yes-{name}")))
                            .px_1()
                            .rounded_xs()
                            .bg(th.bg_0)
                            .text_size(px(11.0))
                            .text_color(th.bad)
                            .cursor_pointer()
                            .hover(|s| s.bg(th.surface_hover))
                            .on_click(
                                cx.listener(move |app, _, _, cx| app.delete_build(yes.clone(), cx)),
                            )
                            .child(ui::t("Yes")),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("no-{name}")))
                            .px_1()
                            .rounded_xs()
                            .bg(th.bg_0)
                            .text_size(px(11.0))
                            .text_color(th.ramp_2)
                            .cursor_pointer()
                            .hover(|s| s.bg(th.surface_hover))
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.pending_delete = None;
                                cx.notify();
                            }))
                            .child(ui::t("No")),
                    )
            } else {
                let del = name.clone();
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .font_family(FONT)
                            .text_size(px(11.0))
                            .text_color(th.ramp_2)
                            .child(when),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("del-{name}")))
                            .px_1()
                            .rounded_xs()
                            .text_size(px(12.0))
                            .text_color(th.ramp_2)
                            .cursor_pointer()
                            .hover(|s| s.text_color(th.bad))
                            .on_click(cx.listener(move |app, _, _, cx| {
                                app.pending_delete = Some(del.clone());
                                cx.notify();
                            }))
                            .child("🗑"),
                    )
            };

            list = list.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px_2()
                    .py_1()
                    .rounded_sm()
                    .border_b_1()
                    .border_color(th.line_0)
                    .hover(|s| s.bg(th.surface_hover))
                    .child(left)
                    .child(right),
            );
        }

        div()
            .flex()
            .flex_col()
            .size_full()
            .p_3()
            .gap_3()
            .child(top)
            .child(sep(th))
            .child(search_box)
            .child(list)
    }

    fn render_price_check(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let th = &self.theme;
        let show_trades = self.pc_show_trades;

        // Tabs Item | Trades — cada zona ocupa a altura toda e faz scroll só
        // dentro de si (antes empilhava tudo e os resultados ficavam cortados).
        let tab = |label: &'static str,
                   active: bool,
                   to_trades: bool,
                   th: &Theme,
                   cx: &mut Context<Self>| {
            let (bg, fg, bc) = if active {
                (th.bg_2, th.fg_0, th.focus)
            } else {
                (th.bg_0, th.ramp_2, th.line_0)
            };
            div()
                .id(SharedString::from(format!("pc-tab-{label}")))
                .px_3()
                .py_1p5()
                .rounded_xs()
                .border_b_2()
                .border_color(bc)
                .bg(bg)
                .text_color(fg)
                .font_family(FONT)
                .text_size(px(13.0))
                .cursor_pointer()
                .hover(|s| s.text_color(th.fg_0))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.pc_show_trades = to_trades;
                    cx.notify();
                }))
                .child(label.to_string())
        };
        let tabs = div()
            .flex()
            .gap_2()
            .child(tab("Item", !show_trades, false, th, cx))
            .child(tab("Trades", show_trades, true, th, cx));

        // Lê o pc só agora: read(cx) prende cx, e as tabs acima precisavam de
        // cx.listener (mutável). Depois das tabs, cx está livre.
        let pc = self.price.read(cx);
        let cmp = pc.delta_load.compare();

        let body = if show_trades {
            // Zona Trade: botão de pesquisa + resultados scrolláveis.
            let mut z = div().flex().flex_col().flex_1().gap_2().w(px(CARD_W));
            if let Some(item) = pc.item.clone() {
                z = z.child(trade_search_button(th, &self.price, item, pc.filters_dirty));
            }
            z.child(
                div()
                    .id("pc-trade-scroll")
                    .flex_1()
                    .overflow_y_scroll()
                    .child(trade_results(
                        th,
                        &pc.trade_load,
                        pc.item.as_ref().is_some_and(|it| is_gem(&it.item_class)),
                    )),
            )
            .into_any_element()
        } else {
            // Zona Item: card + delta, scrollável.
            let mut z = div()
                .id("pc-card-scroll")
                .flex()
                .flex_col()
                .flex_1()
                .overflow_y_scroll()
                .gap_2()
                .w(px(CARD_W))
                .child(item_hover_body(
                    th,
                    &pc.item,
                    &pc.parse_error,
                    cmp,
                    &self.price,
                    pc,
                ));
            if let Some(d) = delta_extra(th, &pc.delta_load, &pc.item) {
                z = z.child(d);
            }
            z.into_any_element()
        };

        div()
            .flex()
            .flex_col()
            .size_full()
            .p_3()
            .gap_2()
            .child(tabs)
            .child(body)
    }

    /// Lê as personagens já importadas na DB local (sync, rápido).
    fn load_calc_picklist(&mut self) {
        let game = auth::game();
        let res =
            core::db::open_file(auth::user_db_path()).and_then(|conn| list_saved(&conn, &game));
        self.calc_load = match res {
            Ok(list) if list.is_empty() => {
                CalcLoad::Err(ui::t("no imported characters — import one in the app").into())
            }
            Ok(list) => CalcLoad::Pick(list),
            Err(e) => CalcLoad::Err(e),
        };
    }

    /// Corre `core::calc::calculate` (síncrono, sem rede) numa thread p/ não
    /// bloquear a UI; abre a DB de personagens + a DB de dados de jogo.
    /// Nome da personagem ativa (definida ao abrir uma build / calcular). Fallback
    /// à build mais recente. Usado pelos ecrãs Overview/Items/Gems.
    pub(crate) fn active_char_name(&self, cx: &mut Context<Self>) -> Option<String> {
        self.price.read(cx).active_char.clone().or_else(|| {
            most_recent_build(
                &core::db::open_file(auth::user_db_path()).ok()?,
                &self.settings.game,
            )
        })
    }

    /// Snapshot JSON cru (equipment/skills/…) da personagem ativa, lido da DB
    /// local. `None` se não houver personagem ativa ou falhar o load.
    pub(crate) fn active_snapshot(&self, cx: &mut Context<Self>) -> Option<serde_json::Value> {
        let name = self.active_char_name(cx)?;
        let conn = core::db::open_file(auth::user_db_path()).ok()?;
        core::account::character::load_character(&conn, &self.settings.game, &name)
            .ok()
            .flatten()
            .map(|s| s.data)
    }

    pub(crate) fn start_calc(&mut self, name: String, cx: &mut Context<Self>) {
        // A build mudou → invalida a cache de contribuição (os deltas já não
        // batem com a build atual).
        self.contrib_cache.clear();
        self.tree_power_cache.clear();
        self.tree_power_base.clear();
        self.tree_power_overrides.clear();
        self.invalidate_select_preview();
        self.invalidate_read_models();
        // Candidatos a support ficam desactualizados com a nova build.
        self.cancel_support_cand();
        // A personagem calculada passa a ser a ATIVA p/ o delta do price-check.
        let active = name.clone();
        self.price.update(cx, |pc, _| pc.active_char = Some(active));
        self.prefetch_icons(name.clone(), cx);
        self.calc_load = CalcLoad::Calculating(name.clone());
        crate::perf::log_event("calc_start", &format!("char={name}"));
        let slot: CalcSlot = Arc::new(Mutex::new(None));
        let worker_slot = slot.clone();
        let game = auth::game();
        // Resultado de um cálculo lançado antes de trocar de jogo: descartado.
        let calc_game = game.clone();
        let calc_t0 = std::time::Instant::now();
        let calc_name = name.clone();
        std::thread::spawn(move || {
            let res = (|| {
                let mut conn = core::db::open_file(auth::user_db_path())?;
                let game_db = core::db::open_file(auth::game_db_path())?;
                // Ligada a outra versão da árvore (ex. 0.5 quando a app usa a
                // 1.0): volta a ligar a partir do snapshot guardado, pra o
                // cálculo usar os nós da árvore em uso. Rascunhos não (perdiam
                // as edições).
                if !core::build_edit::is_draft(&name)
                    && core::tree_id_map::link_is_stale(&conn, &game_db, &game, &name)
                {
                    if let Err(e) = core::gamedata::link_saved_character(&mut conn, &game_db, &game, &name, "tree-version") {
                        eprintln!("[calc] relink p/ a versão da árvore em uso falhou: {e}");
                    }
                }
                calculate(&conn, &game_db, &game, &name, 0)
            })();
            crate::perf::log_event(
                "calc_done",
                &format!(
                    "char={calc_name} dur_ms={:.1} ok={}",
                    calc_t0.elapsed().as_secs_f64() * 1000.0,
                    res.is_ok() as u8
                ),
            );
            if let Ok(mut g) = worker_slot.lock() {
                *g = Some(res);
            }
        });

        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(300))
                .await;
            let taken = slot.lock().ok().and_then(|mut g| g.take());
            if let Some(res) = taken {
                let _ = this.update(cx, |app, cx| {
                    if app.settings.game != calc_game {
                        return;
                    }
                    app.calc_load = match res {
                        Ok(r) => CalcLoad::Done(Box::new(r)),
                        Err(e) => CalcLoad::Err(e),
                    };
                    app.invalidate_read_models();
                    app.sync_price_main_skill(cx);
                    // O scan da árvore estava à espera do cálculo → relança.
                    if app.tree_scan_status.as_deref() == Some(ui::t(TREE_SCAN_WAITING_CALC)) {
                        app.tree_scan_status = None;
                        let err = match &app.calc_load {
                            CalcLoad::Err(e) => Some(e.clone()),
                            _ => None,
                        };
                        if matches!(app.calc_load, CalcLoad::Done(_)) {
                            app.start_tree_power_scan(cx);
                        } else if let Some(e) = err {
                            app.tree_scan_status = Some(ui::tf("no calculation — {}", &[&ui::i18n::tr(&e.to_string())]));
                        }
                    }
                    cx.notify();
                });
                break;
            }
        })
        .detach();
    }

    /// Guarda snapshot de `character_skills` na 1ª abertura Gems desta char.
    pub(crate) fn ensure_skills_snapshot(&mut self, ch: Option<&str>) {
        let Some(ch) = ch else {
            return;
        };
        if self
            .imported_skills
            .as_ref()
            .is_some_and(|(c, _)| c == ch)
        {
            return;
        }
        if let Some(Ok(snap)) = self.with_user_db(|conn| {
            crate::perf::time("gems.snapshot_skills", || {
                core::build_edit::snapshot_skills(conn, &auth::game(), ch)
            })
        }) {
            self.imported_skills = Some((ch.to_string(), snap));
        }
    }

    /// Repor gems ao snapshot importado (transaccional) + recalcular.
    pub(crate) fn reset_skills_to_imported(&mut self, cx: &mut Context<Self>) {
        let Some((ch, snap)) = self.imported_skills.clone() else {
            return;
        };
        let game = auth::game();
        self.apply_edit(cx, move |conn, name| {
            if name != ch {
                return Ok(());
            }
            core::build_edit::restore_skills(conn, &game, name, &snap)
        });
        self.cancel_support_cand();
    }

    pub(crate) fn cancel_support_cand(&mut self) {
        self.support_cand_gen = self.support_cand_gen.wrapping_add(1);
        self.support_cand = SupportCandState::Idle;
    }

    /// Arranca scan de candidatos (add ou swap) em background, com progresso.
    pub(crate) fn start_support_cand(
        &mut self,
        mode: SupportCandMode,
        active_geid: Option<String>,
        level: i64,
        exclude_geids: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(name) = self.active_char_name(cx) else {
            return;
        };
        if !matches!(self.calc_load, CalcLoad::Done(_)) {
            return;
        }
        let gen = self.support_cand_gen.wrapping_add(1);
        self.support_cand_gen = gen;
        self.support_cand = SupportCandState::Scanning {
            mode: mode.clone(),
            done: 0,
            total: 0,
            list: Vec::new(),
        };
        cx.notify();

        let game = auth::game();
        type CandChunk = (u64, usize, usize, bool, Vec<SupportCandView>);
        let slot: Arc<Mutex<Option<CandChunk>>> = Arc::new(Mutex::new(None));
        let worker_slot = slot.clone();
        let mode_bg = mode.clone();

        std::thread::spawn(move || {
            let Ok(conn) = core::db::open_file(auth::user_db_path()) else {
                return;
            };
            let Ok(game_db) = core::db::open_file(auth::game_db_path()) else {
                return;
            };
            let Ok(all) = core::gem_edit::list_support_gems(&game_db, &game) else {
                return;
            };
            let (compat, rest) = core::gem_edit::partition_compatible(
                &game_db,
                &game,
                active_geid.as_deref(),
                &all,
            );
            // Compatíveis primeiro; resto no fim (ou omitidos se forem demasiados).
            let mut ordered: Vec<(core::gem_edit::SupportGemInfo, bool)> = compat
                .into_iter()
                .map(|g| (g, true))
                .collect();
            // Limita o «resto» a 40 p/ não pontuar 500+ no scan.
            for g in rest.into_iter().take(40) {
                ordered.push((g, false));
            }
            ordered.retain(|(g, _)| !exclude_geids.iter().any(|e| e == &g.granted_effect_id));
            let total = ordered.len();
            if let Ok(mut g) = worker_slot.lock() {
                *g = Some((gen, 0, total, total == 0, Vec::new()));
            }
            if total == 0 {
                return;
            }
            let Ok(base) = calculate(&conn, &game_db, &game, &name, 0) else {
                return;
            };
            let mut scored: Vec<SupportCandView> = Vec::new();
            let batch = 4usize;
            let mut done = 0usize;
            for chunk in ordered.chunks(batch) {
                // Cancelado?
                // (gen comparado no poll da UI)
                for (gem, compatible) in chunk {
                    let score = match &mode_bg {
                        SupportCandMode::Add { group } => core::gem_edit::score_add(
                            &conn, &game_db, &game, &name, *group, &base, gem, level,
                        ),
                        SupportCandMode::Swap { group, position } => core::gem_edit::score_swap(
                            &conn,
                            &game_db,
                            &game,
                            &name,
                            *group,
                            *position,
                            &base,
                            gem,
                            level,
                        ),
                    };
                    done += 1;
                    if let Ok((delta, pct)) = score {
                        scored.push(SupportCandView {
                            name: gem.name.clone(),
                            granted_effect_id: gem.granted_effect_id.clone(),
                            natural_max_level: gem.natural_max_level,
                            delta,
                            pct,
                            compatible: *compatible,
                        });
                    }
                    // Reordena progressivamente (ganho primeiro).
                    scored.sort_by(|a, b| {
                        b.delta
                            .total_cmp(&a.delta)
                            .then_with(|| a.name.cmp(&b.name))
                    });
                }
                let finished = done >= total;
                if let Ok(mut g) = worker_slot.lock() {
                    *g = Some((gen, done, total, finished, scored.clone()));
                }
                if finished {
                    break;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        });

        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(100))
                .await;
            let taken = slot.lock().ok().and_then(|mut g| g.take());
            let Some((sid, done, total, finished, list)) = taken else {
                let still = this
                    .update(cx, |app, _| {
                        app.support_cand_gen == gen
                            && matches!(app.support_cand, SupportCandState::Scanning { .. })
                    })
                    .unwrap_or(false);
                if !still {
                    break;
                }
                continue;
            };
            let cont = this
                .update(cx, |app, cx| {
                    if app.support_cand_gen != sid {
                        return false;
                    }
                    let mode = match &app.support_cand {
                        SupportCandState::Scanning { mode, .. }
                        | SupportCandState::Ready { mode, .. } => mode.clone(),
                        SupportCandState::Idle => return false,
                    };
                    app.support_cand = if finished {
                        SupportCandState::Ready { mode, list }
                    } else {
                        SupportCandState::Scanning {
                            mode,
                            done,
                            total,
                            list,
                        }
                    };
                    cx.notify();
                    !finished
                })
                .unwrap_or(false);
            if !cont {
                break;
            }
        })
        .detach();
    }

    /// Dispara o cálculo de contribuição de uma fonte (`owner_type:owner_id`)
    /// numa thread de fundo, guardando o resultado em `contrib_cache`.
    /// Idempotente por chave: não re-dispara se já há pedido para essa fonte.
    /// Padrão de `start_calc` (std::thread + cx.spawn a poll do slot).
    ///
    /// `weapon_set` usa o mesmo valor do cálculo atual da app
    /// (`start_calc` chama `calculate(..., 0)`).
    pub(crate) fn start_contrib(&mut self, key: String, cx: &mut Context<Self>) {
        if self.contrib_cache.contains_key(&key) {
            return;
        }
        let Some(name) = self.active_char_name(cx) else {
            return;
        };
        let (owner_type, owner_id) = match key.split_once(':') {
            Some((t, i)) => (t.to_string(), i.to_string()),
            None => return,
        };
        let game = auth::game();
        let ws = 0; // mesmo weapon_set do cálculo atual da app
        // Supports medem-se na sua própria skill (reference_skill); o resto na
        // skill principal escolhida no Overview.
        let skill: gamedata::SkillRef = if owner_type == "support" {
            (None, None, None)
        } else {
            self.main_skill_ref()
        };

        self.contrib_cache.insert(key.clone(), ContribLoad::Calculating);
        cx.notify();

        let slot: ContribSlot = Arc::new(Mutex::new(None));
        let worker_slot = slot.clone();
        std::thread::spawn(move || {
            let res = (|| {
                let conn = core::db::open_file(auth::user_db_path())?;
                let game_db = core::db::open_file(auth::game_db_path())?;
                if owner_type == "equip" {
                    // Delta de EQUIPAR um item do pool (vs o actualmente no slot).
                    equip_item_deltas(&conn, &game_db, &game, &name, &owner_id, ws)
                } else {
                    let cache = gamedata::BaseCache::default();
                    gamedata::source_contribution(
                        &cache,
                        &conn,
                        &game_db,
                        &game,
                        &name,
                        &owner_type,
                        &owner_id,
                        skill.0,
                        skill.1.as_deref(),
                        skill.2.as_deref(),
                        ws,
                    )
                }
            })();
            if let Ok(mut g) = worker_slot.lock() {
                *g = Some(res);
            }
        });

        cx.spawn(
            async move |this, cx| loop {
                cx.background_executor()
                    .timer(Duration::from_millis(300))
                    .await;
                let taken = slot.lock().ok().and_then(|mut g| g.take());
                if let Some(res) = taken {
                    let _ = this.update(cx, |app, cx| {
                        app.contrib_cache.insert(
                            key.clone(),
                            match res {
                                Ok(deltas) => {
                                    let entries: Vec<ContribEntry> = deltas
                                        .into_iter()
                                        .map(|d| ContribEntry {
                                            stat: d.stat,
                                            base: d.base,
                                            delta: d.delta,
                                            pct: d.pct,
                                        })
                                        .collect();
                                    if entries.is_empty() {
                                        ContribLoad::Empty
                                    } else {
                                        ContribLoad::Ready(entries)
                                    }
                                }
                                Err(_) => ContribLoad::Empty,
                            },
                        );
                        cx.notify();
                    });
                    break;
                }
            },
        )
        .detach();
    }

    /// Estado de contribuição para o bloco `ui::contrib`.
    /// `ContribLoad::Empty` mapeia para `Ready([])` («sem efeito mensurável»).
    pub(crate) fn contrib_state(&self, key: &str) -> Option<ContribState> {
        self.contrib_cache.get(key).map(|load| match load {
            ContribLoad::Calculating => ContribState::Pending,
            ContribLoad::Ready(e) => ContribState::Ready(e.clone()),
            ContribLoad::Empty => ContribState::Ready(Vec::new()),
        })
    }

    fn tree_power_key(add: bool, ids: &[i64]) -> String {
        let mut v = ids.to_vec();
        v.sort_unstable();
        let list = v
            .iter()
            .map(|i| i.to_string())
            .collect::<Vec<_>>()
            .join(",");
        if add {
            format!("add:{list}")
        } else {
            format!("rem:{list}")
        }
    }

    pub(crate) fn tree_power_state(&self, key: &str) -> ContribState {
        match self.tree_power_cache.get(key) {
            None => ContribState::None,
            Some(ContribLoad::Calculating) => ContribState::Pending,
            Some(ContribLoad::Ready(e)) => ContribState::Ready(e.clone()),
            Some(ContribLoad::Empty) => ContribState::Ready(Vec::new()),
        }
    }

    /// `node_power_compute` em background (padrão `start_contrib`).
    pub(crate) fn start_node_power(
        &mut self,
        key: String,
        add: Vec<i64>,
        remove: Vec<i64>,
        cx: &mut Context<Self>,
    ) {
        if self.tree_power_cache.contains_key(&key) {
            return;
        }
        let Some(name) = self.active_char_name(cx) else {
            return;
        };
        let game = auth::game();
        let ws = 0i64;
        let skill: gamedata::SkillRef = self.main_skill_ref();
        let base = self.tree_power_base.clone();
        let overrides = self.tree_power_overrides.clone();

        self.tree_power_cache
            .insert(key.clone(), ContribLoad::Calculating);
        cx.notify();

        let slot: ContribSlot = Arc::new(Mutex::new(None));
        let worker_slot = slot.clone();
        std::thread::spawn(move || {
            let res = (|| {
                let conn = core::db::open_file(auth::user_db_path())?;
                let game_db = core::db::open_file(auth::game_db_path())?;
                gamedata::node_power_compute(
                    &base, &overrides, &conn, &game_db, &game, &name, &add, &remove, &skill, ws,
                )
            })();
            if let Ok(mut g) = worker_slot.lock() {
                *g = Some(res);
            }
        });

        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(300))
                .await;
            let taken = slot.lock().ok().and_then(|mut g| g.take());
            if let Some(res) = taken {
                let _ = this.update(cx, |app, cx| {
                    app.tree_power_cache.insert(
                        key.clone(),
                        match res {
                            Ok(deltas) => {
                                let entries: Vec<ContribEntry> = deltas
                                    .into_iter()
                                    .map(|d| ContribEntry {
                                        stat: d.stat,
                                        base: d.base,
                                        delta: d.delta,
                                        pct: d.pct,
                                    })
                                    .collect();
                                if entries.is_empty() {
                                    ContribLoad::Empty
                                } else {
                                    ContribLoad::Ready(entries)
                                }
                            }
                            Err(_) => ContribLoad::Empty,
                        },
                    );
                    cx.notify();
                });
                break;
            }
        })
        .detach();
    }

    /// Debounce 150 ms + pedido single/path (como o Tauri).
    fn schedule_tree_power_for(&mut self, idx: usize, cx: &mut Context<Self>) {
        if let Some((_, local, is_add)) = self.passive_tree.hover_path(idx) {
            self.tree_preview = Some((local, is_add));
        } else {
            self.tree_preview = None;
        }
        self.tree_hover_settle_gen = self.tree_hover_settle_gen.wrapping_add(1);
        let gen = self.tree_hover_settle_gen;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(150))
                .await;
            let _ = this.update(cx, |app, cx| {
                if app.tree_hover_settle_gen != gen || app.hovered_node != Some(idx) {
                    return;
                }
                let Some((pob_ids, _, is_add)) = app.passive_tree.hover_path(idx) else {
                    return;
                };
                // Single: só o nó sob o rato.
                let single_id = app
                    .passive_tree
                    .nodes
                    .get(idx)
                    .map(|n| n.pob_id)
                    .unwrap_or(0);
                let (s_add, s_rem) = if is_add {
                    (vec![single_id], vec![])
                } else {
                    (vec![], vec![single_id])
                };
                let sk = if is_add {
                    Self::tree_power_key(true, &s_add)
                } else {
                    Self::tree_power_key(false, &s_rem)
                };
                app.start_node_power(sk, s_add, s_rem, cx);
                if pob_ids.len() > 1 {
                    let (p_add, p_rem) = if is_add {
                        (pob_ids.clone(), vec![])
                    } else {
                        (vec![], pob_ids.clone())
                    };
                    let pk = if is_add {
                        Self::tree_power_key(true, &p_add)
                    } else {
                        Self::tree_power_key(false, &p_rem)
                    };
                    app.start_node_power(pk, p_add, p_rem, cx);
                }
            });
        })
        .detach();
    }

    /// Cancela o scan anterior (bump `SCAN_GEN`) e arranca um novo.
    fn cancel_tree_scan(&mut self) {
        let _ = gamedata::SCAN_GEN.fetch_add(1, Ordering::SeqCst);
        self.tree_scan_id = 0;
        self.tree_scan_done = 0;
        self.tree_scan_total = 0;
        self.tree_scan_finished = true;
    }

    /// Scan F2 em background: alocados («tirar») + não alocados por BFS.
    /// Lotes ~16 → `tree_power_cache` + progresso.
    fn start_tree_power_scan(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.calc_load, CalcLoad::Done(_)) {
            // Sem cálculo base ainda: arranca-o (se não estiver a correr) e o
            // fim do `start_calc` relança este scan. Antes ficava «sem cálculo
            // — abre o Overview primeiro» preso no rodapé mesmo com os deltas
            // do hover a funcionar.
            if !matches!(self.calc_load, CalcLoad::Calculating(_)) {
                if let Some(name) = self.active_char_name(cx) {
                    self.start_calc(name, cx);
                }
            }
            self.tree_scan_status = Some(ui::t(TREE_SCAN_WAITING_CALC).into());
            cx.notify();
            return;
        }
        let Some(name) = self.active_char_name(cx) else {
            self.tree_scan_status = Some(ui::t("no active character").into());
            cx.notify();
            return;
        };
        self.cancel_tree_scan();
        self.tree_scan_status = None;
        let scan = gamedata::SCAN_GEN.fetch_add(1, Ordering::SeqCst) + 1;
        self.tree_scan_id = scan;
        self.tree_scan_finished = false;

        let alloc = self.passive_tree.allocated_set();
        let start = core::passive_path::find_start(
            &self.passive_tree.graph,
            &alloc,
            self.passive_tree.class_index,
        );
        let vis = self.passive_tree.visible_asc_set();
        let clusters = std::collections::HashSet::new();
        let (add, remove) = core::tree_scan::scan_queues(
            &self.passive_tree.graph,
            &alloc,
            start,
            &vis,
            &clusters,
        );
        // Jobs: remove primeiro, depois add (já ordenado por distância).
        let mut jobs: Vec<(bool, i64)> = remove.iter().map(|&id| (false, id)).collect();
        jobs.extend(add.iter().map(|&id| (true, id)));
        let total = jobs.len();
        self.tree_scan_total = total;
        self.tree_scan_done = 0;
        if total == 0 {
            self.tree_scan_finished = true;
            cx.notify();
            return;
        }
        cx.notify();

        let game = auth::game();
        let base = self.tree_power_base.clone();
        let overrides = self.tree_power_overrides.clone();
        let batch_size = 16usize;
        let scan_skill: gamedata::SkillRef = self.main_skill_ref();
        // Canal: lotes → UI  (scan, done, total, finished, results)
        type ScanChunk = (
            u64,
            usize,
            usize,
            bool,
            Vec<(String, Vec<i64>, Result<Vec<StatDelta>, String>)>,
        );
        let slot: Arc<Mutex<Option<ScanChunk>>> = Arc::new(Mutex::new(None));
        let worker_slot = slot.clone();

        std::thread::spawn(move || {
            let conn = match core::db::open_file(auth::user_db_path()) {
                Ok(c) => c,
                Err(e) => {
                    eprintln!("[tree_scan] user db: {e}");
                    if let Ok(mut g) = worker_slot.lock() {
                        *g = Some((
                            scan,
                            0,
                            total,
                            true,
                            vec![("__err__".into(), vec![], Err(format!("user db: {e}")))],
                        ));
                    }
                    return;
                }
            };
            let game_db = match core::db::open_file(auth::game_db_path()) {
                Ok(c) => c,
                Err(e) => {
                    eprintln!("[tree_scan] game db: {e}");
                    if let Ok(mut g) = worker_slot.lock() {
                        *g = Some((
                            scan,
                            0,
                            total,
                            true,
                            vec![("__err__".into(), vec![], Err(format!("game db: {e}")))],
                        ));
                    }
                    return;
                }
            };
            let skill: gamedata::SkillRef = scan_skill;
            let ws = 0i64;
            let live = || gamedata::SCAN_GEN.load(Ordering::SeqCst) == scan;
            let mut done = 0usize;
            for chunk in jobs.chunks(batch_size) {
                if !live() {
                    return;
                }
                let mut results = Vec::with_capacity(chunk.len());
                for &(is_add, id) in chunk {
                    if !live() {
                        return;
                    }
                    let (a, r): (Vec<i64>, Vec<i64>) = if is_add {
                        (vec![id], vec![])
                    } else {
                        (vec![], vec![id])
                    };
                    let key = if is_add {
                        format!("add:{id}")
                    } else {
                        format!("rem:{id}")
                    };
                    let res = gamedata::node_power_compute(
                        &base, &overrides, &conn, &game_db, &game, &name, &a, &r, &skill, ws,
                    );
                    if let Err(ref e) = res {
                        eprintln!("[tree_scan] node_power {key}: {e}");
                    }
                    results.push((key, vec![id], res));
                    done += 1;
                }
                let finished = done >= total;
                if let Ok(mut g) = worker_slot.lock() {
                    *g = Some((scan, done, total, finished, results));
                }
                if finished {
                    break;
                }
            }
        });

        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(80))
                .await;
            let taken = slot.lock().ok().and_then(|mut g| g.take());
            let Some((sid, done, total, finished, results)) = taken else {
                // Sem lote novo — verifica se o scan ainda é o atual.
                let still = this
                    .update(cx, |app, _| {
                        app.tree_scan_id == scan && !app.tree_scan_finished
                    })
                    .unwrap_or(false);
                if !still {
                    break;
                }
                continue;
            };
            let cont = this
                .update(cx, |app, cx| {
                    if app.tree_scan_id != sid {
                        return false;
                    }
                    for (key, _ids, res) in results {
                        if key == "__err__" {
                            if let Err(e) = res {
                                app.tree_scan_status =
                                    Some(format!("node power: erro {e}"));
                            }
                            continue;
                        }
                        if app.tree_power_cache.contains_key(&key) {
                            continue;
                        }
                        app.tree_power_cache.insert(
                            key,
                            match res {
                                Ok(deltas) => {
                                    let entries: Vec<ContribEntry> = deltas
                                        .into_iter()
                                        .map(|d| ContribEntry {
                                            stat: d.stat,
                                            base: d.base,
                                            delta: d.delta,
                                            pct: d.pct,
                                        })
                                        .collect();
                                    if entries.is_empty() {
                                        ContribLoad::Empty
                                    } else {
                                        ContribLoad::Ready(entries)
                                    }
                                }
                                Err(e) => {
                                    app.tree_scan_status =
                                        Some(format!("node power: erro {e}"));
                                    ContribLoad::Empty
                                }
                            },
                        );
                    }
                    app.tree_scan_done = done;
                    app.tree_scan_total = total;
                    app.tree_scan_finished = finished;
                    if finished && app.tree_scan_status.is_none() {
                        let any_heat = !app.tree_power_heat_rows().is_empty();
                        if !any_heat && total > 0 {
                            app.tree_scan_status =
                                Some(ui::t("node power: no measurable change").into());
                        }
                    }
                    cx.notify();
                    !finished
                })
                .unwrap_or(false);
            if !cont {
                break;
            }
        })
        .detach();
    }

    /// Valores do heatmap a partir da cache (DPS → EHP/Life → qualquer ≠ 0).
    fn tree_power_heat_rows(&self) -> Vec<(usize, f32)> {
        let mut rows = Vec::new();
        for n in &self.passive_tree.nodes {
            let key = if n.allocated {
                format!("rem:{}", n.pob_id)
            } else {
                format!("add:{}", n.pob_id)
            };
            let Some(ContribLoad::Ready(entries)) = self.tree_power_cache.get(&key) else {
                continue;
            };
            let Some(delta) = core::tree_scan::pick_heat_delta(
                entries.iter().map(|e| (e.stat.as_str(), e.delta)),
            ) else {
                continue;
            };
            // Alocado: positivo = quanto perdes ao tirar (−delta do rem).
            let v = if n.allocated { -delta } else { delta };
            if v != 0.0 {
                rows.push((n.id, v as f32));
            }
        }
        rows
    }

    /// Prefetch ícones de jewels da árvore + `cx.notify` quando a cache disco enche.
    fn prefetch_tree_jewel_icons(&mut self, cx: &mut Context<Self>) {
        let urls = self.passive_tree.pending_jewel_icon_urls();
        if urls.is_empty() {
            return;
        }
        let done = Arc::new(AtomicBool::new(false));
        let d2 = done.clone();
        std::thread::spawn(move || {
            crate::icons::download_all(&urls);
            d2.store(true, Ordering::SeqCst);
        });
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(400))
                .await;
            if done.load(Ordering::SeqCst) {
                let _ = this.update(cx, |_, cx| cx.notify());
                break;
            }
        })
        .detach();
    }

    /// Persiste diffs de alocação via `character_passives` e recalcula.
    fn persist_tree_alloc(
        &mut self,
        added: &[i64],
        removed: &[i64],
        cx: &mut Context<Self>,
    ) {
        if added.is_empty() && removed.is_empty() {
            return;
        }
        let add = added.to_vec();
        let rem = removed.to_vec();
        let game = auth::game();
        self.apply_edit(cx, move |conn, ch| {
            for id in &rem {
                core::build_edit::set_passive(conn, &game, ch, *id, false)?;
            }
            for id in &add {
                core::build_edit::set_passive(conn, &game, ch, *id, true)?;
            }
            Ok(())
        });
    }

    fn prefetch_upgrade_icons(
        items: &[core::account::upgrades::UpgradeItem],
        cx: &mut Context<Self>,
    ) {
        let urls: Vec<String> = items
            .iter()
            .filter_map(|u| u.icon.as_deref())
            .filter_map(crate::icons::resolve)
            .filter(|u| crate::icons::cached(u).is_none())
            .collect();
        if urls.is_empty() {
            return;
        }
        let done = Arc::new(AtomicBool::new(false));
        let d2 = done.clone();
        std::thread::spawn(move || {
            crate::icons::download_all(&urls);
            d2.store(true, Ordering::SeqCst);
        });
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(400))
                .await;
            if done.load(Ordering::SeqCst) {
                let _ = this.update(cx, |_, cx| cx.notify());
                break;
            }
        })
        .detach();
    }

    /// Fetch de várias tabs de gear + score progressivo em background.
    /// Não varre CurrencyStash/maps/… (ver `upgrade_scan_tab_ids`).
    /// Publica resultados por tab/item (N/M tabs) e usa cache no reopen.
    pub(crate) fn start_stash_upgrades(&mut self, tab_ids: Vec<String>, cx: &mut Context<Self>) {
        use stash_screen::UpgradesLoad;

        if auth::game() != "poe1" {
            self.stashes.upgrades = UpgradesLoad::Err(
                ui::t("stash only works in PoE1 for now (GGG API PoE1-only) — switch the game in Settings")
                    .into(),
            );
            cx.notify();
            return;
        }
        let Some(name) = self.active_char_name(cx) else {
            self.stashes.upgrades =
                UpgradesLoad::Err(ui::t("open a build before looking for upgrades").into());
            cx.notify();
            return;
        };
        if tab_ids.is_empty() {
            self.stashes.upgrades =
                UpgradesLoad::Err(ui::t("no gear tabs to scan (only currency/maps?)").into());
            cx.notify();
            return;
        }
        if self.stashes.upgrades.is_running() {
            return;
        }

        let skill_group = self.main_skill_ref().0.or_else(|| {
            if let CalcLoad::Done(r) = &self.calc_load {
                r.skills
                    .iter()
                    .max_by(|a, b| {
                        let head = |s: &core::calc::skills::SkillOut| {
                            for k in ["CombinedDPS", "EffectiveDPS", "DPS"] {
                                if let Some(v) = s.stats.get(k) {
                                    return v.value;
                                }
                            }
                            0.0
                        };
                        head(a).total_cmp(&head(b))
                    })
                    .map(|s| s.group)
            } else {
                None
            }
        });
        let skill_name = skill_group.and_then(|g| {
            if let CalcLoad::Done(r) = &self.calc_load {
                r.skills.iter().find(|s| s.group == g).map(|s| s.name.clone())
            } else {
                None
            }
        });

        self.stashes.upgrades_tab_id = tab_ids.first().cloned();

        let game = auth::game();
        let league = auth::league();
        let scan_key = upgrades_owner_key(&game, &name);
        self.cancel_upgrades_scan();
        self.upgrades_scanned_for = Some(scan_key.clone());
        let cancel = Arc::new(AtomicBool::new(false));
        self.upgrades_cancel = Some(cancel.clone());
        let worker_cancel = cancel.clone();
        let rules = self.settings.upgrade_rules_for(&game, &name);
        let cached = crate::upgrades_panel::load_upgrades_cache(&game, &name, &league);
        let total_tabs = tab_ids.len();
        self.stashes.upgrades = UpgradesLoad::Loading {
            progress: format!("0/{total_tabs} tabs"),
            items: cached.clone().unwrap_or_default(),
        };
        cx.notify();

        #[derive(Clone)]
        struct ScanSnap {
            done_tabs: usize,
            total_tabs: usize,
            scored: usize,
            to_score: usize,
            items: Vec<core::account::upgrades::UpgradeItem>,
            /// Jewels de árvore vistas nas tabs (candidatas no Items).
            jewels: Vec<core::account::jewel_edit::JewelCand>,
            /// Após a 1ª tab pontuada, deixamos de mostrar o cache e passamos aos resultados live.
            live: bool,
            finished: Option<Result<(), String>>,
            last_progress: Instant,
        }

        let slot: Arc<Mutex<ScanSnap>> = Arc::new(Mutex::new(ScanSnap {
            done_tabs: 0,
            total_tabs,
            scored: 0,
            to_score: 0,
            items: cached.clone().unwrap_or_default(),
            jewels: Vec::new(),
            live: false,
            finished: None,
            last_progress: Instant::now(),
        }));
        let worker_slot = slot.clone();
        let cache_name = name.clone();
        let cache_game = game.clone();
        let cache_league = league.clone();

        std::thread::spawn(move || {
            let rt = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(rt) => rt,
                Err(e) => {
                    if let Ok(mut g) = worker_slot.lock() {
                        g.finished = Some(Err(format!("runtime: {e}")));
                    }
                    return;
                }
            };

            let outcome: Result<
                (
                    Vec<core::account::upgrades::UpgradeItem>,
                    Vec<core::account::jewel_edit::JewelCand>,
                ),
                String,
            > = rt.block_on(async {
                    let client = reqwest::Client::builder()
                        .timeout(Duration::from_secs(25))
                        .build()
                        .map_err(|e| format!("http client: {e}"))?;
                    let token = auth::access_token(&client).await?;
                    let league = auth::league();
                    let game = auth::game();
                    eprintln!(
                        "[upgrades] token ok, scanning {} gear tabs",
                        tab_ids.len()
                    );

                    let conn = core::db::open_file(auth::user_db_path())?;
                    let game_db = core::db::open_file(auth::game_db_path())?;

                    let mut live: Vec<core::account::upgrades::UpgradeItem> = Vec::new();
                    let mut jewel_cands: Vec<core::account::jewel_edit::JewelCand> = Vec::new();
                    let mut jewel_seen = std::collections::HashSet::<String>::new();
                    let mut tab_errors: Vec<String> = Vec::new();
                    let total = tab_ids.len();
                    let mut scored_any_tab = false;

                    for (i, tab_id) in tab_ids.iter().enumerate() {
                        if worker_cancel.load(Ordering::Relaxed) {
                            eprintln!("[upgrades] scan cancelado (troca de personagem)");
                            return Err("cancelled".to_string());
                        }
                        // Ritmo dado pelo limitador partilhado (X-Rate-Limit-*)
                        // e tabs recentes vêm da cache do Stashes, sem pedido.
                        let tab = match core::account::stash::get_tab_cached(
                            &client,
                            &token,
                            &game,
                            &league,
                            tab_id,
                            core::account::stash::TAB_CACHE_TTL,
                        )
                        .await
                        {
                            Ok(fetched) => fetched.tab,
                            Err(e) => {
                                eprintln!("[upgrades] tab {}/{} err: {e}", i + 1, total);
                                // Limite esgotado mesmo depois de esperar: parar,
                                // não continuar a pedir (só prolonga o castigo).
                                if core::account::ggg_limit::is_rate_limit_error(&e) {
                                    if let Ok(mut g) = worker_slot.lock() {
                                        if scored_any_tab {
                                            g.items = live.clone();
                                            g.jewels = jewel_cands.clone();
                                            g.live = true;
                                        }
                                        g.done_tabs = i;
                                        g.last_progress = Instant::now();
                                        g.finished = Some(Err(e.clone()));
                                    }
                                    return Err(e);
                                }
                                tab_errors.push(e);
                                if let Ok(mut g) = worker_slot.lock() {
                                    g.done_tabs = i + 1;
                                    g.last_progress = Instant::now();
                                }
                                continue;
                            }
                        };
                        let items = tab.items.unwrap_or_default();
                        eprintln!(
                            "[upgrades] tab {}/{} fetched items={}",
                            i + 1,
                            total,
                            items.len()
                        );
                        for it in &items {
                            if let Some(c) = core::account::jewel_edit::cand_from_stash_item(it) {
                                if jewel_seen.insert(c.id.clone()) {
                                    jewel_cands.push(c);
                                }
                            }
                        }

                        core::account::upgrades::stash_upgrades_into(
                            &conn,
                            &game_db,
                            &game,
                            &name,
                            &items,
                            Some(0),
                            skill_group,
                            skill_name.as_deref(),
                            &rules,
                            &mut live,
                            |scored, to_score, current| {
                                if let Ok(mut g) = worker_slot.lock() {
                                    g.done_tabs = i;
                                    g.total_tabs = total;
                                    g.scored = scored;
                                    g.to_score = to_score;
                                    g.items = current.clone();
                                    g.jewels = jewel_cands.clone();
                                    g.live = true;
                                    g.last_progress = Instant::now();
                                }
                            },
                        );
                        scored_any_tab = true;
                        if let Ok(mut g) = worker_slot.lock() {
                            g.done_tabs = i + 1;
                            g.scored = 0;
                            g.to_score = 0;
                            g.items = live.clone();
                            g.jewels = jewel_cands.clone();
                            g.live = true;
                            g.last_progress = Instant::now();
                        }
                    }

                    if live.is_empty() && !tab_errors.is_empty() && tab_errors.len() == total {
                        return Err(tab_errors.join("; "));
                    }
                    eprintln!(
                        "[upgrades] scan done upgrades={} jewels={} tab_errs={}",
                        live.len(),
                        jewel_cands.len(),
                        tab_errors.len()
                    );
                    Ok((live, jewel_cands))
                });

            if let Ok(mut g) = worker_slot.lock() {
                match outcome {
                    Ok((items, jewels)) => {
                        g.items = items;
                        g.jewels = jewels;
                        g.done_tabs = g.total_tabs;
                        g.live = true;
                        g.last_progress = Instant::now();
                        g.finished = Some(Ok(()));
                    }
                    Err(e) => {
                        g.last_progress = Instant::now();
                        g.finished = Some(Err(e));
                    }
                }
            }

        });

        cx.spawn(async move |this, cx| {
            let stall = Duration::from_secs(90);
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(400))
                    .await;
                let snap = match slot.lock() {
                    Ok(g) => g.clone(),
                    Err(_) => break,
                };
                let waiting = stash_screen::ggg_wait_hint();
                let progress = if let Some(w) = &waiting {
                    format!("{}/{} tabs · {w}", snap.done_tabs, snap.total_tabs)
                } else if snap.to_score > 0 && snap.done_tabs < snap.total_tabs {
                    ui::tf("{}/{} tabs ({}/{} items)", &[&snap.done_tabs, &snap.total_tabs, &snap.scored, &snap.to_score])
                } else {
                    format!("{}/{} tabs", snap.done_tabs, snap.total_tabs)
                };
                // À espera do limite da GGG não é «parado».
                if waiting.is_some() {
                    if let Ok(mut g) = slot.lock() {
                        g.last_progress = Instant::now();
                    }
                }
                let stalled = snap.finished.is_none() && snap.last_progress.elapsed() > stall;
                let stop = this.update(cx, |app, cx| {
                    // Scan doutra personagem (trocou entretanto): não escreve nada.
                    if app.upgrades_scanned_for.as_deref() != Some(scan_key.as_str())
                        || cancel.load(Ordering::Relaxed)
                    {
                        return true;
                    }
                    if !snap.jewels.is_empty() {
                        app.stash_jewel_cands = snap.jewels.clone();
                        app.jewel_selects_fp.clear();
                    }
                    match &snap.finished {
                        Some(Ok(())) => {
                            crate::upgrades_panel::save_upgrades_cache(
                                &cache_game,
                                &cache_name,
                                &cache_league,
                                &snap.items,
                            );
                            Self::prefetch_upgrade_icons(&snap.items, cx);
                            app.stashes.upgrades = UpgradesLoad::Done(snap.items.clone());
                            cx.notify();
                            true
                        }
                        Some(Err(e)) => {
                            if snap.items.is_empty() || !snap.live {
                                app.stashes.upgrades = UpgradesLoad::Err(e.clone());
                            } else {
                                eprintln!("[upgrades] finished with error, keeping {} partial: {e}", snap.items.len());
                                crate::upgrades_panel::save_upgrades_cache(
                                    &cache_game,
                                    &cache_name,
                                    &cache_league,
                                    &snap.items,
                                );
                                Self::prefetch_upgrade_icons(&snap.items, cx);
                                app.stashes.upgrades = UpgradesLoad::Done(snap.items.clone());
                            }
                            cx.notify();
                            true
                        }
                        None if stalled => {
                            let msg = ui::tf("the scan stopped responding after 90s ({}) — try Refresh upgrades", &[&progress]);
                            if snap.items.is_empty() {
                                app.stashes.upgrades = UpgradesLoad::Err(msg);
                            } else {
                                app.stashes.upgrades = UpgradesLoad::Loading {
                                    progress: msg,
                                    items: snap.items.clone(),
                                };
                            }
                            cx.notify();
                            false
                        }
                        None => {
                            app.stashes.upgrades = UpgradesLoad::Loading {
                                progress,
                                items: snap.items.clone(),
                            };
                            cx.notify();
                            false
                        }
                    }
                });
                if stop.unwrap_or(true) {
                    break;
                }
            }
        })
        .detach();
    }

    /// Pára o worker do scan em curso e esquece os resultados (troca de
    /// personagem/jogo). O próximo `ensure_upgrades_scan` recalcula.
    fn cancel_upgrades_scan(&mut self) {
        if let Some(c) = self.upgrades_cancel.take() {
            c.store(true, Ordering::Relaxed);
        }
        self.upgrades_scanned_for = None;
        self.stashes.upgrades = stash_screen::UpgradesLoad::Idle;
    }

    /// Upgrades a mostrar para a personagem activa: só os calculados para ela
    /// (mesmo jogo) e cuja peça substituída ainda está equipada.
    fn upgrades_view(&mut self, active: &Option<String>) -> stash_screen::UpgradesLoad {
        use stash_screen::UpgradesLoad;
        let Some(name) = active.clone() else {
            return UpgradesLoad::Idle;
        };
        let game = self.settings.game.clone();
        let equipped: Vec<String> = self
            .view_items(active)
            .iter()
            .filter(|it| it.container == "equipment")
            .map(|it| it.item_id.clone())
            .collect();
        let ids: Vec<&str> = equipped.iter().map(String::as_str).collect();
        let keep = |v: &[core::account::upgrades::UpgradeItem]| -> Vec<core::account::upgrades::UpgradeItem> {
            v.iter().filter(|u| u.belongs_to(&game, &name, &ids)).cloned().collect()
        };
        match &self.stashes.upgrades {
            UpgradesLoad::Loading { progress, items } => UpgradesLoad::Loading {
                progress: progress.clone(),
                items: keep(items),
            },
            UpgradesLoad::Done(items) => UpgradesLoad::Done(keep(items)),
            other => other.clone(),
        }
    }

    /// Auto-scan (ou refresh forçado) quando há personagem + tabs de stash.
    /// Não dispara em ciclo: só com `Idle`, mudança de personagem, ou `force`.
    pub(crate) fn ensure_upgrades_scan(&mut self, force: bool, cx: &mut Context<Self>) {
        use stash_screen::{TabsLoad, UpgradesLoad};

        if auth::game() != "poe1" {
            if force {
                self.stashes.upgrades = UpgradesLoad::Err(
                    ui::t("stash only works in PoE1 for now (GGG API PoE1-only) — switch the game in Settings")
                        .into(),
                );
                cx.notify();
            }
            return;
        }
        let Some(name) = self.active_char_name(cx) else {
            if force {
                self.stashes.upgrades =
                    UpgradesLoad::Err(ui::t("open a build before looking for upgrades").into());
                cx.notify();
            }
            return;
        };

        match &self.stashes.tabs {
            TabsLoad::BlockedPoE2 => {
                if force || matches!(self.stashes.upgrades, UpgradesLoad::Idle) {
                    self.stashes.upgrades = UpgradesLoad::Err(
                        ui::t("PoE2 stash API still closed — upgrades need tabs (PoE1).").into(),
                    );
                    cx.notify();
                }
            }
            TabsLoad::Idle | TabsLoad::Err(_) => {
                self.stashes.start_tabs_fetch(cx);
            }
            TabsLoad::Loading => {}
            TabsLoad::Done(tabs) => {
                let key = upgrades_owner_key(&auth::game(), &name);
                let char_changed = self.upgrades_scanned_for.as_deref() != Some(key.as_str());
                if !char_changed && self.stashes.upgrades.is_running() {
                    return;
                }
                let need = force || char_changed || matches!(self.stashes.upgrades, UpgradesLoad::Idle);
                if !need {
                    return;
                }
                let ids = crate::upgrades_panel::upgrade_scan_tab_ids(tabs);
                if char_changed {
                    // Resultados/scan doutra personagem: descarta e recalcula.
                    self.cancel_upgrades_scan();
                }
                if ids.is_empty() {
                    self.upgrades_scanned_for = Some(key);
                    self.stashes.upgrades = UpgradesLoad::Done(vec![]);
                    cx.notify();
                    return;
                }
                self.start_stash_upgrades(ids, cx);
            }
        }
    }

    // ── Edição de build — API usada pelos ecrãs Items/Gems/Árvore. ──
    //
    // Modelo (2026-11-25): edita-se a PRÓPRIA personagem importada (as tabelas
    // normalizadas que o `calc` lê). SEM rascunho escondido. Os ecrãs desenham
    // de `core::build_view` (mesmas tabelas) → o edit reflete-se logo no que se
    // vê E no que se calcula. Para não perder tweaks num re-import, o user
    // guarda uma VARIANTE (cópia marcada `keep`) — ver `save_variant`.

    fn close_db_conns(&self) {
        *self.user_db.borrow_mut() = None;
        *self.game_db.borrow_mut() = None;
    }

    fn with_user_db<T>(&self, f: impl FnOnce(&core::rusqlite::Connection) -> T) -> Option<T> {
        let mut g = self.user_db.borrow_mut();
        if g.is_none() {
            *g = crate::perf::time("db.user_conn", || core::db::open_file(auth::user_db_path()).ok());
        }
        g.as_ref().map(f)
    }

    fn with_user_db_mut<T>(
        &self,
        f: impl FnOnce(&mut core::rusqlite::Connection) -> T,
    ) -> Option<T> {
        let mut g = self.user_db.borrow_mut();
        if g.is_none() {
            *g = crate::perf::time("db.user_conn", || core::db::open_file(auth::user_db_path()).ok());
        }
        g.as_mut().map(f)
    }

    fn with_dbs<T>(
        &self,
        f: impl FnOnce(&core::rusqlite::Connection, &core::rusqlite::Connection) -> T,
    ) -> Option<T> {
        let mut u = self.user_db.borrow_mut();
        let mut g = self.game_db.borrow_mut();
        if u.is_none() {
            *u = crate::perf::time("db.user_conn", || core::db::open_file(auth::user_db_path()).ok());
        }
        if g.is_none() {
            *g = crate::perf::time("db.game_conn", || core::db::open_file(auth::game_db_path()).ok());
        }
        match (u.as_ref(), g.as_ref()) {
            (Some(u), Some(g)) => Some(f(u, g)),
            _ => None,
        }
    }

    /// Invalida items/gems/jewels/sets (edit, calc, troca de personagem, import).
    fn invalidate_read_models(&mut self) {
        self.vc_char = None;
        self.vc_items = None;
        self.vc_sets = None;
        self.vc_gem_groups = None;
        self.vc_gem_icons = None;
        self.vc_gem_colors = None;
        self.vc_gem_effects = None;
        self.vc_jewel_rows = None;
    }

    fn sync_view_char(&mut self, active: &Option<String>) {
        if self.vc_char != *active {
            self.invalidate_read_models();
            self.vc_char = active.clone();
        }
    }

    fn view_items(&mut self, active: &Option<String>) -> &[core::build_view::ItemView] {
        self.sync_view_char(active);
        if self.vc_items.is_none() {
            let v = match active {
                Some(name) => self
                    .with_user_db(|conn| items_screen::load_items_from(conn, name))
                    .unwrap_or_default(),
                None => Vec::new(),
            };
            self.vc_items = Some(v);
        }
        // Linhas Bonded que o cálculo não contou ficam inactivas no ecrã,
        // igual ao cálculo (idempotente: corre a cada resultado novo).
        if let (Some(v), CalcLoad::Done(r)) = (self.vc_items.as_mut(), &self.calc_load) {
            core::build_view::mark_inactive_bonded(v, &r.inactive_bonded);
        }
        self.vc_items.as_ref().unwrap()
    }

    fn view_sets(&mut self, active: &Option<String>) -> &[(String, bool)] {
        self.sync_view_char(active);
        if self.vc_sets.is_none() {
            let v = match active {
                Some(name) => self
                    .with_user_db(|conn| items_screen::load_sets_from(conn, name))
                    .unwrap_or_default(),
                None => Vec::new(),
            };
            self.vc_sets = Some(v);
        }
        self.vc_sets.as_ref().unwrap()
    }

    fn view_gem_groups(&mut self, active: &Option<String>) -> &[core::build_view::GemGroup] {
        self.sync_view_char(active);
        if self.vc_gem_groups.is_none() {
            let v = match active {
                Some(name) => self
                    .with_user_db(|conn| gems_screen::load_groups_from(conn, name))
                    .unwrap_or_default(),
                None => Vec::new(),
            };
            self.vc_gem_groups = Some(v);
        }
        self.vc_gem_groups.as_ref().unwrap()
    }

    fn view_gem_icons(&mut self, active: &Option<String>) -> &HashMap<String, String> {
        self.sync_view_char(active);
        if self.vc_gem_icons.is_none() {
            let v = match active {
                Some(name) => self
                    .with_user_db(|conn| gems_screen::load_gem_icons_from(conn, name))
                    .unwrap_or_default(),
                None => HashMap::new(),
            };
            self.vc_gem_icons = Some(v);
        }
        self.vc_gem_icons.as_ref().unwrap()
    }

    fn view_gem_colors(&mut self, active: &Option<String>, groups: &[core::build_view::GemGroup]) -> HashMap<String, i64> {
        self.sync_view_char(active);
        if self.vc_gem_colors.is_none() {
            let geids: Vec<String> = groups
                .iter()
                .flat_map(|g| g.gems.iter())
                .filter_map(|x| x.granted_effect_id.clone())
                .collect();
            let game = auth::game();
            let v = self
                .with_dbs(|_, gdb| core::build_view::gem_colors(gdb, &game, &geids))
                .unwrap_or_default();
            self.vc_gem_colors = Some(v);
        }
        self.vc_gem_colors.clone().unwrap_or_default()
    }

    fn view_gem_effects(
        &mut self,
        active: &Option<String>,
        groups: &[core::build_view::GemGroup],
    ) -> HashMap<String, Vec<(i64, String, bool)>> {
        self.sync_view_char(active);
        if self.vc_gem_effects.is_none() {
            let geids: Vec<String> = groups
                .iter()
                .flat_map(|g| g.gems.iter())
                .filter_map(|x| x.granted_effect_id.clone())
                .collect();
            let game = auth::game();
            let v = match active {
                Some(name) => self
                    .with_dbs(|u, gdb| core::build_view::gem_effect_toggles(u, gdb, &game, name, &geids))
                    .unwrap_or_default(),
                None => HashMap::new(),
            };
            self.vc_gem_effects = Some(v);
        }
        self.vc_gem_effects.clone().unwrap_or_default()
    }

    fn view_jewel_rows(
        &mut self,
        active: &Option<String>,
    ) -> &[core::account::jewel_edit::JewelSocketRow] {
        self.sync_view_char(active);
        if self.vc_jewel_rows.is_none() {
            let game = auth::game();
            let v = match active.as_deref() {
                Some(ch) => self
                    .with_dbs(|uc, gc| {
                        crate::perf::time("items.list_jewel_sockets", || {
                            core::account::jewel_edit::list_jewel_sockets(uc, gc, &game, ch)
                                .unwrap_or_default()
                        })
                    })
                    .unwrap_or_default(),
                None => Vec::new(),
            };
            self.vc_jewel_rows = Some(v);
        }
        self.vc_jewel_rows.as_ref().unwrap()
    }

    fn tree_cache_key(ch: &Option<String>) -> String {
        ch.clone().unwrap_or_else(|| "\0__generic__".to_string())
    }

    fn invalidate_tree_for(&mut self, name: &str) {
        self.tree_cache.remove(name);
        if self.tree_for_char.as_deref() == Some(name) {
            self.tree_for_char = Some("\0__unloaded__".to_string());
            self.tree_loading = false;
            self.tree_load_err = None;
        }
    }

    fn invalidate_tree_all(&mut self) {
        self.tree_cache.clear();
        self.tree_for_char = Some("\0__unloaded__".to_string());
        self.tree_loading = false;
        self.tree_load_err = None;
        self.tree_load_gen = self.tree_load_gen.wrapping_add(1);
        self.passive_tree = passive_tree::PassiveTree::new();
    }

    fn park_current_tree(&mut self) {
        if self.tree_loading {
            return;
        }
        let Some(name) = self.tree_for_char.clone() else {
            return;
        };
        if name == "\0__unloaded__" {
            return;
        }
        let empty = passive_tree::PassiveTree::new();
        let current = std::mem::replace(&mut self.passive_tree, empty);
        self.tree_cache.insert(name, current);
    }

    fn reset_tree_ui_state(&mut self) {
        self.hovered_node = None;
        self.tree_hover_pos = None;
        self.tree_preview = None;
        self.tree_power_cache.clear();
        self.tree_power_base.clear();
        self.tree_power_overrides.clear();
        self.tree_scan_id = 0;
        self.tree_scan_done = 0;
        self.tree_scan_total = 0;
        self.tree_scan_finished = true;
        self.tree_scan_status = None;
        self.tree_pan_last = None;
        self.tree_press_origin = None;
    }

    fn adopt_tree(&mut self, t: passive_tree::PassiveTree, ch: Option<String>, cx: &mut Context<Self>) {
        self.passive_tree = t;
        self.tree_for_char = ch.clone();
        self.tree_loading = false;
        self.tree_load_err = None;
        self.reset_tree_ui_state();
        self.passive_tree.mark_fit_pending();
        self.tree_char_level = ch.as_ref().and_then(|name| {
            let game = auth::game();
            self.with_user_db(|conn| {
                conn.query_row(
                    "SELECT level FROM characters WHERE game = ?1 AND name = ?2",
                    core::rusqlite::params![game.as_str(), name.as_str()],
                    |r| r.get::<_, i64>(0),
                )
                .ok()
                .map(|l| l as u64)
            })
            .flatten()
        });
        self.start_tree_power_scan(cx);
        self.prefetch_tree_jewel_icons(cx);
        // Dev: EXILEPANEL_DEBUG_TREE_HOVER=<pob_node_id> → simula hover + centra.
        self.apply_debug_tree_hover(cx);
    }

    /// Gancho de captura: `EXILEPANEL_DEBUG_TREE_HOVER=<pob_node_id>`.
    fn apply_debug_tree_hover(&mut self, cx: &mut Context<Self>) {
        let Ok(raw) = std::env::var("EXILEPANEL_DEBUG_TREE_HOVER") else {
            return;
        };
        let Ok(pob_id) = raw.trim().parse::<i64>() else {
            eprintln!("[debug] EXILEPANEL_DEBUG_TREE_HOVER inválido: {raw}");
            return;
        };
        // O canvas ainda não pintou (tamanho desconhecido): centrar agora
        // usava o viewport por omissão e o fit da 1ª pintura deslocava a vista
        // — o hover/tooltip caía num nó vizinho. Re-tenta após a pintura.
        let painted = self.passive_tree.painted_viewport();
        if painted.is_none() && self.debug_tree_hover_tries < 20 {
            self.debug_tree_hover_tries += 1;
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                let _ = this.update(cx, |app, cx| app.apply_debug_tree_hover(cx));
            })
            .detach();
            cx.notify();
            return;
        }
        self.passive_tree.apply_fit_if_pending();
        let Some(idx) = self.passive_tree.center_on_pob_id(pob_id) else {
            eprintln!("[debug] nó {pob_id} não encontrado na árvore");
            return;
        };
        self.hovered_node = Some(idx);
        self.debug_tree_hover_lock = Some(idx);
        let (vw, vh) = painted.unwrap_or((800.0, 600.0));
        // Nó fica no centro do canvas; tooltip ao lado (como com o rato).
        self.tree_hover_pos = Some((vw * 0.5 + 14.0, vh * 0.5 + 14.0));
        self.schedule_tree_power_for(idx, cx);
        cx.notify();
    }

    fn start_tree_load(&mut self, ch: Option<String>, cx: &mut Context<Self>) {
        self.tree_load_gen = self.tree_load_gen.wrapping_add(1);
        let gen = self.tree_load_gen;
        self.tree_loading = true;
        self.tree_load_err = None;
        self.tree_for_char = ch.clone();
        let game = auth::game();
        let ch_t = ch.clone();
        crate::perf::log_event(
            "tree_load_start",
            &format!("char={}", ch.as_deref().unwrap_or("-")),
        );
        let slot: Arc<Mutex<Option<Result<passive_tree::PassiveTree, String>>>> =
            Arc::new(Mutex::new(None));
        let worker = slot.clone();
        let t0 = std::time::Instant::now();
        std::thread::spawn(move || {
            let res = crate::perf::time("tree.load_from_core", || {
                passive_tree::PassiveTree::load_from_core(&game, ch_t.as_deref())
            });
            crate::perf::log_event(
                "tree_load_done",
                &format!(
                    "char={} dur_ms={:.1} ok={}",
                    ch_t.as_deref().unwrap_or("-"),
                    t0.elapsed().as_secs_f64() * 1000.0,
                    res.is_ok() as u8
                ),
            );
            if let Ok(mut g) = worker.lock() {
                *g = Some(res);
            }
        });
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(50))
                .await;
            let taken = slot.lock().ok().and_then(|mut g| g.take());
            if let Some(res) = taken {
                let _ = this.update(cx, |app, cx| {
                    if app.tree_load_gen != gen {
                        return;
                    }
                    match res {
                        Ok(t) => app.adopt_tree(t, ch, cx),
                        Err(e) => {
                            app.tree_loading = false;
                            app.tree_load_err = Some(e);
                        }
                    }
                    cx.notify();
                    // 2.º frame: enquadra com o tamanho real pintado do viewport.
                    cx.spawn(async move |this, cx| {
                        cx.background_executor()
                            .timer(Duration::from_millis(16))
                            .await;
                        let _ = this.update(cx, |_, cx| cx.notify());
                    })
                    .detach();
                });
                break;
            }
        })
        .detach();
    }

    fn ensure_tree_loaded(&mut self, ch: Option<String>, cx: &mut Context<Self>) {
        if self.tree_loading && self.tree_for_char == ch {
            return;
        }
        if !self.tree_loading
            && self.tree_for_char == ch
            && self.tree_for_char.as_deref() != Some("\0__unloaded__")
        {
            return;
        }
        if !self.tree_loading {
            self.park_current_tree();
        }
        let key = Self::tree_cache_key(&ch);
        if let Some(t) = self.tree_cache.remove(&key) {
            self.adopt_tree(t, ch, cx);
            // Restore: keep pan/zoom; adopt_tree marked fit_pending — undo that.
            self.passive_tree.clear_fit_pending();
            return;
        }
        self.start_tree_load(ch, cx);
    }

    /// Descarrega para a cache local os ícones (arte) dos items da personagem,
    /// numa thread, e re-renderiza quando acabam. Só faz algo nas personagens da
    /// API (que trazem URLs GGG); as de PoB não têm URL (arte derivada = futuro).
    pub(crate) fn prefetch_icons(&mut self, name: String, cx: &mut Context<Self>) {
        let game = auth::game();
        let user_path = auth::user_db_path();
        let done = Arc::new(AtomicBool::new(false));
        let d2 = done.clone();
        std::thread::spawn(move || {
            let t0 = std::time::Instant::now();
            let urls: Vec<String> = (|| {
                let conn = core::db::open_file(&user_path).ok()?;
                let saved = core::account::character::load_character(&conn, &game, &name)
                    .ok()
                    .flatten()?;
                Some(
                    icons::collect_all(&saved.data)
                        .into_iter()
                        .filter(|u| icons::cached(u).is_none())
                        .collect(),
                )
            })()
            .unwrap_or_default();
            crate::perf::log_event(
                "icons.prefetch_collect",
                &format!(
                    "n={} dur_ms={:.1}",
                    urls.len(),
                    t0.elapsed().as_secs_f64() * 1000.0
                ),
            );
            if !urls.is_empty() {
                icons::download_all(&urls);
            }
            d2.store(true, Ordering::SeqCst);
        });
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(400))
                .await;
            if done.load(Ordering::SeqCst) {
                let _ = this.update(cx, |_, cx| cx.notify());
                break;
            }
        })
        .detach();
    }

    /// Aplica uma edição à personagem ativa e recalcula. `f` recebe a conexão da
    /// DB local e o nome da personagem.
    pub(crate) fn apply_edit<F>(&mut self, cx: &mut Context<Self>, f: F)
    where
        F: FnOnce(&core::rusqlite::Connection, &str) -> Result<(), String>,
    {
        let Some(ch) = self.active_char_name(cx) else {
            return;
        };
        let r = self
            .with_user_db(|conn| f(conn, &ch))
            .unwrap_or_else(|| Err(ui::t("Local DB unavailable").to_string()));
        match r {
            Ok(()) => self.start_calc(ch, cx),
            Err(e) => {
                self.calc_load = CalcLoad::Err(e);
                cx.notify();
            }
        }
    }

    /// Troca/remove a jewel no socket `socket_index` (`item_id` = id da candidata
    /// ou EMPTY_JEWEL_ID/Vazio). Persiste JSON + religa + invalida a árvore.
    pub(crate) fn apply_jewel_edit(
        &mut self,
        socket_index: i64,
        item_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(ch) = self.active_char_name(cx) else {
            return;
        };
        let game = auth::game();
        let extra = self.stash_jewel_cands.clone();
        // game_db imutável + user_db mutável (RefCells distintas).
        {
            let mut gslot = self.game_db.borrow_mut();
            if gslot.is_none() {
                *gslot = core::db::open_file(auth::game_db_path()).ok();
            }
        }
        let r = self
            .with_user_db_mut(|user| {
                let gslot = self.game_db.borrow();
                let game_db = gslot
                    .as_ref()
                    .ok_or_else(|| ui::t("Game DB unavailable").to_string())?;
                core::account::jewel_edit::set_tree_jewel_by_id(
                    user,
                    game_db,
                    &game,
                    &ch,
                    socket_index,
                    item_id.as_deref(),
                    &extra,
                )
            })
            .unwrap_or_else(|| Err(ui::t("Local DB unavailable").to_string()));
        match r {
            Ok(()) => {
                self.invalidate_tree_for(&ch);
                self.jewel_selects_fp.clear();
                self.start_calc(ch, cx);
            }
            Err(e) => {
                self.calc_load = CalcLoad::Err(e);
                cx.notify();
            }
        }
    }

    /// Adicionar um item ao POOL (Disponíveis) colando o texto do jogo. Lê o
    /// clipboard, parseia (parser do price-check) e insere via build_edit como
    /// item 'pool' (não entra no calc) com item_id "user:…" (apagável). Os stats
    /// do item só contribuem quando o importer texto→template existir — até lá o
    /// item mostra-se e é gerível, mas não soma DPS.
    pub(crate) fn add_item_from_clipboard(&mut self, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) else {
            self.calc_load = CalcLoad::Err(ui::t("Clipboard empty — copy the item in game first.").into());
            cx.notify();
            return;
        };
        let game = auth::game();
        let parsed = match core::price_check::parser::parse_item_text(&text, &game) {
            Ok(p) => p,
            Err(e) => {
                self.calc_load = CalcLoad::Err(ui::tf("Doesn't look like a game item: {}", &[&ui::i18n::tr(&e.to_string())]));
                cx.notify();
                return;
            }
        };
        self.apply_edit(cx, move |conn, ch| {
            core::build_edit::add_pool_item(conn, &game, ch, &parsed).map(|_| ())
        });
    }

    /// Item sets da personagem ativa: (nome, ativo). Vazio se não houver build.
    pub(crate) fn item_sets(&mut self, cx: &mut Context<Self>) -> Vec<(String, bool)> {
        let Some(ch) = self.active_char_name(cx) else {
            return Vec::new();
        };
        self.with_user_db(|c| core::build_edit::list_sets(c, &auth::game(), &ch).ok())
            .flatten()
            .unwrap_or_default()
    }

    /// Duplica o item set atual (passa a editar-se a cópia; o anterior congela).
    pub(crate) fn duplicate_item_set(&mut self, cx: &mut Context<Self>) {
        let Some(ch) = self.active_char_name(cx) else {
            return;
        };
        match self.with_user_db(|conn| core::build_edit::duplicate_set(conn, &auth::game(), &ch)) {
            Some(Ok(_)) => self.start_calc(ch, cx),
            Some(Err(e)) => {
                self.calc_load = CalcLoad::Err(e);
                cx.notify();
            }
            None => {}
        }
    }

    /// Troca para outro item set.
    pub(crate) fn switch_item_set(&mut self, target: String, cx: &mut Context<Self>) {
        let Some(ch) = self.active_char_name(cx) else {
            return;
        };
        match self.with_user_db(|conn| {
            core::build_edit::switch_set(conn, &auth::game(), &ch, &target)
        }) {
            Some(Ok(())) => {
                self.selected_item = None;
                self.start_calc(ch, cx);
            }
            Some(Err(e)) => {
                self.calc_load = CalcLoad::Err(e);
                cx.notify();
            }
            None => {}
        }
    }

    fn render_calculator(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let th = &self.theme;
        match &self.calc_load {
            CalcLoad::Idle => div().p_3().child("…").into_any_element(),
            CalcLoad::Err(e) => div()
                .p_3()
                .text_color(th.bad)
                .font_family(FONT)
                .child(ui::i18n::tr(e))
                .into_any_element(),
            CalcLoad::Calculating(name) => div()
                .flex()
                .items_center()
                .justify_center()
                .size_full()
                .child(spinner(th, Some(&ui::tf("Calculating {}…", &[&name]))))
                .into_any_element(),
            CalcLoad::Pick(list) => {
                let mut col = div().flex().flex_col().gap_1().p_3().child(
                    div()
                        .text_color(th.c_rare)
                        .font_family(FONT)
                        .text_size(px(15.0))
                        .pb_1()
                        .child(ui::t("Calculator — pick a character")),
                );
                for c in list {
                    let name = c.name.clone();
                    col = col.child(
                        div()
                            .id(SharedString::from(format!("calc-{name}")))
                            .flex()
                            .justify_between()
                            .items_center()
                            .px_2()
                            .py_1p5()
                            .border_b_1()
                            .border_color(th.line_0)
                            .cursor_pointer()
                            .hover(|s| s.bg(th.surface_hover))
                            .on_click(cx.listener(move |app, _, _, cx| {
                                app.start_calc(name.clone(), cx);
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .text_color(th.fg_0)
                                    .font_family(FONT)
                                    .child(c.name.clone()),
                            )
                            .child(
                                div()
                                    .text_color(th.ramp_3)
                                    .font_family(FONT)
                                    .text_size(px(11.0))
                                    .child(ui::tf("Lv {} {}", &[&c.level, &c.class])),
                            ),
                    );
                }
                col.into_any_element()
            }
            CalcLoad::Done(r) => {
                let mut col = div().flex().flex_col().gap_1().p_3();
                col = col.child(
                    div()
                        .flex()
                        .items_baseline()
                        .gap_2()
                        .pb_1()
                        .child(
                            div()
                                .text_color(th.c_rare)
                                .font_family(FONT)
                                .text_size(px(16.0))
                                .child(r.character.clone()),
                        )
                        .child(
                            div()
                                .text_color(th.ramp_2)
                                .font_family(FONT)
                                .text_size(px(12.0))
                                .child(ui::tf("Lv {} {}{}", &[&r.level, &r.class, &(r.ascendancy
                                        .as_ref()
                                        .map(|a| format!(" / {a}"))
                                        .unwrap_or_default())])),
                        ),
                );
                // Stats-chave (as que existirem no mapa).
                let keys = [
                    "Life",
                    "EnergyShield",
                    "Mana",
                    "Ward",
                    "Armour",
                    "Evasion",
                    "TotalEHP",
                    "FireResist",
                    "ColdResist",
                    "LightningResist",
                    "ChaosResist",
                    "CombinedDPS",
                    "TotalDPS",
                    "EffectiveDPS",
                    "AverageDamage",
                ];
                for k in keys {
                    if let Some(st) = r.stats.get(k) {
                        col =
                            col.child(stat_row(th, false, k, fmt_num(st.value), None, None, None));
                    }
                }
                // Skills calculadas.
                col = col.child(
                    div()
                        .pt_2()
                        .text_color(th.ramp_2)
                        .font_family(FONT)
                        .text_size(px(12.0))
                        .child(format!("Skills ({})", r.skills.len())),
                );
                for sk in &r.skills {
                    col = col.child(
                        div()
                            .flex()
                            .justify_between()
                            .px_2()
                            .py_1()
                            .border_b_1()
                            .border_color(th.line_0)
                            .child(
                                div()
                                    .text_color(th.fg_0)
                                    .font_family(FONT)
                                    .child(sk.name.clone()),
                            )
                            .child(
                                div()
                                    .text_color(th.ramp_3)
                                    .font_family(FONT)
                                    .text_size(px(11.0))
                                    .child(ui::tf("Lv {} · {}", &[&sk.level, &sk.kind])),
                            ),
                    );
                }
                col.into_any_element()
            }
        }
    }

    /// Overview = resumo pob-redux da personagem ATIVA (ofensa/defesa/resists),
    /// a partir do mesmo cálculo (`calc_load`) que o Calculator usa.
    fn render_overview(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let active = self.active_char_name(cx);
        let items = if matches!(self.calc_load, CalcLoad::Done(_)) {
            self.view_items(&active).to_vec()
        } else {
            Vec::new()
        };
        let upgrades_view = self.upgrades_view(&active);
        let th = &self.theme;
        match &self.calc_load {
            CalcLoad::Done(r) => {
                let charm_slots = items_screen::charm_slots_spec(r);
                let gear =
                    items_screen::doll(
                    th,
                    &self.settings.game,
                    &items,
                    &None,
                    &upgrades_view,
                    charm_slots.as_ref(),
                    cx,
                );
                let main_group = Self::main_group_for(&self.settings, r);
                let skills_card = overview_skills_card(th, r, main_group, cx);
                // Os números só piscam com mudanças na mesma personagem.
                ui::flash_scope(&format!(
                    "{}:{}",
                    self.settings.game,
                    active.as_deref().unwrap_or("")
                ));
                overview_screen::render(th, r, main_group, gear, skills_card)
            }
            CalcLoad::Calculating(name) => div()
                .flex()
                .items_center()
                .justify_center()
                .size_full()
                .child(spinner(th, Some(&ui::tf("Calculating {}…", &[&name]))))
                .into_any_element(),
            CalcLoad::Err(e) => div()
                .p_3()
                .text_color(th.bad)
                .font_family(FONT)
                .child(ui::i18n::tr(e))
                .into_any_element(),
            _ => div()
                .flex()
                .flex_col()
                .gap_2()
                .p_3()
                .child(
                    div()
                        .text_color(th.c_rare)
                        .font_family(FONT)
                        .text_size(px(16.0))
                        .child(ui::t("Overview")),
                )
                .child(
                    div()
                        .text_color(th.ramp_3)
                        .font_family(FONT)
                        .text_size(px(12.0))
                        .child(ui::t("Open a build in the Builds tab.")),
                )
                .into_any_element(),
        }
    }

    /// Grupo da skill principal p/ o resultado `r`: a escolha gravada desta
    /// personagem (settings.main_skills) se ainda existir, senão a de maior dano.
    fn main_group_for(settings: &AppSettings, r: &CalcResult) -> Option<i64> {
        let pref = settings
            .main_skill_for(&r.game, &r.character)
            .map(|p| (p.group, p.name.as_str()));
        overview_screen::resolve_main_pref(r, pref)
    }

    /// `SkillRef` da skill principal (para delta/power/upgrades). Sem cálculo
    /// ou sem skills → `(None, None, None)` (o core cai em `top_skill`).
    pub(crate) fn main_skill_ref(&self) -> gamedata::SkillRef {
        let CalcLoad::Done(r) = &self.calc_load else {
            return (None, None, None);
        };
        let g = Self::main_group_for(&self.settings, r);
        overview_screen::main_skill_ref(r, g)
            .map_or((None, None, None), |(g, n, p)| (Some(g), Some(n), p))
    }

    /// Marca a skill principal (clique no Overview): grava por personagem em
    /// settings.json e invalida as caches de delta que dependem dela.
    fn set_main_skill(&mut self, group: i64, name: String, cx: &mut Context<Self>) {
        let CalcLoad::Done(r) = &self.calc_load else {
            return;
        };
        let (game, character) = (r.game.clone(), r.character.clone());
        let pref = core::settings::MainSkillPref { group, name };
        if self.settings.main_skill_for(&game, &character) == Some(&pref) {
            return;
        }
        self.settings.set_main_skill(&game, &character, pref);
        self.save_settings();
        self.contrib_cache.clear();
        self.tree_power_cache.clear();
        self.invalidate_select_preview();
        self.sync_price_main_skill(cx);
        cx.notify();
    }

    /// Passa a skill principal ao PriceCheck (delta global do price-check).
    fn sync_price_main_skill(&mut self, cx: &mut Context<Self>) {
        let skill = self.main_skill_ref();
        self.price.update(cx, |pc, _| pc.main_skill = skill);
    }

    /// Regras de upgrade da personagem activa (preset/margem) → grava e re-scan.
    pub(crate) fn set_upgrade_rules(
        &mut self,
        rules: core::account::upgrades::UpgradeRules,
        cx: &mut Context<Self>,
    ) {
        let Some(name) = self.active_char_name(cx) else {
            return;
        };
        let game = self.settings.game.clone();
        if self.settings.upgrade_rules_for(&game, &name) == rules {
            return;
        }
        self.settings.set_upgrade_rules(&game, &name, rules);
        self.save_settings();
        self.ensure_upgrades_scan(true, cx);
        cx.notify();
    }

    fn save_settings(&self) {
        let _ = core::settings::save_to_path(auth::settings_path(), &self.settings);
    }

    /// Liga activa → `league` + campo por-jogo + disco.
    fn apply_league(&mut self, league: String) {
        self.settings.league = league;
        if self.settings.game == "poe1" {
            self.settings.league_poe1 = self.settings.league.clone();
        } else {
            self.settings.league_poe2 = self.settings.league.clone();
        }
        self.save_settings();
    }

    fn language_select_options() -> Vec<SelectOption> {
        ui::i18n::LANGUAGES
            .iter()
            .map(|(code, name)| SelectOption::new(*code, *name))
            .collect()
    }

    /// Cria o Select de idioma uma vez; nas entradas seguintes só actualiza
    /// tema e selecção (set_selected com o mesmo id não fecha o menu).
    fn sync_language_select(&mut self, cx: &mut Context<Self>) {
        // "pt" (versões antigas) → "pt-PT".
        let lang = ui::i18n::normalize(&self.settings.language).to_string();
        if let Some(sel) = self.language_select.clone() {
            sel.update(cx, |s, cx| {
                s.set_selected(lang, cx);
            });
            return;
        }
        let opts = Self::language_select_options();
        let sel = Select::new(cx);
        sel.update(cx, |s, cx| {
            s.set_placeholder(ui::t("Language…"));
            s.set_options(opts, cx);
            s.set_selected(lang, cx);
        });
        cx.subscribe(&sel, |app, _sel, ev, cx| {
            let SelectEvent::Changed(id) = ev else {
                return;
            };
            let lang = id.trim().to_string();
            if lang.is_empty() || app.settings.language == lang {
                return;
            }
            app.settings.language = lang;
            // Global: o render seguinte (todas as janelas) já sai nesta língua.
            ui::i18n::set_language(&app.settings.language);
            app.save_settings();
            cx.refresh_windows();
        })
        .detach();
        self.language_select = Some(sel);
    }

    fn leagues_cache_for(&self, game: &str) -> Option<&Vec<League>> {
        if game == "poe1" {
            self.leagues_cache_poe1.as_ref()
        } else {
            self.leagues_cache_poe2.as_ref()
        }
    }

    /// Ligas ativas do jogo actual: lista da GGG + ligas das personagens da
    /// conta ainda não expiradas (é por aí que entram as SSF de PoE2).
    fn active_leagues(&self) -> Vec<League> {
        let mut list = self
            .leagues_cache_for(&self.settings.game)
            .cloned()
            .unwrap_or_default();
        if let CharLoad::Done(chars) = &self.char_load {
            merge_character_leagues(
                &mut list,
                chars
                    .iter()
                    .filter_map(|c| c.league.as_deref().map(|l| (l, c.expired))),
            );
        }
        list
    }

    /// Opções do Select p/ o jogo actual (só ligas ativas: uma liga gravada
    /// que já terminou não aparece — o ecrã avisa à parte).
    fn league_select_options(&self) -> Vec<SelectOption> {
        self.active_leagues()
            .into_iter()
            .map(|l| SelectOption::new(l.id.clone(), l.id))
            .collect()
    }

    /// A liga gravada não está entre as ativas (terminou ou não existe).
    fn league_inactive(&self) -> bool {
        let cur = &self.settings.league;
        !cur.is_empty() && !self.active_leagues().iter().any(|l| &l.id == cur)
    }

    /// Sem liga gravada (instalação nova): adota a primeira da lista da GGG
    /// (a liga temporária em curso, se houver).
    fn adopt_first_league(&mut self, cx: &mut Context<Self>) {
        if !self.settings.league.is_empty() {
            return;
        }
        let Some(first) = self.active_leagues().into_iter().next() else {
            return;
        };
        if let Some(inp) = self.league_input.clone() {
            let t = first.id.clone();
            inp.update(cx, |f, cx| f.set_text(t, cx));
        }
        self.apply_league(first.id);
    }

    /// Cria / actualiza o Select com opções + selecção actuais.
    fn sync_league_select(&mut self, cx: &mut Context<Self>) {
        let opts = self.league_select_options();
        let league = self.settings.league.clone();
        if let Some(sel) = self.league_select.clone() {
            sel.update(cx, |s, cx| {
                s.set_options(opts, cx);
                s.set_selected(league, cx);
            });
        } else {
            let sel = Select::new(cx);
            sel.update(cx, |s, cx| {
                s.set_placeholder(ui::t("Choose league…"));
                s.set_options(opts, cx);
                s.set_selected(league, cx);
            });
            cx.subscribe(&sel, |app, _sel, ev, cx| {
                let SelectEvent::Changed(id) = ev else {
                    return;
                };
                {
                    let league = id.trim().to_string();
                    if let Some(inp) = app.league_input.clone() {
                        let t = league.clone();
                        inp.update(cx, |f, cx| f.set_text(t, cx));
                    }
                    app.apply_league(league);
                    cx.notify();
                }
            })
            .detach();
            self.league_select = Some(sel);
        }
    }

    /// Fetch em background das ligas do jogo actual (com cache).
    fn ensure_leagues_loaded(&mut self, cx: &mut Context<Self>) {
        let game = self.settings.game.clone();
        if let Some(cached) = self.leagues_cache_for(&game) {
            // Já Ready → não re-sincronizar (senão fecha o menu a cada frame).
            if matches!(self.leagues_load, LeaguesLoad::Ready) {
                return;
            }
            if cached.is_empty() {
                self.leagues_load = LeaguesLoad::Err(ui::t("League list empty").into());
            } else {
                self.leagues_load = LeaguesLoad::Ready;
                self.adopt_first_league(cx);
                self.sync_league_select(cx);
            }
            return;
        }
        if matches!(
            self.leagues_load,
            LeaguesLoad::Loading | LeaguesLoad::Err(_)
        ) {
            return;
        }
        self.leagues_load = LeaguesLoad::Loading;
        let slot: Arc<Mutex<Option<Result<Vec<League>, String>>>> =
            Arc::new(Mutex::new(None));
        let worker_slot = slot.clone();
        let game_worker = game.clone();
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
                fetch_leagues(&client, &game_worker).await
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
            if let Some(res) = taken {
                let _ = this.update(cx, |app, cx| {
                    // Só actualiza UI se ainda estamos no jogo deste fetch.
                    let still_here = app.settings.game == game;
                    match res {
                        Ok(list) if !list.is_empty() => {
                            if game == "poe1" {
                                app.leagues_cache_poe1 = Some(list);
                            } else {
                                app.leagues_cache_poe2 = Some(list);
                            }
                            if still_here {
                                app.leagues_load = LeaguesLoad::Ready;
                                app.adopt_first_league(cx);
                                app.sync_league_select(cx);
                            }
                        }
                        Ok(_) => {
                            if still_here {
                                app.leagues_load =
                                    LeaguesLoad::Err(ui::t("League list empty").into());
                            }
                        }
                        Err(e) => {
                            if still_here {
                                app.leagues_load = LeaguesLoad::Err(e);
                            }
                        }
                    }
                    cx.notify();
                });
                break;
            }
        })
        .detach();
    }

    fn render_settings(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let th = &self.theme;

        // Linha só-leitura.
        let ro_row = |k: &str, v: String| {
            div()
                .flex()
                .justify_between()
                .items_center()
                .px_2()
                .py_1p5()
                .border_b_1()
                .border_color(th.line_0)
                .child(
                    div()
                        .text_color(th.ramp_2)
                        .font_family(FONT)
                        .child(k.to_string()),
                )
                .child(div().text_color(th.ramp_3).font_family(FONT).child(v))
        };

        // Linha clicável (toggle) — grava settings.json ao mudar.
        let toggle_row =
            |id: &str, k: &str, v: String, cx: &mut Context<Self>, f: fn(&mut ExileApp)| {
                div()
                    .id(SharedString::from(id.to_string()))
                    .flex()
                    .justify_between()
                    .items_center()
                    .px_2()
                    .py_1p5()
                    .border_b_1()
                    .border_color(th.line_0)
                    .cursor_pointer()
                    .hover(|s| s.bg(th.surface_hover))
                    .on_click(cx.listener(move |app, _, _, cx| {
                        f(app);
                        app.save_settings();
                        cx.notify();
                    }))
                    .child(
                        div()
                            .text_color(th.ramp_2)
                            .font_family(FONT)
                            .child(k.to_string()),
                    )
                    .child(
                        div()
                            .text_color(th.focus)
                            .font_family(FONT)
                            .child(format!("{v}  ⟳")),
                    )
            };

        div()
            .flex()
            .flex_col()
            .gap_1()
            .p_3()
            .w(px(440.0))
            .child(
                div()
                    .text_color(th.c_rare)
                    .font_family(FONT)
                    .text_size(px(15.0))
                    .pb_1()
                    .child(ui::t("Settings")),
            )
            .child({
                let mut row = div().flex().flex_col().gap_1().pb_2().child(
                    div()
                        .text_color(th.ramp_2)
                        .font_family(FONT)
                        .text_size(px(12.0))
                        .child(ui::t("Theme (colours) — changes the whole app live")),
                );
                let mut chips = div().flex().gap_2().flex_wrap();
                for (name, _) in Theme::presets() {
                    let selected = name == self.theme_name;
                    let nm = name.to_string();
                    chips = chips.child(
                        div()
                            .id(SharedString::from(format!("theme-{name}")))
                            .px_2()
                            .py_1()
                            .rounded_sm()
                            .border_1()
                            .border_color(if selected { th.focus } else { th.line_1 })
                            .bg(if selected { th.bg_2 } else { th.bg_0 })
                            .text_color(if selected { th.fg_0 } else { th.ramp_2 })
                            .font_family(FONT)
                            .text_size(px(12.0))
                            .cursor_pointer()
                            .hover(|s| s.bg(th.surface_hover).text_color(th.fg_0))
                            .on_click(cx.listener(move |app, _, _, cx| {
                                app.theme_name = nm.clone();
                                app.theme = Theme::by_name(&nm);
                                auth::save_theme_name(&nm);
                                // Price-check (também na janela overlay) e o
                                // tema global que os Select/inputs/popovers
                                // leem em cada render.
                                let t = app.theme.clone();
                                app.price.update(cx, |pc, cx| {
                                    pc.theme = t.clone();
                                    cx.notify();
                                });
                                Theme::install(t, cx);
                                cx.notify();
                            }))
                            .child(ui::t(match name {
                                // O nome é a chave guardada nas settings; só se traduz ao mostrar.
                                "Escuro" => "Dark",
                                "Meia-noite" => "Midnight",
                                "Âmbar" => "Amber",
                                "Contraste" => "Contrast",
                                n => n,
                            })),
                    );
                }
                row = row.child(chips);
                row
            })
            .child({
                // Toggle Jogo: switch_game + sync TextEdit/Select + lista desse jogo.
                let game_label = self.settings.game.clone();
                div()
                    .id(SharedString::from("set-game"))
                    .flex()
                    .justify_between()
                    .items_center()
                    .px_2()
                    .py_1p5()
                    .border_b_1()
                    .border_color(th.line_0)
                    .cursor_pointer()
                    .hover(|s| s.bg(th.surface_hover))
                    .on_click(cx.listener(move |app, _, _, cx| {
                        let next = if app.settings.game == "poe1" {
                            "poe2"
                        } else {
                            "poe1"
                        };
                        app.settings.switch_game(next);
                        let league = app.settings.league.clone();
                        if let Some(inp) = app.league_input.clone() {
                            inp.update(cx, |f, cx| f.set_text(league, cx));
                        }
                        // Reset load p/ o novo jogo (usa cache se já houver).
                        app.leagues_load = LeaguesLoad::Idle;
                        app.save_settings();
                        app.ensure_leagues_loaded(cx);
                        // Builds, lista da conta, stashes, price-check… do novo jogo.
                        app.reset_game_state(cx);
                    }))
                    .child(
                        div()
                            .text_color(th.ramp_2)
                            .font_family(FONT)
                            .child(ui::t("Game")),
                    )
                    .child(
                        div()
                            .text_color(th.focus)
                            .font_family(FONT)
                            .child(format!("{game_label}  ⟳")),
                    )
            })
            .child(toggle_row(
                "set-pc",
                "Price-check",
                if self.settings.price_check_enabled { "ligado" } else { "desligado" }.into(),
                cx,
                |app| app.settings.price_check_enabled = !app.settings.price_check_enabled,
            ))
            .child({
                let lang_control: AnyElement = match &self.language_select {
                    Some(sel) => sel.clone().into_any_element(),
                    None => div()
                        .text_color(th.ramp_3)
                        .font_family(FONT)
                        .child(self.settings.language.clone())
                        .into_any_element(),
                };
                div()
                    .flex()
                    .justify_between()
                    .items_center()
                    .px_2()
                    .py_1p5()
                    .border_b_1()
                    .border_color(th.line_0)
                    .child(
                        div()
                            .text_color(th.ramp_2)
                            .font_family(FONT)
                            .child(ui::t("Language")),
                    )
                    .child(div().w(px(240.0)).child(lang_control))
            })
            .child({
                let league_control: AnyElement = match &self.leagues_load {
                    LeaguesLoad::Loading | LeaguesLoad::Idle => {
                        spinner(th, Some(ui::t("Loading leagues…"))).into_any_element()
                    }
                    LeaguesLoad::Ready => match &self.league_select {
                        Some(sel) => sel.clone().into_any_element(),
                        None => div()
                            .text_color(th.ramp_3)
                            .font_family(FONT)
                            .child(self.settings.league.clone())
                            .into_any_element(),
                    },
                    LeaguesLoad::Err(_) => match &self.league_input {
                        Some(inp) => inp.clone().into_any_element(),
                        None => div()
                            .text_color(th.ramp_3)
                            .font_family(FONT)
                            .child(self.settings.league.clone())
                            .into_any_element(),
                    },
                };
                let mut col = div()
                    .flex()
                    .flex_col()
                    .border_b_1()
                    .border_color(th.line_0)
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .items_center()
                            .px_2()
                            .py_1p5()
                            .child(
                                div()
                                    .text_color(th.ramp_2)
                                    .font_family(FONT)
                                    .child(ui::t("League")),
                            )
                            .child(div().w(px(240.0)).child(league_control)),
                    );
                if matches!(self.leagues_load, LeaguesLoad::Ready) && self.league_inactive() {
                    col = col.child(
                        div()
                            .px_2()
                            .pb_1()
                            .text_color(th.warn)
                            .font_family(FONT)
                            .text_size(px(11.0))
                            .child(ui::tf(
                                "“{}” is no longer an active league. Choose one from the list.",
                                &[&self.settings.league],
                            )),
                    );
                }
                if let LeaguesLoad::Err(msg) = &self.leagues_load {
                    col = col.child(
                        div()
                            .px_2()
                            .pb_1()
                            .text_color(th.warn)
                            .font_family(FONT)
                            .text_size(px(11.0))
                            .child(ui::tf("Dropdown unavailable ({}). Type the league by hand.", &[&ui::i18n::tr(&msg.to_string())])),
                    );
                }
                col
            })
            .child(ro_row(ui::t("Hotkey"), self.settings.hotkey.clone()))
            .child(
                div()
                    .pt_2()
                    .text_color(th.ramp_3)
                    .font_family(FONT)
                    .text_size(px(11.0))
                    .child(ui::t("Click Game/Price-check to toggle (saved immediately). Language and league: dropdown (league: text fallback if the fetch fails). Hotkey: read-only.")),
            )
    }

    /// Seletor de versões da árvore (as da game DB, ex. «1.0 (pre-release)» /
    /// «0_5») + a pré-visualização do planner (rodas das ascendências 1.0).
    fn tree_version_selector(&self, cx: &mut Context<Self>) -> AnyElement {
        let th = &self.theme;
        let alt = self.tree_alt_on;
        let current = self.passive_tree.version.clone();
        let mut group = ui::preview_tree::segment_group(th);
        for v in &self.passive_tree.versions {
            let label: SharedString = v.display.clone().unwrap_or_else(|| v.version.clone()).into();
            let version = v.version.clone();
            let on = !alt && v.version == current;
            group = group.child(
                ui::preview_tree::segment_pill(th, SharedString::from(format!("tree-ver-{}", v.version)), label, on)
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(move |this, _ev: &gpui::MouseDownEvent, _w, cx| {
                            cx.stop_propagation();
                            this.tree_press_origin = None;
                            this.tree_pan_last = None;
                            this.tree_alt_on = false;
                            this.select_tree_version(version.clone(), cx);
                        }),
                    ),
            );
        }
        group
            .child(
                ui::preview_tree::segment_pill(th, "tree-ver-planner", ui::t("1.0 planner preview"), alt)
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(|this, _ev: &gpui::MouseDownEvent, _w, cx| {
                            cx.stop_propagation();
                            this.tree_press_origin = None;
                            this.tree_pan_last = None;
                            this.tree_alt_on = true;
                            this.hovered_node = None;
                            this.tree_hover_pos = None;
                            this.tree_preview = None;
                            cx.notify();
                        }),
                    ),
            )
            .into_any_element()
    }

    /// Troca a versão da árvore usada (ecrã, ligação e cálculo). Fica nas
    /// settings; a personagem ativa volta a ligar-se no cálculo seguinte.
    fn select_tree_version(&mut self, version: String, cx: &mut Context<Self>) {
        let game = auth::game();
        if self.passive_tree.version == version && !self.tree_loading {
            cx.notify();
            return;
        }
        self.settings.tree_versions.insert(game.clone(), version.clone());
        let _ = core::settings::save_to_path(auth::settings_path(), &self.settings);
        core::gamedata::set_tree_version_choice(&game, Some(&version));
        self.invalidate_tree_all();
        if let Some(ch) = self.active_char_name(cx) {
            self.start_calc(ch, cx);
        }
        cx.notify();
    }

    /// Carrega a pré-visualização 1.0 numa thread (descodifica as imagens).
    fn start_alt_tree_load(&mut self, cx: &mut Context<Self>) {
        if self.alt_tree_loading || self.alt_tree.is_some() {
            return;
        }
        self.alt_tree_loading = true;
        self.alt_tree_err = None;
        let slot: Arc<Mutex<Option<Result<alt_tree::AltTree, String>>>> = Arc::new(Mutex::new(None));
        let worker = slot.clone();
        std::thread::spawn(move || {
            let res = alt_tree::AltTree::load();
            if let Ok(mut g) = worker.lock() {
                *g = Some(res);
            }
        });
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(50)).await;
            let taken = slot.lock().ok().and_then(|mut g| g.take());
            if let Some(res) = taken {
                let _ = this.update(cx, |app, cx| {
                    app.alt_tree_loading = false;
                    match res {
                        Ok(t) => app.alt_tree = Some(t),
                        Err(e) => app.alt_tree_err = Some(e),
                    }
                    cx.notify();
                });
                break;
            }
        })
        .detach();
    }

    fn alt_layer_mut(&mut self) -> Option<&mut alt_tree::AltLayer> {
        let v = self.alt_tree_view;
        self.alt_tree.as_mut().and_then(|t| t.layers.get_mut(v))
    }

    fn render_alt_hover(&self) -> Option<AnyElement> {
        let idx = self.alt_hover?;
        let (lx, ly) = self.alt_hover_pos?;
        let layer = self.alt_tree.as_ref()?.layers.get(self.alt_tree_view)?;
        let n = layer.nodes.get(idx)?;
        let card = ui::preview_tree::PreviewNodeCard {
            name: n.name.as_deref(),
            stats: &n.stats,
            choices: &n.choices,
            kind_label: if n.jewel_socket {
                format!(
                    "{} · {}",
                    alt_tree::look_label(n.look),
                    ui::t("jewel socket in the current tree at this spot, with the same links (the 1.0 art does not show sockets apart)")
                )
            } else if n.from_current {
                format!(
                    "{} · {}",
                    alt_tree::look_label(n.look),
                    ui::t("same as the current tree (identical cluster)")
                )
            } else {
                alt_tree::look_label(n.look)
            },
            allocated: layer.allocated.contains(&idx),
            number: (self.alt_tree_view == 0 && idx < layer.graph_len).then_some(idx),
        };
        Some(
            ui::preview_tree::preview_node_card(&self.theme, &card)
                .absolute()
                .left(px(lx))
                .top(px(ly))
                .into_any_element(),
        )
    }

    /// Ecrã Árvore em modo pré-visualização 1.0: árvore principal ou uma
    /// ascendência. Alocação só em memória (sem `persist_tree_alloc`, sem scan
    /// de node power, sem cálculo).
    fn render_alt_tree(&mut self, cx: &mut Context<Self>) -> AnyElement {
        if self.alt_tree.is_none() && !self.alt_tree_loading && self.alt_tree_err.is_none() {
            self.start_alt_tree_load(cx);
        }
        let th = self.theme.clone();
        let selector = self.tree_version_selector(cx);
        let body: AnyElement = if self.alt_tree_loading {
            div()
                .flex()
                .size_full()
                .items_center()
                .justify_center()
                .child(spinner(&th, Some(ui::t("Loading the tree…"))))
                .into_any_element()
        } else if let Some(err) = &self.alt_tree_err {
            div()
                .p_3()
                .pt(px(48.0))
                .text_color(th.bad)
                .font_family(FONT)
                .child(err.clone())
                .into_any_element()
        } else if let Some(layer) = self.alt_layer_mut() {
            layer.apply_fit_if_pending((1400.0, 900.0));
            if layer.fit_pending() {
                // Só no gancho de dev: repetir quando o canvas tiver tamanho real.
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(Duration::from_millis(50)).await;
                    let _ = this.update(cx, |_, cx| cx.notify());
                })
                .detach();
            }
            let layer = &self.alt_tree.as_ref().unwrap().layers[self.alt_tree_view];
            layer
                .render(&th, self.alt_hover, &self.alt_path_preview)
                .into_any_element()
        } else {
            div().into_any_element()
        };

        // Sub-seletor: árvore principal / ascendências.
        let mut views = ui::preview_tree::segment_group(&th);
        let mut points = String::new();
        let mut unplaced: Option<AnyElement> = None;
        let mut counts: Option<String> = None;
        if let Some(t) = &self.alt_tree {
            for (i, l) in t.layers.iter().enumerate() {
                let label: SharedString = if i == 0 {
                    ui::t("Main tree").into()
                } else {
                    l.title.clone().into()
                };
                views = views.child(
                    ui::preview_tree::segment_pill(
                        &th,
                        SharedString::from(format!("alt-view-{}", l.id)),
                        label,
                        i == self.alt_tree_view,
                    )
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(move |this, _ev: &gpui::MouseDownEvent, _w, cx| {
                            cx.stop_propagation();
                            this.tree_press_origin = None;
                            this.tree_pan_last = None;
                            this.alt_tree_view = i;
                            this.alt_hover = None;
                            this.alt_hover_pos = None;
                            this.alt_path_preview.clear();
                            cx.notify();
                        }),
                    ),
                );
            }
            if let Some(l) = t.layers.get(self.alt_tree_view) {
                points = ui::tf("Points: {} (plan only)", &[&l.points_used()]);
                if self.alt_tree_view == 0 {
                    let same = l.nodes.iter().filter(|n| n.from_current && !n.jewel_socket).count();
                    let jewels = l.nodes.iter().filter(|n| n.jewel_socket).count();
                    counts = Some(format!(
                        "{} · {}",
                        ui::tf(
                            "{} nodes · {} connections (names not revealed)",
                            &[&l.graph_len, &t.edge_total],
                        ),
                        ui::tf(
                            "{} named from identical clusters of the current tree (blue ring)",
                            &[&same],
                        )
                    ));
                    if jewels > 0 {
                        counts = counts.map(|c| {
                            format!(
                                "{c} · {}",
                                ui::tf("{} jewel sockets (green diamond)", &[&jewels])
                            )
                        });
                    }
                }
                let groups: Vec<(&str, Vec<ui::preview_tree::UnplacedEntry>)> = l
                    .unplaced
                    .iter()
                    .map(|(g, ns)| {
                        (
                            g.as_str(),
                            ns.iter()
                                .map(|n| ui::preview_tree::UnplacedEntry {
                                    name: &n.name,
                                    stats: &n.stats,
                                })
                                .collect(),
                        )
                    })
                    .collect();
                if !groups.is_empty() {
                    unplaced = Some(
                        div()
                            .absolute()
                            .top(px(48.0))
                            .right(px(8.0))
                            .bottom(px(8.0))
                            .w(px(290.0))
                            .on_scroll_wheel(|_ev, _w, cx| cx.stop_propagation())
                            .on_mouse_down(gpui::MouseButton::Left, |_ev, _w, cx| {
                                cx.stop_propagation()
                            })
                            .on_mouse_up(gpui::MouseButton::Left, |_ev, _w, cx| {
                                cx.stop_propagation()
                            })
                            .child(
                                div()
                                    .id("alt-unplaced")
                                    .size_full()
                                    .overflow_y_scroll()
                                    .child(ui::preview_tree::unplaced_list(&th, &groups)),
                            )
                            .into_any_element(),
                    );
                }
            }
        }
        let hover = self.render_alt_hover();

        div()
            .id("alt-tree-viewport")
            .relative()
            .size_full()
            .overflow_hidden()
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, ev: &gpui::MouseDownEvent, _w, cx| {
                    this.tree_press_origin = Some(ev.position);
                    this.tree_pan_last = Some(ev.position);
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(|this, ev: &gpui::MouseMoveEvent, _w, cx| {
                let (sx, sy) = (f32::from(ev.position.x), f32::from(ev.position.y));
                if let Some(last) = this.tree_pan_last {
                    let dx = f32::from(ev.position.x - last.x);
                    let dy = f32::from(ev.position.y - last.y);
                    this.tree_pan_last = Some(ev.position);
                    if let Some(origin) = this.tree_press_origin {
                        if f32::from(ev.position.x - origin.x).abs() > 4.0
                            || f32::from(ev.position.y - origin.y).abs() > 4.0
                        {
                            this.tree_press_origin = None;
                        }
                    }
                    if let Some(l) = this.alt_layer_mut() {
                        l.pan.0 += dx;
                        l.pan.1 += dy;
                    }
                    cx.notify();
                    return;
                }
                let Some(l) = this.alt_tree.as_ref().and_then(|t| t.layers.get(this.alt_tree_view)) else {
                    return;
                };
                let hit = l.hit_test_screen(sx, sy);
                let (ox, oy) = l.canvas_origin();
                let local = (sx - ox + 14.0, sy - oy + 14.0);
                let mut dirty = false;
                if hit != this.alt_hover {
                    this.alt_path_preview = hit.map(|i| l.path_to(i)).unwrap_or_default();
                    this.alt_hover = hit;
                    dirty = true;
                }
                if hit.is_some() {
                    let moved = this
                        .alt_hover_pos
                        .map(|(px_, py_)| (local.0 - px_).abs() > 8.0 || (local.1 - py_).abs() > 8.0)
                        .unwrap_or(true);
                    if moved {
                        this.alt_hover_pos = Some(local);
                        dirty = true;
                    }
                } else if this.alt_hover_pos.take().is_some() {
                    dirty = true;
                }
                if dirty {
                    cx.notify();
                }
            }))
            .on_mouse_up(
                gpui::MouseButton::Left,
                cx.listener(|this, ev: &gpui::MouseUpEvent, _w, cx| {
                    this.tree_pan_last = None;
                    if this.tree_press_origin.take().is_some() {
                        let (sx, sy) = (f32::from(ev.position.x), f32::from(ev.position.y));
                        if let Some(l) = this.alt_layer_mut() {
                            if let Some(idx) = l.hit_test_screen(sx, sy) {
                                // Só em memória: nada de persist_tree_alloc / scan.
                                l.click(idx);
                                let preview = l.path_to(idx);
                                this.alt_path_preview = preview;
                                this.alt_hover = Some(idx);
                            }
                        }
                    }
                    cx.notify();
                }),
            )
            .on_scroll_wheel(cx.listener(|this, ev: &gpui::ScrollWheelEvent, _w, cx| {
                let dy = match ev.delta {
                    gpui::ScrollDelta::Pixels(p) => f32::from(p.y),
                    gpui::ScrollDelta::Lines(p) => p.y,
                };
                if dy != 0.0 {
                    let factor = if dy > 0.0 { 1.1 } else { 0.9 };
                    let (sx, sy) = (f32::from(ev.position.x), f32::from(ev.position.y));
                    if let Some(l) = this.alt_layer_mut() {
                        l.zoom_at_screen(sx, sy, factor);
                    }
                    this.alt_hover_pos = None;
                    cx.notify();
                }
            }))
            .child(body)
            .children(unplaced)
            .children(hover)
            .child(
                div()
                    .absolute()
                    .top(px(8.0))
                    .left(px(8.0))
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .gap_2()
                    .items_center()
                    .font_family(FONT)
                    .child(selector)
                    .child(views)
                    .child(div().text_sm().text_color(th.fg_0).child(points))
                    .child(
                        div()
                            .id("alt-tree-reset")
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .bg(th.bg_2)
                            .text_sm()
                            .text_color(th.fg_0)
                            .cursor_pointer()
                            .hover(|s| s.bg(th.bg_3))
                            .child(ui::t("Reset"))
                            .on_mouse_down(
                                gpui::MouseButton::Left,
                                cx.listener(|this, _ev: &gpui::MouseDownEvent, _w, cx| {
                                    cx.stop_propagation();
                                    this.tree_press_origin = None;
                                    this.tree_pan_last = None;
                                    if let Some(l) = this.alt_layer_mut() {
                                        l.reset();
                                    }
                                    this.alt_path_preview.clear();
                                    cx.notify();
                                }),
                            ),
                    ),
            )
            .child(
                div()
                    .absolute()
                    .left(px(8.0))
                    .bottom(px(6.0))
                    .flex()
                    .flex_col()
                    .text_xs()
                    .font_family(FONT)
                    .text_color(th.ramp_2)
                    .children(counts)
                    .children((self.alt_tree_view == 0).then(|| {
                        ui::t("Node numbers appear when zoomed in enough to read them; hover a node to see its number.")
                    }))
                    .child(ui::t(
                        "1.0 preview: positions from the planner; unnamed nodes are not revealed yet. Not saved, not used in calculations.",
                    )),
            )
            .into_any_element()
    }

    fn render_tree_hover(&self) -> Option<impl IntoElement> {
        let idx = self.hovered_node?;
        let (lx, ly) = self.tree_hover_pos?;
        let n = self.passive_tree.nodes.get(idx)?;
        let th = &self.theme;

        // --- jewels --- hover de socket com jewel encaixada (estilo ItemTip)
        if n.node_type == passive_tree::NodeType::Jewel {
            if let Some(sj) = &n.socket_jewel {
                if !sj.empty {
                    let rarity_col = ui::jewel_tip::jewel_rarity_color(th, &sj.rarity);
                    let mut panel = div()
                        .absolute()
                        .left(px(lx))
                        .top(px(ly))
                        .w(px(280.0))
                        .max_h(px(420.0))
                        .overflow_hidden()
                        .p_3()
                        .bg(th.surface_elevated)
                        .border_1()
                        .border_color(th.border_strong)
                        .rounded_md()
                        .child(
                            div()
                                .text_color(rarity_col)
                                .font_family(FONT)
                                .text_size(px(14.0))
                                .child(sj.name.clone()),
                        )
                        .child(
                            div()
                                .mt_1()
                                .text_color(th.ramp_3)
                                .font_family(FONT)
                                .text_size(px(11.0))
                                .child(sj.base_type.clone()),
                        );
                    if let Some(r) = sj.radius {
                        panel = panel.child(
                            div()
                                .mt_1()
                                .text_color(th.ramp_2)
                                .font_family(FONT)
                                .text_size(px(10.0))
                                .child(ui::tf("Radius: {}", &[&format!("{:.0}", r)])),
                        );
                    }
                    for m in sj.mods.iter().take(14) {
                        panel = panel.child(
                            div()
                                .mt_1()
                                .text_color(th.fg_0)
                                .font_family(FONT)
                                .text_size(px(11.0))
                                .child(core::game_text::plain(m)),
                        );
                    }
                    return Some(panel);
                }
                // Socket vazio
                return Some(
                    div()
                        .absolute()
                        .left(px(lx))
                        .top(px(ly))
                        .w(px(220.0))
                        .p_3()
                        .bg(th.surface_elevated)
                        .border_1()
                        .border_color(th.border_strong)
                        .rounded_md()
                        .child(
                            div()
                                .text_color(th.c_currency)
                                .font_family(FONT)
                                .text_size(px(13.0))
                                .child(ui::t("Jewel Socket (empty)")),
                        )
                        .child(
                            div()
                                .mt_1()
                                .text_color(th.ramp_3)
                                .font_family(FONT)
                                .text_size(px(10.0))
                                .child(format!("id {}", n.pob_id)),
                        ),
                );
            }
        }

        // --- jewels --- nó conquistado (Timeless)
        if let Some(c) = &n.conquered {
            let allocated = n.allocated;
            let mut panel = div()
                .absolute()
                .left(px(lx))
                .top(px(ly))
                .w(px(320.0))
                .max_h(px(460.0))
                .overflow_hidden()
                .p_3()
                .bg(th.surface_elevated)
                .border_1()
                .border_color(th.border_strong)
                .rounded_md()
                .child(
                    div()
                        .text_color(th.c_unique)
                        .font_family(FONT)
                        .text_size(px(14.0))
                        .child(n.name.clone()),
                )
                .child(
                    div()
                        .mt_1()
                        .text_color(th.ramp_2)
                        .font_family(FONT)
                        .text_size(px(10.0))
                        .child(if c.conqueror.is_empty() {
                            // Só mods de raio «Transformed…» (sem Timeless).
                            ui::tf("Transformed by {}", &[&c.by_jewel])
                        } else {
                            ui::tf("Conquered by {} ({}, seed {})", &[&c.by_jewel, &c.conqueror, &c.seed])
                        }),
                );
            if c.pending_notable {
                panel = panel.child(
                    div()
                        .mt_1()
                        .text_color(th.c_magic)
                        .font_family(FONT)
                        .text_size(px(11.0))
                        .child(ui::t("Notable depends on the seed (check in game). Possible pool:")),
                );
                for name in c.pool_names.iter().take(12) {
                    panel = panel.child(
                        div()
                            .mt_0p5()
                            .text_color(th.fg_0)
                            .font_family(FONT)
                            .text_size(px(10.0))
                            .child(format!("• {name}")),
                    );
                }
                panel = panel.child(
                    div()
                        .mt_2()
                        .text_color(th.ramp_3)
                        .font_family(FONT)
                        .text_size(px(11.0))
                        .child(ui::t("Delta: — (depends on the seed)")),
                );
            } else {
                for s in n.stats.iter().take(12) {
                    panel = panel.child(
                        div()
                            .mt_1()
                            .text_color(th.fg_0)
                            .font_family(FONT)
                            .text_size(px(11.0))
                            .child(s.clone()),
                    );
                }
                // Delta com stats convertidas (mesmo caminho que nós normais).
                if let Some((pob_ids, _, is_add)) = self.passive_tree.hover_path(idx) {
                    let single_key = if is_add {
                        Self::tree_power_key(true, &[n.pob_id])
                    } else {
                        Self::tree_power_key(false, &[n.pob_id])
                    };
                    let single_state = self.tree_power_state(&single_key);
                    let count = pob_ids.len();
                    let path_state = if count > 1 {
                        let path_key = if is_add {
                            Self::tree_power_key(true, &pob_ids)
                        } else {
                            Self::tree_power_key(false, &pob_ids)
                        };
                        self.tree_power_state(&path_key)
                    } else {
                        ContribState::None
                    };
                    panel = panel.child(tree_delta_inset(
                        th,
                        allocated,
                        count,
                        single_state,
                        path_state,
                    ));
                }
            }
            return Some(panel);
        }

        let allocated = n.allocated;
        let shown_name = match &n.data {
            Some(d) if n.name.is_empty() => ui::tf("Placeholder {}", &[&d.temp_key]),
            _ => n.name.clone(),
        };
        let title = if allocated {
            ui::tf("{}  ·  allocated", &[&shown_name])
        } else {
            shown_name
        };
        let (pob_ids, _, is_add) = self.passive_tree.hover_path(idx)?;
        let count = pob_ids.len();
        let single_key = if is_add {
            Self::tree_power_key(true, &[n.pob_id])
        } else {
            Self::tree_power_key(false, &[n.pob_id])
        };
        let path_key = if count > 1 {
            Some(if is_add {
                Self::tree_power_key(true, &pob_ids)
            } else {
                Self::tree_power_key(false, &pob_ids)
            })
        } else {
            None
        };
        let single_state = self.tree_power_state(&single_key);
        let path_state = path_key
            .as_ref()
            .map(|k| self.tree_power_state(k))
            .unwrap_or(ContribState::None);
        let head_delta = match &path_state {
            ContribState::Ready(e) if !e.is_empty() => {
                let prefer = ["CombinedDPS", "EffectiveDPS", "DPS", "AverageDamage"];
                let e = prefer
                    .iter()
                    .find_map(|s| e.iter().find(|x| x.stat == *s))
                    .unwrap_or(&e[0]);
                Some((e.stat.clone(), e.delta))
            }
            _ => None,
        };

        let mut panel = div()
            .absolute()
            .left(px(lx))
            .top(px(ly))
            .w(px(300.0))
            .max_h(px(560.0))
            .overflow_hidden()
            .p_3()
            .bg(th.surface_elevated)
            .border_1()
            .border_color(th.border_strong)
            .rounded_md()
            .child(
                div()
                    .text_color(th.c_rare)
                    .font_family(FONT)
                    .text_size(px(14.0))
                    .child(title),
            )
            .child(
                div()
                    .mt_1()
                    .text_color(th.ramp_3)
                    .font_family(FONT)
                    .text_size(px(10.0))
                    .child(match &n.data {
                        // Id temporário: mostra a chave, nunca o número (não é um id do jogo).
                        Some(d) => format!("{} · {}", n.raw_type, d.temp_key),
                        None => format!("{} · id {}", n.raw_type, n.pob_id),
                    }),
            );
        if let Some(d) = &n.data {
            let label = tree_data_label(d);
            panel = panel.child(
                div()
                    .mt_1()
                    .text_color(if d.is_placeholder() { th.warn } else { th.c_magic })
                    .font_family(FONT)
                    .text_size(px(11.0))
                    .child(label),
            );
        }
        if self.passive_tree.leap_nodes.contains(&n.pob_id) {
            let leap_lbl = self
                .passive_tree
                .leap_rings
                .iter()
                .find(|r| r.from_nothing)
                .map(|_| "From Nothing")
                .unwrap_or("jewel leap");
            panel = panel.child(
                div()
                    .mt_1()
                    .text_color(th.c_unique)
                    .font_family(FONT)
                    .text_size(px(11.0))
                    .child(ui::tf("Can be allocated without a connection ({})", &[&leap_lbl])),
            );
        }
        if let Some(cj) = &n.cluster_of {
            panel = panel.child(
                div()
                    .mt_1()
                    .text_color(th.c_magic)
                    .font_family(FONT)
                    .text_size(px(11.0))
                    .child(ui::tf("Cluster: {}", &[&cj])),
            );
        }
        for s in n.stats.iter().take(10) {
            panel = panel.child(
                div()
                    .mt_1()
                    .text_color(th.fg_0)
                    .font_family(FONT)
                    .text_size(px(11.0))
                    .child(s.clone()),
            );
        }
        panel = panel.child(tree_delta_inset(
            th,
            allocated,
            count,
            single_state,
            path_state,
        ));
        if count > 1 {
            panel = panel.child(path_summary_line(
                th,
                allocated,
                count,
                head_delta,
            ));
        } else {
            let note = if allocated {
                ui::t("On click: removes only this node (1 point).")
            } else {
                ui::t("On click: allocates only this node (1 point).")
            };
            panel = panel.child(
                div()
                    .mt_1()
                    .text_color(th.ramp_3)
                    .font_family(FONT)
                    .text_size(px(10.0))
                    .child(note),
            );
        }
        Some(panel)
    }

    /// Painel da árvore feita à mão (PoE2 1.0 antes dos dados oficiais): nós
    /// alocados da personagem que esta versão não tem (não contam no cálculo)
    /// e nós conhecidos sem posição. `None` se não houver nenhum.
    fn render_tree_data_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = &self.passive_tree;
        if t.unmapped.is_empty() && t.known_unplaced.is_empty() {
            return None;
        }
        let th = &self.theme;
        let open = self.tree_data_open;
        let version = t.version_display.clone().unwrap_or_else(|| t.version.clone());
        let summary = ui::tf(
            "{}: {} allocated not on this tree · {} known without position",
            &[&version, &t.unmapped.len(), &t.known_unplaced.len()],
        );
        let header = format!("{} {summary}", if open { "▾" } else { "▸" });
        let mut panel = div()
            .absolute()
            .top(px(48.0))
            .right(px(8.0))
            .w(px(310.0))
            .bg(th.surface_card)
            .border_1()
            .border_color(th.border_subtle)
            .rounded_md()
            .font_family(FONT)
            .on_scroll_wheel(|_ev, _w, cx| cx.stop_propagation())
            .on_mouse_up(gpui::MouseButton::Left, |_ev, _w, cx| cx.stop_propagation())
            .child(
                div()
                    .id("tree-data-toggle")
                    .px_2()
                    .py_1p5()
                    .cursor_pointer()
                    .hover(|s| s.bg(th.surface_hover))
                    .text_color(if t.unmapped.is_empty() { th.c_rare } else { th.warn })
                    .text_size(px(12.0))
                    .child(header)
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(|this, _ev: &gpui::MouseDownEvent, _w, cx| {
                            cx.stop_propagation();
                            this.tree_press_origin = None;
                            this.tree_pan_last = None;
                            this.tree_data_open = !this.tree_data_open;
                            cx.notify();
                        }),
                    ),
            );
        if !open {
            return Some(panel.into_any_element());
        }
        let mut body = div().flex().flex_col().px_2().pb_2();
        if !t.unmapped.is_empty() {
            body = body
                .child(
                    div()
                        .text_color(th.warn)
                        .text_size(px(11.0))
                        .child(ui::tf("Allocated passives not on this tree ({})", &[&t.unmapped.len()])),
                )
                .child(
                    div()
                        .mt_0p5()
                        .text_color(th.ramp_3)
                        .text_size(px(10.0))
                        .child(ui::t("Their node has no match on this tree yet: not shown and not counted in the calculation.")),
                );
            for u in &t.unmapped {
                let name = if u.name.is_empty() { ui::tf("Node {}", &[&u.id]) } else { u.name.clone() };
                body = body.child(div().mt_0p5().pl_2().text_color(th.fg_0).text_size(px(11.0)).child(name));
            }
        }
        if !t.known_unplaced.is_empty() {
            let mut groups: Vec<(&str, Vec<ui::preview_tree::UnplacedEntry>)> = Vec::new();
            for u in &t.known_unplaced {
                let title = match u.source.as_str() {
                    "official_keystone" => "Keystones with official 1.0 text",
                    "preview_marker" => "Revealed, not a node of the planner graph",
                    _ => "Revealed before release",
                };
                let entry = ui::preview_tree::UnplacedEntry { name: &u.name, stats: &u.stats };
                match groups.iter_mut().find(|(g, _)| *g == title) {
                    Some((_, v)) => v.push(entry),
                    None => groups.push((title, vec![entry])),
                }
            }
            body = body.child(div().mt_2().child(ui::preview_tree::unplaced_list(th, &groups)));
        }
        panel = panel.child(div().id("tree-data-body").max_h(px(420.0)).overflow_y_scroll().child(body));
        Some(panel.into_any_element())
    }

    /// Painel colapsável: soma das stats dos nós alocados + mods das jewels.
    fn render_tree_stats_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let th = &self.theme;
        let open = self.tree_stats_open;
        let summary = self.passive_tree.stats_summary.clone();
        let n = summary.len();
        let header = if open {
            ui::tf("▾ Stats summary ({})", &[&n])
        } else {
            ui::tf("▸ Stats summary ({})", &[&n])
        };
        let mut panel = div()
            .absolute()
            .bottom(px(8.0))
            .right(px(8.0))
            .w(px(300.0))
            .max_h(px(360.0))
            .bg(th.surface_card)
            .border_1()
            .border_color(th.border_subtle)
            .rounded_md()
            .child(
                div()
                    .id("tree-stats-toggle")
                    .px_2()
                    .py_1p5()
                    .cursor_pointer()
                    .hover(|s| s.bg(th.surface_hover))
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(|this, _ev: &gpui::MouseDownEvent, _w, cx| {
                            this.tree_press_origin = None;
                            this.tree_pan_last = None;
                            this.tree_stats_open = !this.tree_stats_open;
                            cx.notify();
                        }),
                    )
                    .child(
                        div()
                            .text_color(th.c_rare)
                            .font_family(FONT)
                            .text_size(px(12.0))
                            .child(header),
                    ),
            );
        if open {
            let mut body = div()
                .px_2()
                .pb_2()
                .max_h(px(320.0))
                .overflow_hidden();
            if summary.is_empty() {
                body = body.child(
                    div()
                        .text_color(th.ramp_3)
                        .font_family(FONT)
                        .text_size(px(11.0))
                        .child(ui::t("No stats (open a character with a tree).")),
                );
            } else {
                for line in summary.iter().take(40) {
                    body = body.child(
                        div()
                            .mt_0p5()
                            .text_color(th.fg_0)
                            .font_family(FONT)
                            .text_size(px(10.0))
                            .child(line.clone()),
                    );
                }
                if n > 40 {
                    body = body.child(
                        div()
                            .mt_1()
                            .text_color(th.ramp_3)
                            .font_family(FONT)
                            .text_size(px(10.0))
                            .child(ui::tf("… and {} more", &[&(n - 40)])),
                    );
                }
            }
            panel = panel.child(body);
        }
        panel
    }

    fn render_placeholder(&self, label: &str) -> impl IntoElement {
        let th = &self.theme;
        div()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .size_full()
            .gap_2()
            .child(
                div()
                    .text_color(th.c_rare)
                    .font_family(FONT)
                    .text_size(px(18.0))
                    .child(label.to_string()),
            )
            .child(
                div()
                    .text_color(th.ramp_3)
                    .font_family(FONT)
                    .text_size(px(12.0))
                    .child(ui::t("Screen not migrated yet (see GPUI_SCREEN_MAP.md)")),
            )
    }

    fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let th = &self.theme;
        let mut sidebar = div()
            .flex()
            .flex_col()
            .gap_1()
            .w(px(180.0))
            .bg(th.surface_panel)
            .border_r_1()
            .border_color(th.line_1)
            .p_2()
            .child(
                div()
                    .px_2()
                    .py_2()
                    .mb_2()
                    .border_b_1()
                    .border_color(th.line_2)
                    .text_color(th.c_rare)
                    .font_family(FONT)
                    .text_size(px(14.0))
                    .child("EXILEPANEL"),
            );

        let active = self.active_tab;
        let nav_item = |icon: &str, label: &'static str, cx: &mut Context<Self>| {
            let idx = nav_index(label);
            let is_active = idx == active;
            let bg_color = if is_active { th.surface_card_header } else { th.surface_panel };
            let border_color = if is_active { th.focus } else { th.line_0 };
            let text_color = if is_active { th.fg_0 } else { th.ramp_2 };
            div()
                .id(SharedString::from(format!("nav-{idx}")))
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
                .hover(|s| s.bg(th.surface_hover).text_color(th.fg_0))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.active_tab = idx;
                    cx.notify();
                }))
                .child(div().w(px(16.0)).child(icon.to_string()))
                .child(div().child(nav_label(label)))
        };

        // Todos menos Settings (fica colado em baixo).
        for (icon, label) in NAV_ITEMS.iter().filter(|(_, l)| *l != "Settings") {
            sidebar = sidebar.child(nav_item(icon, label, cx));
        }
        // Empurra Settings para o fundo.
        sidebar = sidebar.child(div().flex_1());
        if let Some((icon, label)) = NAV_ITEMS.iter().find(|(_, l)| *l == "Settings") {
            sidebar = sidebar.child(nav_item(icon, label, cx));
        }
        sidebar
    }
}

impl Render for ExileApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Lazy-load por ecrã (por NOME, independente da ordem da sidebar).
        let cur = NAV_ITEMS.get(self.active_tab).map(|x| x.1).unwrap_or("");
        let ready = match cur {
            "Overview" | "Items" | "Gems" | "Config" => matches!(self.calc_load, CalcLoad::Done(_)),
            "Stashes" => matches!(self.stashes.tabs, stash_screen::TabsLoad::Done(_)),
            "Árvore" => !self.tree_loading
                && self
                    .tree_for_char
                    .as_ref()
                    .is_some_and(|c| c != "\0__unloaded__"),
            _ => true,
        };
        let _frame = crate::perf::begin_frame(cur, ready);
        if cur == "Stashes" {
            self.stashes.on_enter(cx);
        }
        if cur == "Calculator" && matches!(self.calc_load, CalcLoad::Idle) {
            self.load_calc_picklist();
        }
        // Overview/Items/Gems operam sobre a personagem ativa; se nada calculado
        // ainda, calcula a ativa (ou a mais recente) ao entrar no Overview.
        if (cur == "Overview" || cur == "Items" || cur == "Gems" || cur == "Config")
            && matches!(self.calc_load, CalcLoad::Idle)
        {
            if let Some(name) = self.active_char_name(cx) {
                self.start_calc(name, cx);
            }
        }
        // Caixa de pesquisa das builds: cria à 1ª vez que se abre a tab.
        if cur == "Builds" && self.builds_filter_input.is_none() {
            let input = TextEdit::new(cx);
            input.update(cx, |f, _| {
                f.set_placeholder(ui::t("Search build (name or class)…"));
            });
            cx.subscribe(&input, |app, _inp, ev, cx| {
                let s = match ev {
                    TextEditEvent::Changed(s) | TextEditEvent::Committed(s) => s,
                };
                app.builds_filter = s.clone();
                cx.notify();
            })
            .detach();
            self.builds_filter_input = Some(input);
        }
        // Settings: TextEdit fallback da liga + fetch do dropdown.
        if cur == "Settings" {
            if self.league_input.is_none() {
                let league = self.settings.league.clone();
                let input = TextEdit::new(cx);
                input.update(cx, |f, cx| {
                    f.set_placeholder(ui::t("League name"));
                    f.set_text(league, cx);
                });
                cx.subscribe(&input, |app, _inp, ev, cx| {
                    let s = match ev {
                        TextEditEvent::Changed(s) | TextEditEvent::Committed(s) => s,
                    };
                    app.apply_league(s.trim().to_string());
                    if let Some(sel) = app.league_select.clone() {
                        let league = app.settings.league.clone();
                        sel.update(cx, |s, cx| s.set_selected(league, cx));
                    }
                    cx.notify();
                })
                .detach();
                self.league_input = Some(input);
            }
            self.ensure_leagues_loaded(cx);
            self.sync_language_select(cx);
        }
        // Caixa de pesquisa da lista de personagens da conta (quando carregada).
        if cur == "Builds"
            && self.api_list_open
            && matches!(self.char_load, CharLoad::Done(_))
            && self.api_filter_input.is_none()
        {
            let input = TextEdit::new(cx);
            input.update(cx, |f, _| {
                f.set_placeholder(ui::t("Search character…"));
            });
            cx.subscribe(&input, |app, _inp, ev, cx| {
                let s = match ev {
                    TextEditEvent::Changed(s) | TextEditEvent::Committed(s) => s,
                };
                app.api_filter = s.clone();
                cx.notify();
            })
            .detach();
            self.api_filter_input = Some(input);
        }
        let sidebar = self.render_sidebar(cx);
        let content = match cur {
            "Builds" => self.render_builds(cx).into_any_element(),
            "Overview" => self.render_overview(cx).into_any_element(),
"Items" => {
                    // Auto-scan upgrades (tabs Idle→fetch; Done→multi-tab). Sem loop por frame.
                    self.ensure_upgrades_scan(false, cx);
                    let active = self.active_char_name(cx);
                    let items_for_sync = self.view_items(&active).to_vec();
                    items_screen::sync_slot_selects(self, &items_for_sync, cx);
                    let jewel_rows = self.view_jewel_rows(&active).to_vec();
                    let mut jewel_cands: Vec<core::account::jewel_edit::JewelCand> = jewel_rows
                        .iter()
                        .filter_map(|r| r.jewel.clone())
                        .collect();
                    jewel_cands.extend(self.stash_jewel_cands.iter().cloned());
                    items_screen::sync_jewel_selects(self, &jewel_rows, &jewel_cands, cx);
                    self.apply_select_preview_debug(cx);
                    let selected = self.selected_item.clone();
                    let subtab = self.items_subtab;
                    // Snapshot da contribuição do item seleccionado: os ecrãs
                    // não podem ler o ExileApp durante o seu próprio render.
                    let sel_contrib = selected
                        .as_ref()
                        .and_then(|id| self.contrib_state(&format!("item:{id}")));
                    let upgrades_view = self.upgrades_view(&active);
                    let upgrade_rules = active
                        .as_deref()
                        .map(|n| self.settings.upgrade_rules_for(&self.settings.game, n))
                        .unwrap_or_default();
                    let extras = self.items_extras(selected.as_deref(), cx);
                    // Charm slots do cálculo da personagem ativa (se já houver).
                    let charm_slots = match &self.calc_load {
                        CalcLoad::Done(r) if active.as_deref() == Some(r.character.as_str()) => {
                            items_screen::charm_slots_spec(r)
                        }
                        _ => None,
                    };
                    items_screen::render(
                        &self.theme,
                        &self.settings.game,
                        active,
                        selected,
                        subtab,
                        &self.slot_selects,
                        &self.jewel_selects,
                        &jewel_rows,
                        sel_contrib,
                        &upgrades_view,
                        &self.stashes.tabs,
                        &upgrade_rules,
                        &items_for_sync,
                        &extras,
                        charm_slots.as_ref(),
                        cx,
                    )
                    .into_any_element()
                }

            "Config" => {
                config_screen::sync_config_inputs(self, cx);
                config_screen::render(&self.theme, &self.calc_load, self.config_show_all, &self.config_inputs, cx)
                    .into_any_element()
            }
            "Gems" => {
                let active = self.active_char_name(cx);
                self.ensure_skills_snapshot(active.as_deref());
                let groups = self.view_gem_groups(&active).to_vec();
                let selected = self.selected_skill;
                let cand = self.support_cand.clone();
                gems_screen::sync_support_swap_selects(self, &groups, selected, &cand, cx);
                self.apply_select_preview_debug(cx);
                let has_snap = self
                    .imported_skills
                    .as_ref()
                    .is_some_and(|(c, _)| Some(c.as_str()) == active.as_deref());
                let gem_icons = self.view_gem_icons(&active).clone();
                let sets = self.view_sets(&active).to_vec();
                let gem_colors = self.view_gem_colors(&active, &groups);
                let gem_effects = self.view_gem_effects(&active, &groups);
                // Fim de linha de cada support do card seleccionado: contribuição
                // da actual (pedida em fundo, idempotente) + delta em hover.
                let mut row_info: HashMap<String, gems_screen::SupportRowInfo> = HashMap::new();
                if let Some((sg, sap)) = selected {
                    let sups: Vec<core::build_view::GemView> = groups
                        .iter()
                        .find(|g| g.group == sg && g.active_position == sap)
                        .map(|g| g.supports().cloned().collect())
                        .unwrap_or_default();
                    for sup in sups {
                        let own = sup.item_id.as_ref().and_then(|id| {
                            let key = format!("support:{id}");
                            self.start_contrib(key.clone(), cx);
                            self.contrib_state(&key)
                        });
                        let key = format!("{}:{}", sup.group, sup.position);
                        let hover = self.support_swap_hover.get(&key).cloned();
                        row_info.insert(key, gems_screen::SupportRowInfo { own, hover });
                    }
                }
                gems_screen::render(
                    &self.theme,
                    &self.settings.game,
                    active,
                    selected,
                    &self.calc_load,
                    &cand,
                    has_snap,
                    &self.support_swap_selects,
                    &groups,
                    &gem_icons,
                    &sets,
                    &gem_colors,
                    &gem_effects,
                    &row_info,
                    cx,
                )
                .into_any_element()
            }
                        "Price Check" => self.render_price_check(cx).into_any_element(),
            "Stashes" => stash_screen::render(&self.theme, &self.stashes, cx).into_any_element(),
            "Calculator" => self.render_calculator(cx).into_any_element(),
            "Árvore" if self.settings.game == "poe2" && self.tree_alt_on => {
                self.render_alt_tree(cx).into_any_element()
            }
            "Árvore" => {
                let ch = self.active_char_name(cx);
                self.ensure_tree_loaded(ch, cx);
                // Enquadra ao viewport real (janela − sidebar), refinado no 2.º frame
                // com o tamanho pintado do canvas.
                let size = window.viewport_size();
                let mut vw = f32::from(size.width) - 180.0;
                let mut vh = f32::from(size.height);
                if let Some((pw, ph)) = self.passive_tree.painted_viewport() {
                    if pw > 2.0 && ph > 2.0 {
                        vw = pw;
                        vh = ph;
                    }
                }
                self.passive_tree.set_viewport(vw.max(1.0), vh.max(1.0));
                self.passive_tree.apply_fit_if_pending();
                // Calc ficou Ready depois do load → arranca o scan (id ainda 0).
                if matches!(self.calc_load, CalcLoad::Done(_))
                    && self.tree_scan_id == 0
                    && !self.tree_loading
                    && self.tree_for_char.as_ref().is_some_and(|c| c != "\0__unloaded__")
                {
                    self.start_tree_power_scan(cx);
                }
                                let heat_rows = if self.tree_show_power {
                    crate::perf::time("tree.heat_rows", || self.tree_power_heat_rows())
                } else {
                    Vec::new()
                };
                let heat_ref = if self.tree_show_power && !heat_rows.is_empty() {
                    Some(heat_rows.as_slice())
                } else {
                    None
                };
                let tree = if self.tree_loading {
                    div()
                        .flex()
                        .size_full()
                        .items_center()
                        .justify_center()
                        .child(spinner(&self.theme, Some(ui::t("Loading the tree…"))))
                        .into_any_element()
                } else if let Some(err) = &self.tree_load_err {
                    div()
                        .p_3()
                        .text_color(self.theme.bad)
                        .font_family(FONT)
                        .child(err.clone())
                        .into_any_element()
                } else {
                    crate::perf::time("tree.render", || {
                        self.passive_tree
                            .render(&self.theme, self.tree_preview.as_ref(), heat_ref)
                            .into_any_element()
                    })
                };
                let hover_panel = self.render_tree_hover();
                let stats_panel = self.render_tree_stats_panel(cx);
                let data_panel = self.render_tree_data_panel(cx);
                let (used, asc_used) = self.passive_tree.point_counts();
                let pts_label = match core::passive_path::available_main_points(self.tree_char_level)
                {
                    Some(avail) => ui::tf("Points: {} / {}", &[&used, &avail]),
                    None => ui::tf("Points: {} (available: n/a)", &[&used]),
                };
                let asc_label = format!(
                    "Asc: {asc_used}/{}",
                    core::passive_path::ASCENDANCY_POINT_CAP
                );
                let scan_label = if let Some(ref st) = self.tree_scan_status {
                    Some(ui::i18n::tr(st))
                } else if !self.tree_scan_finished {
                    Some(format!(
                        "node power: {}/{}",
                        self.tree_scan_done, self.tree_scan_total
                    ))
                } else if self.tree_show_power
                    && self.tree_scan_total > 0
                    && heat_rows.is_empty()
                {
                    Some(ui::t("node power: no measurable change").into())
                } else {
                    None
                };
                let show_power = self.tree_show_power;
                // Viewport: arrastar = pan; click sem arrasto = aloca caminho;
                // roda = zoom; move = hit-test hover (tooltip + power).
                div()
                    .id("tree-viewport")
                    .relative()
                    .size_full()
                    .overflow_hidden()
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(|this, ev: &gpui::MouseDownEvent, _w, cx| {
                            this.tree_press_origin = Some(ev.position);
                            this.tree_pan_last = Some(ev.position);
                            cx.notify();
                        }),
                    )
                    .on_mouse_move(cx.listener(|this, ev: &gpui::MouseMoveEvent, _w, cx| {
                        let mut dirty = false;
                        let panning = this.tree_pan_last.is_some();
                        if let Some(last) = this.tree_pan_last {
                            let dx = f32::from(ev.position.x - last.x);
                            let dy = f32::from(ev.position.y - last.y);
                            this.passive_tree.pan.x += dx;
                            this.passive_tree.pan.y += dy;
                            this.tree_pan_last = Some(ev.position);
                            // Movimento > limiar → é pan, não click de editar caminho.
                            if let Some(origin) = this.tree_press_origin {
                                let odx = f32::from(ev.position.x - origin.x).abs();
                                let ody = f32::from(ev.position.y - origin.y).abs();
                                if odx > 4.0 || ody > 4.0 {
                                    this.tree_press_origin = None;
                                }
                            }
                            dirty = true;
                        }
                        // Durante pan: não hit-test / tooltip (evita rebuild extra).
                        // Debug hover preso: o rato não troca o nó.
                        if !panning && this.debug_tree_hover_lock.is_none() {
                            let sx = f32::from(ev.position.x);
                            let sy = f32::from(ev.position.y);
                            let (ox, oy) = this.passive_tree.canvas_origin();
                            let local = (sx - ox + 14.0, sy - oy + 14.0);
                            let hit = crate::perf::time("tree.hit_test", || this.passive_tree.hit_test_screen(sx, sy));
                            if hit != this.hovered_node {
                                this.hovered_node = hit;
                                if let Some(i) = hit {
                                    this.schedule_tree_power_for(i, cx);
                                } else {
                                    this.tree_preview = None;
                                    this.tree_hover_settle_gen =
                                        this.tree_hover_settle_gen.wrapping_add(1);
                                }
                                dirty = true;
                            }
                            if hit.is_some() {
                                // Throttle posição do tooltip (~8px) p/ menos notifies.
                                let move_tip = match this.tree_hover_pos {
                                    Some((px, py)) => {
                                        (local.0 - px).abs() > 8.0 || (local.1 - py).abs() > 8.0
                                    }
                                    None => true,
                                };
                                if move_tip {
                                    this.tree_hover_pos = Some(local);
                                    dirty = true;
                                }
                            } else if this.tree_hover_pos.take().is_some() {
                                dirty = true;
                            }
                        }
                        if dirty {
                            cx.notify();
                        }
                    }))
                    .on_mouse_up(
                        gpui::MouseButton::Left,
                        cx.listener(|this, ev: &gpui::MouseUpEvent, _w, cx| {
                            this.tree_pan_last = None;
                            // Click sem arrasto → aloca caminho / remove dependentes.
                            if this.tree_press_origin.take().is_some() {
                                let sx = f32::from(ev.position.x);
                                let sy = f32::from(ev.position.y);
                                if let Some(idx) = crate::perf::time("tree.hit_test", || this.passive_tree.hit_test_screen(sx, sy)) {
                                    if let Some((added, removed)) =
                                        this.passive_tree.click_allocate(idx)
                                    {
                                        this.tree_power_cache.clear();
                                        this.tree_power_base.clear();
                                        this.tree_power_overrides.clear();
                                        this.persist_tree_alloc(&added, &removed, cx);
                                        this.hovered_node = Some(idx);
                                        let (ox, oy) = this.passive_tree.canvas_origin();
                                        this.tree_hover_pos =
                                            Some((sx - ox + 14.0, sy - oy + 14.0));
                                        this.schedule_tree_power_for(idx, cx);
                                        this.start_tree_power_scan(cx);
                                    }
                                }
                            }
                            cx.notify();
                        }),
                    )
                    .on_scroll_wheel(cx.listener(|this, ev: &gpui::ScrollWheelEvent, _w, cx| {
                        let dy = match ev.delta {
                            gpui::ScrollDelta::Pixels(p) => f32::from(p.y),
                            gpui::ScrollDelta::Lines(p) => p.y,
                        };
                        if dy != 0.0 {
                            let factor = if dy > 0.0 { 1.1 } else { 0.9 };
                            let sx = f32::from(ev.position.x);
                            let sy = f32::from(ev.position.y);
                            this.passive_tree.zoom_at_screen(sx, sy, factor);
                            cx.notify();
                        }
                    }))
                    .child(tree)
                    .children(data_panel)
                    .children(hover_panel)
                    .child(stats_panel)
                    // Overlay: pontos + Asc + Repor + Mostrar power
                    .child(
                        div()
                            .absolute()
                            .top(px(8.0))
                            .left(px(8.0))
                            .flex()
                            .flex_row()
                            .gap_2()
                            .items_center()
                            .children(
                                (self.settings.game == "poe2")
                                    .then(|| self.tree_version_selector(cx)),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(self.theme.fg_0)
                                    .child(pts_label),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(self.theme.ramp_2)
                                    .child(asc_label),
                            )
                            .child(
                                div()
                                    .id("tree-reset")
                                    .px_2()
                                    .py_1()
                                    .rounded_md()
                                    .bg(self.theme.bg_2)
                                    .text_sm()
                                    .text_color(self.theme.fg_0)
                                    .cursor_pointer()
                                    .hover(|s| s.bg(self.theme.bg_3))
                                    .child(ui::t("Reset"))
                                    .on_mouse_down(
                                        gpui::MouseButton::Left,
                                        cx.listener(|this, ev: &gpui::MouseDownEvent, _w, cx| {
                                            // Evita pan/click no canvas.
                                            this.tree_press_origin = None;
                                            this.tree_pan_last = None;
                                            let _ = ev;
                                            let (added, removed) =
                                                this.passive_tree.reset_to_imported();
                                            this.tree_power_cache.clear();
                                            this.tree_power_base.clear();
                                            this.tree_power_overrides.clear();
                                            this.persist_tree_alloc(&added, &removed, cx);
                                            this.start_tree_power_scan(cx);
                                            cx.notify();
                                        }),
                                    ),
                            )
                            .child({
                                let th_tip = self.theme.clone();
                                div()
                                    .id("tree-show-power")
                                    .px_2()
                                    .py_1()
                                    .rounded_md()
                                    .bg(if show_power {
                                        self.theme.ok
                                    } else {
                                        self.theme.bg_2
                                    })
                                    .text_sm()
                                    .text_color(if show_power {
                                        self.theme.bg_0
                                    } else {
                                        self.theme.fg_0
                                    })
                                    .cursor_pointer()
                                    .hover(|s| s.bg(self.theme.bg_3))
                                    .child(if show_power {
                                        "Power ✓"
                                    } else {
                                        ui::t("Show power")
                                    })
                                    .tooltip(move |_w, app| {
                                        let th = th_tip.clone();
                                        app.new(|_| TreePowerTip { th }).into()
                                    })
                                    .on_mouse_down(
                                        gpui::MouseButton::Left,
                                        cx.listener(|this, _ev: &gpui::MouseDownEvent, _w, cx| {
                                            this.tree_press_origin = None;
                                            this.tree_pan_last = None;
                                            this.tree_show_power = !this.tree_show_power;
                                            if this.tree_show_power {
                                                this.tree_scan_status = None;
                                                if this.tree_scan_finished
                                                    && (this.tree_scan_total == 0
                                                        || this.tree_power_cache.is_empty())
                                                {
                                                    this.start_tree_power_scan(cx);
                                                }
                                            }
                                            cx.notify();
                                        }),
                                    )
                            }),
                    )
                    .children(scan_label.map(|txt| {
                        div()
                            .absolute()
                            .left(px(8.0))
                            .bottom(px(6.0))
                            .text_xs()
                            .text_color(self.theme.ramp_2)
                            .child(txt)
                    }))
                    .into_any_element()
            }
            "Settings" => self.render_settings(cx).into_any_element(),
            other => self.render_placeholder(other).into_any_element(),
        };
        let th = &self.theme;
        div()
            .flex()
            .size_full()
            // Janela principal: a camada mais funda (o panel_bg translúcido fica só p/ o overlay).
            .bg(th.surface_page)
            .font_family(FONT)
            .child(sidebar)
            .child(div().flex_1().overflow_hidden().child(content))
    }
}

/// Corpo do price-check: o item renderizado como o HOVER do jogo/PoB (header
/// por raridade, requisitos, sockets, item level, mods como stat rows), ou um
/// aviso quando não há item / o parse falhou. Partilhado pela janela principal
/// (tab 0) e pela janela overlay.
/// Substring (lowercase) que liga um stat de output do delta a uma linha de mod
/// do item → o ganho/perda aparece INLINE à frente do stat (pedido do user). Os
/// Card de skills do Overview: lista clicável por grupo de socket. A skill
/// principal (`main_group`) leva o badge "MAIN SKILL" + o número de dano; as
/// outras só o nome. Clicar numa linha torna-a a principal (set
/// `set_main_skill`, persistida por personagem). Interativo (usa `cx.listener`), por isso vive aqui
/// e não no `overview_screen` (que é puro).
fn overview_skills_card(
    th: &Theme,
    r: &CalcResult,
    main_group: Option<i64>,
    cx: &mut Context<ExileApp>,
) -> AnyElement {
    let skills = overview_screen::unique_skills(r);
    if skills.is_empty() {
        return div()
            .px_3()
            .py_2()
            .bg(th.surface_card)
            .border_1()
            .border_color(th.border_subtle)
            .rounded_sm()
            .text_color(th.ramp_3)
            .font_family(FONT)
            .text_size(px(12.0))
            .child(ui::t("No damage skills."))
            .into_any_element();
    }
    let n = skills.len();
    let mut list = div()
        .flex()
        .flex_col()
        .bg(th.surface_card)
        .border_1()
        .border_color(th.border_subtle)
        .rounded_sm();
    for (i, s) in skills.into_iter().enumerate() {
        let is_main = Some(s.group) == main_group;
        let group = s.group;
        let (bg, name_color) = if is_main {
            (th.surface_card_header, th.c_rare)
        } else {
            (th.surface_card, th.fg_0)
        };
        let mut row = div()
            .id(SharedString::from(format!("ov-skill-{group}")))
            .flex()
            .items_center()
            .justify_between()
            .px_3()
            .py_1p5()
            .bg(bg)
            .cursor_pointer()
            .hover(|st| st.bg(th.surface_hover))
            .on_click({
                let name = s.name.clone();
                cx.listener(move |this, _, _, cx| {
                    this.set_main_skill(group, name.clone(), cx);
                })
            });
        if i + 1 < n {
            row = row.border_b_1().border_color(th.line_0);
        }
        let mut left = div().flex().items_center().gap_2().child(
            div()
                .text_color(name_color)
                .font_family(FONT)
                .text_size(px(13.0))
                .child(s.name.clone()),
        );
        if is_main {
            left = left.child(
                div()
                    .px_1p5()
                    .py_0p5()
                    .rounded_xs()
                    .bg(th.focus)
                    .text_color(th.bg_0)
                    .font_family(FONT)
                    .text_size(px(9.0))
                    .child(ui::t("MAIN SKILL")),
            );
        }
        left = left.child(
            div()
                .text_color(th.ramp_3)
                .font_family(FONT)
                .text_size(px(11.0))
                .child(ui::tf("Lv {} · {}", &[&s.level, &s.kind])),
        );
        row = row.child(left);
        if is_main {
            row = row.child(
                div()
                    .text_color(th.fg_0)
                    .font_family(FONT)
                    .text_size(px(13.0))
                    .child(overview_screen::fmt_num(s.dps)),
            );
        }
        list = list.child(row);
    }
    list.into_any_element()
}

/// stats sem linha (DPS, EHP, totais, Str/Dex, StunThreshold…) ficam nas sobras.
/// Mods de defesa LOCAL (flat/increased Armour/Evasion/Energy Shield) já estão
/// embutidos no total mostrado do item (property.ar/ev/es) — comparar esses
/// totais já cobre tudo. Mostrar estes mods à parte (inline OU nas sobras) seria
/// dupla contagem, por isso não lhes pomos delta. A linha continua visível, só
/// sem chip. Resistências/vida/atributos/velocidade NÃO entram aqui.
fn is_local_defence(text: &str) -> bool {
    let t = text.to_lowercase();
    t.contains("to armour")
        || t.contains("to evasion rating")
        || t.contains("to maximum energy shield")
        || t.contains("increased armour")
        || t.contains("increased evasion")
        || t.contains("increased energy shield")
}

/// Delta LOCAL de uma linha de mod: `(novo − equipado, pct)`. `None` quando não
/// há mudança (delta 0). Quando o equipado não tem o stat (old=0), o delta é o
/// valor todo do mod novo (ganho) e a pct fica infinita (não se mostra).
fn line_delta(
    cmp: &core::gamedata::EquippedCompare,
    stat_id: &str,
    new_value: f64,
) -> Option<(f64, f64)> {
    let old = cmp.get(stat_id).map(|s| s.value).unwrap_or(0.0);
    let delta = new_value - old;
    if delta == 0.0 {
        return None;
    }
    let pct = if old != 0.0 {
        delta / old * 100.0
    } else {
        f64::INFINITY
    };
    Some((delta, pct))
}

/// Número curto p/ chips de delta (ex.: 1.2M, 45k, 729).
fn fmt_short(v: f64) -> String {
    let a = v.abs();
    if a >= 1e6 {
        format!("{:.1}M", v / 1e6)
    } else if a >= 1e3 {
        format!("{}k", (v / 1e3).round() as i64)
    } else {
        fmt_num((v * 10.0).round() / 10.0)
    }
}

/// Chip de delta (verde=ganho / vermelho=perda) com valor curto + percentagem.
fn inline_delta_chip(th: &Theme, delta: f64, pct: f64) -> impl IntoElement {
    let color = if delta > 0.0 {
        th.ok
    } else if delta < 0.0 {
        th.bad
    } else {
        th.ramp_3
    };
    let sign = if delta > 0.0 { "+" } else { "" };
    let pct = if pct.is_finite() && pct != 0.0 {
        format!(" ({sign}{:.1}%)", pct)
    } else {
        String::new()
    };
    div()
        .font_family(FONT)
        .text_size(px(12.0))
        .text_color(color)
        .child(format!("{sign}{}{pct}", fmt_short(delta)))
}

/// Fundo preto quase-opaco do tooltip (estilo jogo) — legível sobre o jogo no
/// overlay (o panel_bg translúcido mal se via).
fn tip_bg() -> gpui::Hsla {
    gpui::hsla(0.0, 0.0, 0.03, 0.97)
}

/// Separador fino estilo tooltip do jogo (linha ténue a toda a largura).
fn sep(th: &Theme) -> impl IntoElement {
    div().h(px(1.0)).mx_3().my_1().bg(th.line_1)
}

/// Botão do ecrã Builds (ligar conta, importar, etc.). Desativado = esbatido e
/// sem clique. `on_click` já vem adaptado (ex. `cx.listener(...)`).
fn builds_btn(
    th: &Theme,
    id: impl Into<gpui::ElementId>,
    label: &str,
    enabled: bool,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let base = div()
        .id(id.into())
        .px_2()
        .py_1()
        .rounded_sm()
        .border_1()
        .border_color(th.line_1)
        .font_family(FONT)
        .text_size(px(12.0))
        .child(label.to_string());
    if enabled {
        base.text_color(th.fg_0)
            .bg(th.bg_0)
            .cursor_pointer()
            .hover(|s| s.bg(th.surface_hover))
            .on_click(on_click)
            .into_any_element()
    } else {
        base.text_color(th.ramp_2).into_any_element()
    }
}

/// Nome de uma build a partir do XML do PoB: ascendência, senão classe, senão
/// um nome genérico. Lê os atributos do elemento `<Build …>`.
fn pob_build_name(xml: &str) -> String {
    let attr = |key: &str| -> Option<String> {
        let pat = format!("{key}=\"");
        let start = xml.find(&pat)? + pat.len();
        let rest = &xml[start..];
        let end = rest.find('"')?;
        let v = rest[..end].trim();
        (!v.is_empty() && v != "None").then(|| v.to_string())
    };
    attr("ascendClassName")
        .or_else(|| attr("className"))
        .unwrap_or_else(|| "Build PoB".to_string())
}

/// Garante um nome único na tabela `characters` (acrescenta " 2", " 3"… se já
/// existir), para duas builds da mesma classe não se sobreporem.
fn unique_build_name(conn: &core::rusqlite::Connection, base: &str) -> String {
    let exists = |name: &str| -> bool {
        conn.query_row("SELECT 1 FROM characters WHERE name = ?1", [name], |_| {
            Ok(())
        })
        .is_ok()
    };
    if !exists(base) {
        return base.to_string();
    }
    for n in 2..100 {
        let candidate = format!("{base} {n}");
        if !exists(&candidate) {
            return candidate;
        }
    }
    base.to_string()
}

/// "YYYY-MM-DD HH:MM:SS" → "YYYY-MM-DD HH:MM" (tira segundos).
fn short_date(t: &str) -> String {
    if t.len() >= 16 {
        t[..16].to_string()
    } else {
        t.to_string()
    }
}

/// Botão pequeno "min"/"max" (ativo = realçado `[min]`). `on` corre no clique.
fn mm_btn(
    th: &Theme,
    id: impl Into<gpui::ElementId>,
    label: &'static str,
    active: bool,
    on: impl Fn(&mut App) + 'static,
) -> AnyElement {
    div()
        .id(id.into())
        .px_1()
        .rounded_xs()
        .font_family(FONT)
        .text_size(px(10.0))
        .text_color(if active { th.fg_0 } else { th.ramp_3 })
        .cursor_pointer()
        .hover(|s| s.text_color(th.fg_0))
        .on_click(move |_ev, _window, app| on(app))
        .child(if active {
            format!("[{label}]")
        } else {
            label.to_string()
        })
        .into_any_element()
}

/// Caixa pequena com o valor pesquisado (estilo textbox). Edição por teclado
/// ainda não (gpui input = passo seguinte); por agora os botões min/max mudam-no.
fn value_box(th: &Theme, value: f64) -> AnyElement {
    div()
        .min_w(px(34.0))
        .px_1()
        .rounded_xs()
        .border_1()
        .border_color(th.line_1)
        .bg(th.surface_input)
        .font_family(FONT)
        .text_size(px(11.0))
        .text_color(th.fg_0)
        .text_align(gpui::TextAlign::Center)
        .child(fmt_num(value))
        .into_any_element()
}

/// Controlo [min] [valor] [max] de um stat filtrável. Clicar min/max define a
/// direção E põe o valor na banda do tier (fundo/topo).
fn minmax_control(
    th: &Theme,
    price: &Entity<PriceCheck>,
    kind: &'static str,
    i: usize,
    sel: StatSel,
    input: Option<&gpui::Entity<NumberInput>>,
) -> AnyElement {
    let p1 = price.clone();
    let p2 = price.clone();
    // COM valor (bound Some): caixa editável (NumberInput) + direção ativa.
    // SEM valor (bound None): caixa esbatida "–" (qualquer valor) — clicar
    // min/max mete o valor (set_mode).
    let value_el: AnyElement = if sel.bound.is_some() {
        match input {
            Some(inp) => inp.clone().into_any_element(),
            None => value_box(th, sel.value),
        }
    } else {
        div()
            .min_w(px(34.0))
            .px_1()
            .rounded_xs()
            .border_1()
            .border_color(th.line_0)
            .bg(th.surface_input)
            .font_family(FONT)
            .text_size(px(11.0))
            .text_color(th.ramp_3)
            .text_align(gpui::TextAlign::Center)
            .child("–")
            .into_any_element()
    };
    div()
        .flex()
        .items_center()
        .gap_0p5()
        .child(mm_btn(
            th,
            (kind, i * 2),
            "min",
            sel.bound == Some(StatMode::Min),
            move |app| {
                p1.update(app, |pc, cx| pc.set_mode(i, StatMode::Min, cx));
            },
        ))
        .child(value_el)
        .child(mm_btn(
            th,
            (kind, i * 2 + 1),
            "max",
            sel.bound == Some(StatMode::Max),
            move |app| {
                p2.update(app, |pc, cx| pc.set_mode(i, StatMode::Max, cx));
            },
        ))
        .into_any_element()
}

/// Uma linha de mod do item (azul, à esquerda): checkbox + texto · [min/max] ·
/// valor · delta. `sel = Some((entity, i, mode))` quando filtrável (tem stat_id);
/// `mode = Some` quando incluído na pesquisa. Clicar no texto/checkbox alterna.
fn mod_row(
    th: &Theme,
    sel: Option<(&Entity<PriceCheck>, usize, Option<StatSel>)>,
    input: Option<&gpui::Entity<NumberInput>>,
    text: &str,
    value: &str,
    roll: f64,
    delta: Option<(f64, f64)>,
) -> AnyElement {
    let checked = sel.is_some_and(|(_, _, m)| m.is_some());
    let text_color = if sel.is_some() && !checked {
        th.ramp_2 // fora da pesquisa → esbatido
    } else {
        th.c_magic // mod explícito/implícito → azul
    };
    // Esquerda (clicável = toggle): checkbox + texto que faz WORD-WRAP (flex_1 →
    // ocupa a largura disponível, texto longo quebra em vez de sair do card).
    let text_el = div()
        .flex_1()
        .font_family(FONT)
        .text_size(px(13.0))
        .text_color(text_color)
        .child(text.to_string());
    let left_inner = div()
        .flex()
        .items_start()
        .gap_2()
        .flex_1()
        .child(checkbox(th, checked, None::<SharedString>))
        .child(text_el);
    let left = match sel {
        Some((price, i, _)) => {
            let price = price.clone();
            left_inner
                .id(("modtxt", i))
                .cursor_pointer()
                .on_click(move |_ev, _window, app| {
                    price.update(app, |pc, cx| pc.toggle_mod(i, cx));
                })
                .into_any_element()
        }
        None => left_inner.into_any_element(),
    };
    // Direita (não encolhe): valor (se não houver control) · delta · [min/val/max]
    // SEMPRE por último (alinha os controls todos à direita).
    let mut right = div().flex().items_center().gap_2().flex_shrink_0();
    // Filtrável (tem stat_id) → mostra sempre o controlo [min/val/max], mesmo
    // desligado (caixa esbatida); senão mostra o valor estático.
    let has_ctrl = sel.is_some();
    if !has_ctrl && !value.is_empty() {
        right = right.child(
            div()
                .font_family(FONT)
                .text_size(px(13.0))
                .text_color(th.fg_0)
                .child(value.to_string()),
        );
    }
    if let Some((d, pct)) = delta {
        right = right.child(inline_delta_chip(th, d, pct));
    }
    if let Some((price, i, inner)) = sel {
        let display = inner.unwrap_or(StatSel {
            bound: None,
            value: roll,
        });
        let inp = if display.bound.is_some() { input } else { None };
        right = right.child(minmax_control(th, price, "mm", i, display, inp));
    }
    div()
        .flex()
        .w_full()
        .justify_between()
        .items_start()
        .gap_2()
        .px_2()
        .py_0p5()
        .rounded_xs()
        .hover(|s| s.bg(th.surface_hover))
        .child(left)
        .child(right)
        .into_any_element()
}

/// Largura do card do item/gem (e da coluna do price-check). Alargado p/ caber
/// min/max + valores sem apertar; o Trade fica por baixo (não ao lado).
const CARD_W: f32 = 510.0;

/// Extrai a banda do tier mostrada no texto do mod quando o jogo tem "advanced
/// mod descriptions" ligado, ex. "9(6-13)% increased Armour" → (6.0, 13.0);
/// "+123(121-150) to Armour" → (121.0, 150.0). `None` se não houver "(lo-hi)".
fn parse_shown_band(text: &str) -> Option<(f64, f64)> {
    let start = text.find('(')?;
    let rel_end = text[start + 1..].find(')')?;
    let inner = &text[start + 1..start + 1 + rel_end];
    // Separa "lo-hi" respeitando um '-' inicial (lo negativo).
    let bytes = inner.as_bytes();
    let mut i = usize::from(bytes.first() == Some(&b'-'));
    while i < bytes.len() {
        if bytes[i] == b'-' {
            let lo: f64 = inner[..i].trim().parse().ok()?;
            let hi: f64 = inner[i + 1..].trim().parse().ok()?;
            return Some((lo, hi));
        }
        i += 1;
    }
    None
}

/// Botão "Pesquisar no Trade" (partilhado janela principal + overlay). on_click
/// recebe `&mut App` → `price.update(app, …)` direto, sem cx.listener.
fn trade_search_button(
    th: &Theme,
    price: &Entity<PriceCheck>,
    item: ParsedItem,
    dirty: bool,
) -> AnyElement {
    let price = price.clone();
    div()
        .id("trade-search")
        .px_3()
        .py_1p5()
        .rounded_sm()
        .bg(if dirty { th.focus } else { th.bg_2 })
        .border_1()
        .border_color(if dirty { th.focus } else { th.line_2 })
        .text_color(th.fg_0)
        .font_family(FONT)
        .cursor_pointer()
        .hover(|s| s.bg(th.surface_hover))
        .on_click(move |_ev, _window, app| {
            let item = item.clone();
            price.update(app, |pc, cx| pc.start_trade_search(item, cx));
        })
        .child(if dirty {
            ui::t("🔍 Search again (filters changed)")
        } else {
            ui::t("🔍 Search on Trade")
        })
        .into_any_element()
}

/// Moldura do card estilo tooltip do jogo (fundo preto quase-opaco, borda
/// cor-da-raridade esbatida). Partilhada por item/gem/seller p/ MESMO aspeto.
fn card_frame(rc: gpui::Hsla, width_px: f32) -> gpui::Div {
    let mut border = rc;
    border.a = 0.55;
    div()
        .flex()
        .flex_col()
        .w(px(width_px))
        .bg(tip_bg())
        .border_1()
        .border_color(border)
        .rounded_md()
        .shadow_lg()
        .font_family(FONT)
        .text_size(px(14.0))
}

/// Cabeçalho do card: nome na cor da raridade sobre fundo tingido escuro +
/// subtítulo opcional (base/tags), centrado — igual ao tooltip do jogo.
fn card_header(rc: gpui::Hsla, name: &str, subtitle: Option<AnyElement>) -> gpui::Div {
    let mut hbg = rc;
    hbg.l = 0.09;
    hbg.a = 1.0;
    let mut hborder = rc;
    hborder.a = 0.5;
    let mut h = div()
        .flex()
        .flex_col()
        .items_center()
        .w_full()
        .px_3()
        .py_2()
        .bg(hbg)
        .border_b_1()
        .border_color(hborder)
        .child(
            div()
                .text_color(rc)
                .font_family(FONT)
                .text_size(px(16.0))
                .child(name.to_string()),
        );
    if let Some(s) = subtitle {
        h = h.child(s);
    }
    h
}

/// Linha propriedade: label (cinza) à esquerda, valor (branco) à direita.
fn prop_row(th: &Theme, label: &str, value: &str) -> AnyElement {
    div()
        .flex()
        .justify_between()
        .items_center()
        .px_3()
        .py_0p5()
        .child(
            div()
                .font_family(FONT)
                .text_size(px(12.0))
                .text_color(th.ramp_2)
                .child(label.to_string()),
        )
        .child(
            div()
                .font_family(FONT)
                .text_size(px(13.0))
                .text_color(th.fg_0)
                .child(value.to_string()),
        )
        .into_any_element()
}

/// Card de gem no estilo tooltip do jogo/PoB: cor gem, tags no subtítulo,
/// nível/qualidade (com checkbox p/ filtrar na pesquisa) + propriedades,
/// descrição itálico, stat lines azuis, corrupted/imbued (corrupted filtrável).
fn gem_hover_card(
    th: &Theme,
    item: &ParsedItem,
    price: &Entity<PriceCheck>,
    pc: &PriceCheck,
) -> AnyElement {
    let rc = th.c_gem;
    let subtitle = (!item.gem_tags.is_empty()).then(|| {
        div()
            .text_size(px(11.0))
            .text_color(rc)
            .child(item.gem_tags.join(", "))
            .into_any_element()
    });
    let mut card = card_frame(rc, CARD_W).child(card_header(rc, &item.name, subtitle));

    // Nível / Qualidade = linhas-toggle (checkbox filtra na pesquisa).
    let mut filter_block = div().flex().flex_col().py_1();
    let mut has_filter = false;
    if let Some(lv) = item.gem_level {
        has_filter = true;
        filter_block = filter_block.child(toggle_row(
            th,
            price,
            "gem-lv",
            pc.gem_level_on,
            format!("Level {lv}"),
            PriceCheck::toggle_gem_level,
        ));
    }
    if let Some(q) = item.quality {
        if q > 0.0 {
            has_filter = true;
            filter_block = filter_block.child(toggle_row(
                th,
                price,
                "gem-q",
                pc.gem_quality_on,
                format!("Quality +{}%", fmt_num(q)),
                PriceCheck::toggle_gem_quality,
            ));
        }
    }
    if has_filter {
        card = card.child(filter_block).child(sep(th));
    }

    // Propriedades extra (Cost, Attack Speed…) sem filtro.
    if !item.gem_properties.is_empty() {
        let mut block = div().flex().flex_col().py_1();
        for (k, v) in &item.gem_properties {
            block = block.child(prop_row(th, k, v));
        }
        card = card.child(block).child(sep(th));
    }

    // Requirements (uma linha), se houver.
    let req_pairs: Vec<(String, String)> = item
        .requirements
        .iter()
        .map(|r| match r.split_once(':') {
            Some((k, v)) => (k.trim().to_string(), v.trim().to_string()),
            None => (r.trim().to_string(), String::new()),
        })
        .collect();
    let req_refs: Vec<(&str, &str)> = req_pairs
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    if !req_refs.is_empty() {
        card = card.child(requirements_line(th, &req_refs)).child(sep(th));
    }

    // Descrição (itálico cinza).
    if let Some(desc) = &item.gem_description {
        card = card
            .child(
                div()
                    .px_3()
                    .py_1()
                    .text_size(px(12.0))
                    .text_color(th.ramp_3)
                    .italic()
                    .child(desc.clone()),
            )
            .child(sep(th));
    }

    // Stat lines (azul, estilo linhas da gem no jogo).
    for l in &item.gem_stat_lines {
        card = card.child(
            div()
                .px_3()
                .py_0p5()
                .text_size(px(13.0))
                .text_color(th.c_magic)
                .child(l.clone()),
        );
    }
    // Imbued = linha-toggle (só quando a gem é imbued): filtra imbued=true.
    if item.imbued {
        card = card.child(sep(th)).child(toggle_row(
            th,
            price,
            "gem-imbued",
            pc.gem_imbued_on,
            "Imbued".to_string(),
            PriceCheck::toggle_gem_imbued,
        ));
    }
    // Corrupted SEMPRE visível (não se vê no card se a gem está corrupta ou não;
    // o toggle filtra pela corrupção do item — "Corrupted" ou "Não corrupted").
    let corr_label = if item.corrupted {
        "Corrupted".to_string()
    } else {
        ui::t("Not corrupted").to_string()
    };
    card = card.child(sep(th)).child(toggle_row(
        th,
        price,
        "gem-corr",
        pc.gem_corrupted_on,
        corr_label,
        PriceCheck::toggle_gem_corrupted,
    ));
    card.into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn item_hover_body(
    th: &Theme,
    item: &Option<ParsedItem>,
    err: &Option<String>,
    cmp: Option<&core::gamedata::EquippedCompare>,
    price: &Entity<PriceCheck>,
    pc: &PriceCheck,
) -> AnyElement {
    match (item, err) {
        (Some(item), _) if is_gem(&item.item_class) => gem_hover_card(th, item, price, pc),
        (Some(item), _) => item_hover_card(th, item, cmp, price, pc),
        (None, Some(err)) => div()
            .p_3()
            .text_color(th.bad)
            .font_family(FONT)
            .child(ui::tf("Failed to parse item: {}", &[&ui::i18n::tr(&err.to_string())]))
            .into_any_element(),
        (None, None) => div()
            .p_3()
            .text_color(th.ramp_2)
            .font_family(FONT)
            .child(ui::t("Copy an item in game (Ctrl+C)…"))
            .into_any_element(),
    }
}

/// Linha de "stat base" do item (DPS / Armour / Evasion / ES) — CENTRADA (estilo
/// tooltip do jogo), ao contrário dos mods. Checkbox + [min/valor/max] só quando
/// filtrável (`sel = Some((entity, i, statsel))`). Só o checkbox+texto alterna
/// (os botões min/max têm o seu próprio clique).
fn base_stat_row(
    th: &Theme,
    sel: Option<(&Entity<PriceCheck>, usize, Option<StatSel>)>,
    text: &str,
    delta: Option<(f64, f64)>,
) -> AnyElement {
    let checked = sel.is_some_and(|(_, _, m)| m.is_some());
    let label = div()
        .font_family(FONT)
        .text_size(px(13.0))
        .text_color(th.fg_0)
        .child(text.to_string());
    // Checkbox + texto (clicável = toggle).
    let left = match sel {
        Some((price, i, _)) => {
            let price = price.clone();
            div()
                .id(("base", i))
                .flex()
                .items_center()
                .gap_2()
                .cursor_pointer()
                .on_click(move |_ev, _window, app| {
                    price.update(app, |pc, cx| pc.toggle_mod(i, cx));
                })
                .child(checkbox(th, checked, None::<SharedString>))
                .child(label)
                .into_any_element()
        }
        None => label.into_any_element(),
    };
    // Texto centrado; o control min/valor/max fica ABSOLUTO à direita (último
    // elemento, alinhado com os dos mods em baixo). O delta fica junto ao texto.
    let mut center = div().flex().items_center().gap_2().child(left);
    if let Some((d, pct)) = delta {
        center = center.child(inline_delta_chip(th, d, pct));
    }
    let mut row = div()
        .relative()
        .w_full()
        .flex()
        .justify_center()
        .items_center()
        .px_2()
        .py_0p5()
        .child(center);
    if let Some((price, i, Some(statsel))) = sel {
        row = row.child(
            div()
                .absolute()
                .right(px(16.0))
                .top(px(2.0))
                .child(minmax_control(th, price, "basemm", i, statsel, None)),
        );
    }
    row.into_any_element()
}

/// Linha-toggle genérica (checkbox + label) p/ filtros sem stat_id: sockets,
/// links, qualidade do item, campos de gem. `on` = ligado; clicar chama `f`.
fn toggle_row(
    th: &Theme,
    price: &Entity<PriceCheck>,
    id: &'static str,
    on: bool,
    label: String,
    f: fn(&mut PriceCheck, &mut Context<PriceCheck>),
) -> AnyElement {
    let price = price.clone();
    div()
        .id(id)
        .flex()
        .items_center()
        .gap_2()
        .px_3()
        .py_0p5()
        .rounded_xs()
        .cursor_pointer()
        .hover(|s| s.bg(th.surface_hover))
        .on_click(move |_ev, _window, app| {
            price.update(app, |pc, cx| f(pc, cx));
        })
        .child(checkbox(th, on, None::<SharedString>))
        .child(
            div()
                .font_family(FONT)
                .text_size(px(12.0))
                .text_color(if on { th.fg_0 } else { th.ramp_2 })
                .child(label),
        )
        .into_any_element()
}

/// Chip-toggle dos campos de topo (base/iLvl/raridade): clicar liga/desliga se
/// entra na pesquisa. Ligado = destacado; desligado = esbatido (não filtra).
fn top_chip(
    th: &Theme,
    price: &Entity<PriceCheck>,
    id: &'static str,
    label: String,
    on: bool,
    f: fn(&mut PriceCheck, &mut Context<PriceCheck>),
) -> AnyElement {
    let price = price.clone();
    div()
        .id(id)
        .flex()
        .items_center()
        .px_1p5()
        .py_0p5()
        .rounded_xs()
        .cursor_pointer()
        .border_1()
        .border_color(if on { th.focus } else { th.line_0 })
        .bg(if on { th.bg_2 } else { th.bg_0 })
        .text_color(if on { th.fg_0 } else { th.ramp_3 })
        .hover(|s| s.bg(th.surface_hover))
        .on_click(move |_ev, _window, app| {
            price.update(app, |pc, cx| f(pc, cx));
        })
        .child(div().text_size(px(11.0)).child(label))
        .into_any_element()
}

/// Linha de filtro de sockets/links: `[x] Sockets   [min] [6] [max]`. O control
/// min/valor/max está SEMPRE visível (clicar min/max também liga). `kind` =
/// prefixo único do id; `toggle`/`setmode` = métodos do PriceCheck.
#[allow(clippy::too_many_arguments)]
fn socket_filter_row(
    th: &Theme,
    price: &Entity<PriceCheck>,
    kind: &'static str,
    label: &'static str,
    count: u32,
    sel: Option<(StatMode, u32)>,
    toggle: fn(&mut PriceCheck, &mut Context<PriceCheck>),
    setmode: fn(&mut PriceCheck, StatMode, &mut Context<PriceCheck>),
) -> AnyElement {
    let on = sel.is_some();
    let bound = sel.map(|(b, _)| b);
    let p = price.clone();
    let left = div()
        .id((kind, 0usize))
        .flex()
        .items_center()
        .gap_2()
        .cursor_pointer()
        .on_click(move |_ev, _window, app| {
            p.update(app, |pc, cx| toggle(pc, cx));
        })
        .child(checkbox(th, on, None::<SharedString>))
        .child(
            div()
                .font_family(FONT)
                .text_size(px(12.0))
                .text_color(if on { th.fg_0 } else { th.ramp_2 })
                .child(label),
        );
    let p1 = price.clone();
    let p2 = price.clone();
    let ctrl = div()
        .flex()
        .items_center()
        .gap_0p5()
        .child(mm_btn(
            th,
            (kind, 1usize),
            "min",
            bound == Some(StatMode::Min),
            move |app| {
                p1.update(app, |pc, cx| setmode(pc, StatMode::Min, cx));
            },
        ))
        .child(value_box(th, count as f64))
        .child(mm_btn(
            th,
            (kind, 2usize),
            "max",
            bound == Some(StatMode::Max),
            move |app| {
                p2.update(app, |pc, cx| setmode(pc, StatMode::Max, cx));
            },
        ));
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .px_3()
        .py_0p5()
        .child(left)
        .child(ctrl)
        .into_any_element()
}

/// Linha de weapon filter: `[x] Label  [min] [valor] [max]` (control sempre
/// visível; clicar min/max liga também). `field` = chave ("dps"/"pdps"/…).
fn weapon_filter_row(
    th: &Theme,
    price: &Entity<PriceCheck>,
    field: &'static str,
    label: &'static str,
    value: f64,
    sel: Option<(StatMode, f64)>,
) -> AnyElement {
    let on = sel.is_some();
    let bound = sel.map(|(b, _)| b);
    let p = price.clone();
    let left = div()
        .id(SharedString::from(format!("wf-{field}")))
        .flex()
        .items_center()
        .gap_2()
        .cursor_pointer()
        .on_click(move |_ev, _window, app| {
            p.update(app, |pc, cx| pc.toggle_weapon(field, value, cx));
        })
        .child(checkbox(th, on, None::<SharedString>))
        .child(
            div()
                .font_family(FONT)
                .text_size(px(12.0))
                .text_color(if on { th.fg_0 } else { th.ramp_2 })
                .child(label),
        );
    let p1 = price.clone();
    let p2 = price.clone();
    let ctrl = div()
        .flex()
        .items_center()
        .gap_0p5()
        .child(mm_btn(
            th,
            SharedString::from(format!("wfmin-{field}")),
            "min",
            bound == Some(StatMode::Min),
            move |app| {
                p1.update(app, |pc, cx| {
                    pc.set_weapon_mode(field, StatMode::Min, value, cx)
                });
            },
        ))
        .child(value_box(th, value))
        .child(mm_btn(
            th,
            SharedString::from(format!("wfmax-{field}")),
            "max",
            bound == Some(StatMode::Max),
            move |app| {
                p2.update(app, |pc, cx| {
                    pc.set_weapon_mode(field, StatMode::Max, value, cx)
                });
            },
        ));
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .px_3()
        .py_0p5()
        .child(left)
        .child(ctrl)
        .into_any_element()
}

/// Bloco de um GRUPO de mods (linhas do mesmo affix): UM checkbox p/ o grupo
/// todo + cada linha com o seu texto (word-wrap) e controlo min/valor/max.
fn mod_group_block(
    th: &Theme,
    price: &Entity<PriceCheck>,
    pc: &PriceCheck,
    group: &[(usize, &core::price_check::parser::ModLine)],
) -> AnyElement {
    let indices: Vec<usize> = group.iter().map(|(i, _)| *i).collect();
    let checked = indices.iter().any(|i| pc.stat_modes.contains_key(i));
    let idx_for_click = indices.clone();
    let price_cb = price.clone();
    let cb = div()
        .id(("grpcb", indices[0]))
        .flex_shrink_0()
        .cursor_pointer()
        .on_click(move |_ev, _window, app| {
            let idx = idx_for_click.clone();
            price_cb.update(app, |pc, cx| pc.toggle_group(&idx, cx));
        })
        .child(checkbox(th, checked, None::<SharedString>));

    let mut lines = div().flex().flex_col().gap_0p5().flex_1();
    for (i, m) in group {
        let i = *i;
        let color = if !checked { th.ramp_2 } else { th.c_magic };
        let delta = pc.delta_load.line_delta_at(i);
        let mut line = div()
            .flex()
            .w_full()
            .justify_between()
            .items_start()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .font_family(FONT)
                    .text_size(px(13.0))
                    .text_color(color)
                    .child(m.text.clone()),
            );
        let mut right = div().flex().items_center().gap_2().flex_shrink_0();
        if let Some((d, pct)) = delta {
            right = right.child(inline_delta_chip(th, d, pct));
        }
        if let Some(statsel) = pc.stat_modes.get(&i).copied() {
            right = right.child(minmax_control(
                th,
                price,
                "gmm",
                i,
                statsel,
                pc.mod_inputs.get(&i),
            ));
        }
        line = line.child(right);
        lines = lines.child(line);
    }

    div()
        .flex()
        .w_full()
        .items_start()
        .gap_2()
        .px_2()
        .py_0p5()
        .rounded_xs()
        .hover(|s| s.bg(th.surface_hover))
        .child(cb)
        .child(lines)
        .into_any_element()
}

/// Linha de qualidade do item (base, centrada): `[x] Quality: +20%` (checkbox
/// filtra a qualidade na pesquisa). Sem stat_id → filtro via misc_filters.
fn quality_filter_row(th: &Theme, price: &Entity<PriceCheck>, on: bool, text: &str) -> AnyElement {
    let price = price.clone();
    div()
        .id("qual-base")
        .flex()
        .justify_center()
        .items_center()
        .gap_2()
        .px_2()
        .py_0p5()
        .cursor_pointer()
        .on_click(move |_ev, _window, app| {
            price.update(app, |pc, cx| pc.toggle_quality(cx));
        })
        .child(checkbox(th, on, None::<SharedString>))
        .child(
            div()
                .font_family(FONT)
                .text_size(px(13.0))
                .text_color(if on { th.fg_0 } else { th.ramp_2 })
                .child(text.to_string()),
        )
        .into_any_element()
}

/// É uma "stat base" (bloco centrado em cima = só os TOTAIS já calculados do
/// item: Armour/Evasion/ES/Quality/dano-arma) vs um mod (à esquerda). Os mods
/// "% increased Armour…" NÃO entram aqui (são mods, não a base) — por isso usa
/// `property.*`/Quality/props-de-arma, nunca `is_local_defence` (que apanha os
/// "increased").
fn is_base_stat(m: &core::price_check::parser::ModLine) -> bool {
    m.stat_id
        .as_deref()
        .is_some_and(|s| s.starts_with("property."))
        || m.text.starts_with("Quality")
        || is_weapon_prop(&m.text)
}

/// Propriedade de arma (tratada no bloco de DPS, não como mod nem base genérico).
fn is_weapon_prop(text: &str) -> bool {
    const PROPS: [&str; 6] = [
        "Physical Damage",
        "Elemental Damage",
        "Chaos Damage",
        "Attacks per Second",
        "Critical",
        "Weapon Range",
    ];
    PROPS.iter().any(|p| text.starts_with(p))
}

/// Linha de dano da arma (centrada): "Physical Damage: 16-64" + "(pDPS)" em cor
/// muted à frente (stat informativo, não chama a atenção).
fn damage_row(th: &Theme, text: &str, dps: f64) -> AnyElement {
    div()
        .flex()
        .justify_center()
        .items_center()
        .gap_2()
        .px_2()
        .py_0p5()
        .child(
            div()
                .font_family(FONT)
                .text_size(px(13.0))
                .text_color(th.fg_0)
                .child(text.to_string()),
        )
        .child(
            div()
                .font_family(FONT)
                .text_size(px(12.0))
                .text_color(th.ramp_3)
                .child(format!("({})", fmt_short(dps))),
        )
        .into_any_element()
}

/// Card do item no estilo tooltip do jogo/PoB. Ordem: stats base (centrados) ·
/// requirements · sockets · mods (à esquerda). `deltas` inline vs equipado.
fn item_hover_card(
    th: &Theme,
    item: &ParsedItem,
    cmp: Option<&core::gamedata::EquippedCompare>,
    price: &Entity<PriceCheck>,
    pc: &PriceCheck,
) -> AnyElement {
    let base = item.base_type.clone().unwrap_or_default();
    // Header estilo tooltip do jogo: nome + "base · classe · iLvl" TODO na cor da
    // raridade, sobre um fundo tingido da raridade (escuro). iLvl vai aqui (tira
    // a linha "Item Level:" separada).
    let rc = th.rarity(&item.rarity);
    let mut sub = rc;
    sub.a = 0.72; // subtitle: raridade esbatida
                  // Campos de topo como CHIPS clicáveis: base e iLvl ligam/desligam se entram
                  // na pesquisa (clicar off = não restringe por isso → resultados mais largos).
                  // Classe e raridade ficam em texto por agora (toggle vem a seguir).
    let mut subtitle = div()
        .flex()
        .items_center()
        .gap_1()
        .text_size(px(11.0))
        .text_color(sub);
    if !base.is_empty() {
        subtitle = subtitle.child(top_chip(
            th,
            price,
            "base-chip",
            base,
            pc.base_on,
            PriceCheck::toggle_base,
        ));
    }
    subtitle = subtitle.child(top_chip(
        th,
        price,
        "class-chip",
        item.item_class.clone(),
        pc.class_on,
        PriceCheck::toggle_class,
    ));
    if !item.rarity.is_empty() {
        subtitle = subtitle
            .child(div().child("·"))
            .child(div().child(item.rarity.clone()));
    }
    if let Some(ilvl) = item.item_level {
        subtitle = subtitle.child(top_chip(
            th,
            price,
            "ilvl-chip",
            format!("iLvl {ilvl}"),
            pc.ilvl_on,
            PriceCheck::toggle_ilvl,
        ));
    }
    let hdr = card_header(rc, &item.name, Some(subtitle.into_any_element()));

    // Requirements numa linha. Tuplas owned mantidas vivas no scope.
    let req_pairs: Vec<(String, String)> = item
        .requirements
        .iter()
        .map(|r| match r.split_once(':') {
            Some((k, v)) => (k.trim().to_string(), v.trim().to_string()),
            None => (r.trim().to_string(), String::new()),
        })
        .collect();
    let req_refs: Vec<(&str, &str)> = req_pairs
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    let reqs_el = if req_refs.is_empty() {
        None
    } else {
        Some(requirements_line(th, &req_refs).into_any_element())
    };

    // Sockets / links
    let sock_groups: Vec<Vec<SocketColor>> = item
        .socket_groups
        .iter()
        .map(|g| g.iter().map(|c| socket_color(c)).collect())
        .collect();
    let sock_refs: Vec<&[SocketColor]> = sock_groups.iter().map(|g| g.as_slice()).collect();
    let socks_el = if sock_refs.is_empty() {
        None
    } else {
        Some(socket_display(th, &sock_refs).into_any_element())
    };

    // Divide as linhas: STATS BASE (DPS/Armour/Evasion/ES/Quality → bloco
    // centrado em cima) vs MODS (explícitos/implícitos → alinhados à esquerda).
    let mut base_rows: Vec<AnyElement> = Vec::new();
    let mut mod_rows: Vec<AnyElement> = Vec::new();

    // Bloco de DPS da arma: a linha de dano físico mostra o pDPS entre parênteses
    // (muted, só informativo); a de dano elemental mostra o eDPS; e por fim a
    // soma "DPS: …". Depois crit / velocidade / alcance (texto cru). Só p/ armas.
    if let Some((pdps, edps)) = core::gamedata::weapon_dps(item) {
        if let Some(m) = item
            .mods
            .iter()
            .find(|m| m.text.starts_with("Physical Damage"))
        {
            base_rows.push(damage_row(th, &m.text, pdps));
        }
        if edps > 0.0 {
            if let Some(m) = item
                .mods
                .iter()
                .find(|m| m.text.starts_with("Elemental Damage"))
            {
                base_rows.push(damage_row(th, &m.text, edps));
            }
        }
        let total = pdps + edps;
        let dps_delta = cmp.and_then(|c| line_delta(c, "property.dps", total));
        base_rows.push(base_stat_row(
            th,
            None,
            &format!("DPS: {}", fmt_short(total)),
            dps_delta,
        ));
        // Crit / Velocidade / Alcance vão para o bloco de Weapon Filters (abaixo),
        // onde são pesquisáveis.
    }

    // Separa base (topo centrado) de mods (em baixo, à esquerda, agrupados).
    let mut mod_items: Vec<(usize, &core::price_check::parser::ModLine)> = Vec::new();
    for (i, m) in item.mods.iter().enumerate() {
        // Props de arma já foram tratadas no bloco de DPS acima.
        if is_weapon_prop(&m.text) {
            continue;
        }
        if is_base_stat(m) {
            // Qualidade = filtro próprio (checkbox) em vez de stat.
            if m.text.starts_with("Quality") {
                base_rows.push(quality_filter_row(th, price, pc.quality_on, &m.text));
                continue;
            }
            let delta = match (cmp, &m.stat_id, m.value) {
                (Some(c), Some(sid), Some(nv)) if !is_local_defence(&m.text) => {
                    line_delta(c, sid, nv)
                }
                _ => None,
            };
            let sel = m
                .stat_id
                .is_some()
                .then_some((price, i, pc.stat_modes.get(&i).copied()));
            base_rows.push(base_stat_row(th, sel, &m.text, delta));
        } else {
            mod_items.push((i, m));
        }
    }

    // Agrupa mods consecutivos do mesmo affix (mesmo `group`) → um só checkbox.
    let mut groups: Vec<Vec<(usize, &core::price_check::parser::ModLine)>> = Vec::new();
    for (i, m) in mod_items {
        match (m.group, groups.last_mut()) {
            (Some(g), Some(last)) if last[0].1.group == Some(g) => last.push((i, m)),
            _ => groups.push(vec![(i, m)]),
        }
    }
    for group in &groups {
        if group.len() == 1 {
            let (i, m) = group[0];
            let value = m.value.map(fmt_num).unwrap_or_default();
            // LOCAL → item-vs-item; GLOBAL → impacto na personagem (resolvido em
            // start_delta via item_line_deltas). Defesa local / dano-DoT = sem chip.
            let delta = pc.delta_load.line_delta_at(i);
            let sel = m
                .stat_id
                .is_some()
                .then_some((price, i, pc.stat_modes.get(&i).copied()));
            mod_rows.push(mod_row(
                th,
                sel,
                pc.mod_inputs.get(&i),
                &m.text,
                &value,
                m.value.unwrap_or(0.0),
                delta,
            ));
        } else {
            mod_rows.push(mod_group_block(th, price, pc, group));
        }
    }

    // Weapon Filters (pesquisáveis: DPS/pDPS/eDPS/APS/Crit) — como o painel do
    // jogo. Só p/ armas. Valores pré-preenchidos do item.
    let mut weapon_rows: Vec<AnyElement> = Vec::new();
    if let Some((pdps, edps)) = core::gamedata::weapon_dps(item) {
        let wf = |f: &'static str| pc.weapon_filters.get(f).copied();
        weapon_rows.push(weapon_filter_row(
            th,
            price,
            "dps",
            "DPS",
            pdps + edps,
            wf("dps"),
        ));
        if pdps > 0.0 {
            weapon_rows.push(weapon_filter_row(
                th,
                price,
                "pdps",
                "Physical DPS",
                pdps,
                wf("pdps"),
            ));
        }
        if edps > 0.0 {
            weapon_rows.push(weapon_filter_row(
                th,
                price,
                "edps",
                "Elemental DPS",
                edps,
                wf("edps"),
            ));
        }
        if let Some(aps) = item.attacks_per_second {
            weapon_rows.push(weapon_filter_row(
                th,
                price,
                "aps",
                "Attacks per Second",
                aps,
                wf("aps"),
            ));
        }
        if let Some(crit) = item.crit_chance {
            weapon_rows.push(weapon_filter_row(
                th,
                price,
                "crit",
                "Critical Chance",
                crit,
                wf("crit"),
            ));
        }
    }

    // Montagem: header · [stats base] sep · [weapon filters] sep · [requirements
    // centrados] sep · [sockets + filtros] sep · mods (agrupados, word-wrap).
    let mut card = card_frame(rc, CARD_W).child(hdr);
    if !base_rows.is_empty() {
        card = card
            .child(div().flex().flex_col().py_1().children(base_rows))
            .child(sep(th));
    }
    if !weapon_rows.is_empty() {
        card = card
            .child(div().flex().flex_col().py_1().children(weapon_rows))
            .child(sep(th));
    }
    if let Some(r) = reqs_el {
        card = card
            .child(div().flex().justify_center().w_full().child(r))
            .child(sep(th));
    }
    if let Some(s) = socks_el {
        let mut sock_block = div()
            .flex()
            .flex_col()
            .gap_1()
            .py_1()
            .child(div().flex().justify_center().w_full().child(s));
        if item.socket_count > 0 {
            sock_block = sock_block.child(socket_filter_row(
                th,
                price,
                "sockf",
                "Sockets",
                item.socket_count,
                pc.sockets_sel,
                PriceCheck::toggle_sockets,
                PriceCheck::set_sockets_mode,
            ));
        }
        if item.link_count > 1 {
            sock_block = sock_block.child(socket_filter_row(
                th,
                price,
                "linkf",
                "Links",
                item.link_count,
                pc.links_sel,
                PriceCheck::toggle_links,
                PriceCheck::set_links_mode,
            ));
        }
        card = card.child(sock_block).child(sep(th));
    }
    card.children(mod_rows).into_any_element()
}

/// Card compacto do item de UM seller do Trade (p/ o tooltip ao passar o rato
/// num preço). Usa os mods/propriedades que o `trade.rs` agora traz na listing.
fn seller_card(th: &Theme, l: &core::price_check::trade::PriceListing, gem: bool) -> AnyElement {
    // Mesmo chrome do card do item (header tingido, borda cor-da-raridade, props
    // + mods azuis). `gem` = pesquisámos uma gem → cor-gem (igual ao card da gem
    // no price-check); senão assume rare (resultados são quase sempre rares).
    let rc = if gem { th.c_gem } else { th.c_rare };
    let name = if l.item_name.is_empty() {
        l.item_type_line.clone()
    } else {
        l.item_name.clone()
    };
    let subtitle = (!l.item_type_line.is_empty() && !l.item_name.is_empty()).then(|| {
        let mut s = rc;
        s.a = 0.72;
        div()
            .text_size(px(11.0))
            .text_color(s)
            .child(l.item_type_line.clone())
            .into_any_element()
    });
    let mut card = card_frame(rc, 320.0).child(card_header(rc, &name, subtitle));
    // Propriedades (Armour/Evasion/ES/DPS/Quality…).
    if !l.properties.is_empty() {
        let mut block = div().flex().flex_col().py_1();
        for (pname, val) in &l.properties {
            block = block.child(prop_row(th, pname, val));
        }
        card = card.child(block).child(sep(th));
    }
    // Mods (implícitos + explícitos) azuis, como no card do item.
    for m in l.implicit_mods.iter().chain(l.explicit_mods.iter()) {
        card = card.child(
            div()
                .px_3()
                .py_0p5()
                .text_color(th.c_magic)
                .text_size(px(12.0))
                .child(m.clone()),
        );
    }
    card.into_any_element()
}


/// Tooltip do botão «Mostrar power».
struct TreePowerTip {
    th: Theme,
}

impl Render for TreePowerTip {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .bg(self.th.bg_0)
            .border_1()
            .border_color(self.th.line_2)
            .rounded_xs()
            .px_2()
            .py_1()
            .max_w(px(280.0))
            .text_size(px(11.0))
            .text_color(self.th.fg_0)
            .font_family(FONT)
            .child(
                ui::t("Highlights nodes by DPS change if allocated/removed"),
            )
    }
}

/// View do tooltip de seller (o `.tooltip()` do gpui precisa de uma AnyView).
struct SellerTooltip {
    theme: Theme,
    listing: core::price_check::trade::PriceListing,
    gem: bool,
}

impl Render for SellerTooltip {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        seller_card(&self.theme, &self.listing, self.gem)
    }
}

/// Data/hora de listagem sem segundos: "2026-11-15T17:16:41Z" → "2026-11-15 17:16".
fn fmt_listed(s: &str) -> String {
    s.get(..16).unwrap_or(s).replace('T', " ")
}

/// Quality (ex. "+20%") das propriedades da listing → u32.
fn listing_quality(l: &core::price_check::trade::PriceListing) -> Option<u32> {
    l.properties
        .iter()
        .find(|(n, _)| n == "Quality")
        .and_then(|(_, v)| {
            v.chars()
                .filter(|c| c.is_ascii_digit())
                .collect::<String>()
                .parse()
                .ok()
        })
}

/// Resultados da pesquisa no Trade (partilhado principal + overlay).
fn trade_results(th: &Theme, trade_load: &TradeLoad, gem: bool) -> AnyElement {
    match trade_load {
        TradeLoad::Idle => div()
            .text_color(th.ramp_3)
            .font_family(FONT)
            .text_size(px(11.0))
            .child(ui::t("No search yet."))
            .into_any_element(),
        TradeLoad::Loading => spinner(th, Some(ui::t("Searching Trade…"))).into_any_element(),
        TradeLoad::Err(e) => div()
            .text_color(th.bad)
            .font_family(FONT)
            .text_size(px(11.0))
            .child(ui::i18n::tr(e))
            .into_any_element(),
        TradeLoad::Done(ts) => {
            let listings = &ts.listings;
            // Linha de topo: contagem + botão "Abrir no site" (mesma pesquisa no
            // pathofexile.com/trade) — p/ inspecionar/depurar porque devolve X.
            let mut head = div().flex().items_center().gap_2().child(
                div()
                    .text_color(th.ramp_2)
                    .font_family(FONT)
                    .text_size(px(12.0))
                    .child(ui::tf("Results ({})", &[&listings.len()])),
            );
            if let Some(url) = ts.web_url.clone() {
                head = head.child(
                    div()
                        .id("open-trade-site")
                        .px_2()
                        .py_0p5()
                        .rounded_xs()
                        .bg(th.bg_2)
                        .border_1()
                        .border_color(th.line_2)
                        .text_color(th.fg_0)
                        .font_family(FONT)
                        .text_size(px(11.0))
                        .cursor_pointer()
                        .hover(|s| s.bg(th.surface_hover))
                        .on_click(move |_ev, _window, _app| {
                            let _ = std::process::Command::new("xdg-open").arg(&url).spawn();
                        })
                        .child(ui::t("🔗 Open on the site")),
                );
            }
            let mut col = div().flex().flex_col().gap_1().child(head);
            for (i, l) in listings.iter().take(12).enumerate() {
                let row = price_row(
                    th,
                    currency_amount(th, l.amount, &l.currency),
                    l.ilvl.unwrap_or(0),
                    listing_quality(l),
                    "", // nome do seller não é útil → não mostra (encurta a row)
                    &fmt_listed(&l.listed_at),
                );
                // Hover no preço → tooltip com o item do seller (gpui .tooltip).
                let th2 = th.clone();
                let l2 = l.clone();
                col = col.child(
                    div()
                        .id(("price", i))
                        .tooltip(move |_window, cx| {
                            cx.new(|_| SellerTooltip {
                                theme: th2.clone(),
                                listing: l2.clone(),
                                gem,
                            })
                            .into()
                        })
                        .child(row),
                );
            }
            col.into_any_element()
        }
    }
}

/// Linha chave→valor colorido (usada no card extra do delta).
fn kv_row(th: &Theme, label: String, value: String, color: gpui::Hsla) -> impl IntoElement {
    div()
        .flex()
        .justify_between()
        .gap_2()
        .font_family(FONT)
        .child(div().text_color(th.ramp_2).text_size(px(12.0)).child(label))
        .child(div().text_color(color).text_size(px(12.0)).child(value))
}

/// Cabeçalho de sub-secção dentro do card extra.
fn extra_head(th: &Theme, text: String) -> impl IntoElement {
    div()
        .text_color(th.ramp_3)
        .font_family(FONT)
        .text_size(px(11.0))
        .child(text)
}

/// UM card extra abaixo do item (partilhado principal + overlay), com DUAS
/// sub-secções diferenciadas por cor: **perdas vs equipado** (stats que o
/// equipado tem e o novo não → vermelho) e **impacto na build** (recalc global,
/// ganho verde / perda vermelho). None quando não há nada a mostrar.
fn delta_extra(th: &Theme, delta: &DeltaLoad, item: &Option<ParsedItem>) -> Option<AnyElement> {
    match delta {
        DeltaLoad::Idle => None,
        DeltaLoad::Computing => {
            Some(spinner(th, Some(ui::t("Calculating delta vs equipped…"))).into_any_element())
        }
        DeltaLoad::Err(e) => Some(
            div()
                .text_color(th.bad)
                .font_family(FONT)
                .text_size(px(11.0))
                .child(format!("delta: {}", ui::i18n::tr(e)))
                .into_any_element(),
        ),
        DeltaLoad::Done(d) => {
            let mut card = div()
                .flex()
                .flex_col()
                .gap_1()
                .w(px(CARD_W)) // mesma largura que o card do item
                .bg(tip_bg())
                .border_1()
                .border_color(th.line_2)
                .rounded_md()
                .px_2()
                .py_1p5();
            let mut any = false;

            // --- Perdas vs equipado ---
            if let (Some(cmp), Some(it)) = (d.local.as_ref(), item.as_ref()) {
                let new_ids: std::collections::HashSet<&str> = it
                    .mods
                    .iter()
                    .filter_map(|m| m.stat_id.as_deref())
                    .collect();
                let is_weapon_dps =
                    |id: &str| matches!(id, "property.pdps" | "property.edps" | "property.dps");
                let leftovers: Vec<&(String, core::gamedata::EquippedStat)> = cmp
                    .stats
                    .iter()
                    .filter(|(id, s)| {
                        !new_ids.contains(id.as_str())
                            && !is_local_defence(&s.text)
                            && !is_weapon_dps(id)
                    })
                    .collect();
                if !leftovers.is_empty() {
                    let replaced = cmp
                        .replaced_item
                        .clone()
                        .unwrap_or_else(|| cmp.slot_label.clone());
                    card = card.child(extra_head(
                        th,
                        ui::tf("vs {} — {}", &[&cmp.character, &replaced]),
                    ));
                    for (_, s) in leftovers {
                        card = card.child(kv_row(
                            th,
                            s.text.clone(),
                            format!("-{}", fmt_short(s.value)),
                            th.bad,
                        ));
                    }
                    any = true;
                }
            }

            // --- Impacto na build (recalc global) ---
            // Só stats relevantes e com label claro (whitelist), sem duplicados
            // (ex. evita dois "DPS": fica só o headline CombinedDPS). O resto dos
            // stats internos (MainHandPhysical, AverageHit, StunThreshold…) não
            // entra — é ruído p/ o utilizador.
            if let Some(b) = d.build.as_ref() {
                let mut seen: std::collections::HashSet<&'static str> = Default::default();
                let rows: Vec<(&'static str, &core::calc::StatDelta)> = b
                    .deltas
                    .iter()
                    .filter_map(|s| build_stat_display(&s.stat).map(|lbl| (lbl, s)))
                    .filter(|(lbl, _)| seen.insert(lbl))
                    .collect();
                if !rows.is_empty() {
                    if any {
                        card = card.child(div().h(px(4.0))); // espaço entre as duas
                    }
                    card = card.child(extra_head(
                        th,
                        ui::tf("build impact — {}", &[&b.character]),
                    ));
                    for (label, sd) in rows {
                        let color = if sd.delta > 0.0 {
                            th.ok
                        } else if sd.delta < 0.0 {
                            th.bad
                        } else {
                            th.ramp_3
                        };
                        let sign = if sd.delta > 0.0 { "+" } else { "" };
                        let pct = if sd.pct.is_finite() && sd.pct != 0.0 {
                            format!(" ({sign}{:.1}%)", sd.pct)
                        } else {
                            String::new()
                        };
                        card = card.child(kv_row(
                            th,
                            label.to_string(),
                            format!("{sign}{}{pct}", fmt_short(sd.delta)),
                            color,
                        ));
                    }
                    any = true;
                }
            }

            any.then(|| card.into_any_element())
        }
    }
}

/// Stats já mostrados LOCALMENTE (inline no card ou nas sobras) — não se repetem
/// no "impacto na build". Defesa base (armour/evasion) + resists e move speed e
/// atributos são ADITIVOS → o delta a nível-build é igual ao local = redundante.
/// Fica só o emergente/global (DPS, dano, DoT, EHP, vida, stun…).
fn is_local_defence_stat(stat: &str) -> bool {
    matches!(stat, "Armour" | "Evasion" | "Str" | "Dex" | "Int")
        || stat.contains("Resist")
        || stat.contains("MovementSpeed")
}

/// Whitelist dos stats do recalc da build que vale a pena mostrar no "impacto na
/// build", com label PT claro. `None` = stat interno/ruído (não mostra). Mantém
/// só o headline de cada tipo (ex. CombinedDPS como "DPS total") → sem dois
/// "DPS". A ordem de aparição segue a dos deltas (já ordenados por ganho).
fn build_stat_display(stat: &str) -> Option<&'static str> {
    Some(match stat {
        "CombinedDPS" => ui::t("Total DPS"),
        "EffectiveDPS" => ui::t("Effective DPS"),
        "TotalDot" => ui::t("Damage over time (DoT)"),
        "TotalEHP" => "EHP",
        "Life" => ui::t("Life"),
        "EnergyShield" => ui::t("Energy shield"),
        "Mana" => "Mana",
        "Spirit" => ui::t("Spirit"),
        _ => return None,
    })
}

/// Janela OVERLAY do price-check: PopUp (override-redirect no X11 → sempre no
/// topo sobre o jogo, sem decoração, fora da taskbar). Mostra o item como hover
/// + botão/resultados de Trade. Fundo transparente: só o card é visível.
struct OverlayView {
    price: Entity<PriceCheck>,
    /// Partilhado com o clipboard-watcher: true enquanto o rato está sobre o
    /// card → o auto-hide pausa (dá tempo de ler/clicar).
    hovered: Arc<AtomicBool>,
    /// Tab por baixo do item: false = impacto na build (comparação), true =
    /// pesquisa de Trade. O item + mods ficam sempre visíveis em cima.
    show_trades: bool,
}

impl OverlayView {
    fn new(price: Entity<PriceCheck>, hovered: Arc<AtomicBool>, cx: &mut Context<Self>) -> Self {
        // Repinta sempre que o estado partilhado muda (novo item do clipboard,
        // resultados do Trade…).
        cx.observe(&price, |_, _, cx| cx.notify()).detach();
        Self {
            price,
            hovered,
            show_trades: false,
        }
    }
}

impl Render for OverlayView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let show_trades = self.show_trades;
        // Partes que dependem do pc num bloco: `read(cx)` prende cx e as tabs
        // abaixo precisam de cx.listener (mutável). th clonado p/ não manter o
        // empréstimo. O item+mods ficam sempre visíveis (card); a tab só troca
        // o que vem por baixo: Impacto na build (delta/comparação) ou Trade.
        let (th, card, impact_el, trade_el) = {
            let pc = self.price.read(cx);
            let th = pc.theme.clone();
            let cmp = pc.delta_load.compare();
            let card = item_hover_body(&th, &pc.item, &pc.parse_error, cmp, &self.price, pc)
                .into_any_element();
            let impact_el =
                delta_extra(&th, &pc.delta_load, &pc.item).map(|d| d.into_any_element());
            let mut t = div().flex().flex_col().gap_2().w(px(CARD_W));
            if let Some(item) = pc.item.clone() {
                t = t.child(trade_search_button(
                    &th,
                    &self.price,
                    item,
                    pc.filters_dirty,
                ));
            }
            let trade_el = t
                .child(trade_results(
                    &th,
                    &pc.trade_load,
                    pc.item.as_ref().is_some_and(|it| is_gem(&it.item_class)),
                ))
                .into_any_element();
            (th, card, impact_el, trade_el)
        };

        let tab = |label: &'static str,
                   active: bool,
                   to_trades: bool,
                   th: &Theme,
                   cx: &mut Context<Self>| {
            let (bg, fg, bc) = if active {
                (th.bg_2, th.fg_0, th.focus)
            } else {
                (th.bg_0, th.ramp_2, th.line_0)
            };
            div()
                .id(SharedString::from(format!("ov-tab-{label}")))
                .px_3()
                .py_1p5()
                .rounded_xs()
                .border_b_2()
                .border_color(bc)
                .bg(bg)
                .text_color(fg)
                .font_family(FONT)
                .text_size(px(12.0))
                .cursor_pointer()
                .hover(|s| s.text_color(th.fg_0))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.show_trades = to_trades;
                    cx.notify();
                }))
                .child(label.to_string())
        };
        let tabs = div()
            .flex()
            .gap_2()
            .child(tab("Trade", show_trades, true, &th, cx))
            .child(tab(ui::t("Impact"), !show_trades, false, &th, cx));

        let content = if show_trades {
            trade_el
        } else {
            impact_el.unwrap_or_else(|| {
                div()
                    .px_2()
                    .py_1()
                    .text_color(th.ramp_2)
                    .text_size(px(12.0))
                    .child(ui::t("No active build to compare."))
                    .into_any_element()
            })
        };

        let col = div()
            .flex()
            .flex_col()
            .gap_2()
            .w(px(CARD_W))
            .child(card)
            .child(tabs)
            .child(
                div()
                    .id("ov-content")
                    .max_h(px(360.0))
                    .overflow_y_scroll()
                    .child(content),
            );
        let th = &th;

        // Botão ✕ p/ fechar o float à mão (o auto-hide pausa enquanto o rato está
        // em cima, por isso é preciso um fecho manual). Fecha a janela do overlay;
        // o clipboard-watcher deteta e reabre no próximo item copiado.
        let close_btn = div()
            .id("overlay-close")
            .absolute()
            .top(px(6.0))
            .right(px(6.0))
            .w(px(24.0))
            .h(px(24.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded_sm()
            .bg(th.bg_2)
            .border_1()
            .border_color(th.line_2)
            .text_color(th.fg_0)
            .font_family(FONT)
            .cursor_pointer()
            .hover(|s| s.bg(th.bad).text_color(th.panel_bg))
            .on_click(cx.listener(|_this, _, window, _cx| {
                window.remove_window();
            }))
            .child("✕");

        // Raiz transparente (sem bg): só o card desenha fundo → flutua limpo
        // sobre o jogo. on_hover marca o estado partilhado p/ pausar o auto-hide.
        let hov = self.hovered.clone();
        div()
            .id("overlay-root")
            .relative()
            .p_2()
            .on_hover(move |is_hovered, _window, _app| {
                hov.store(*is_hovered, Ordering::Relaxed);
            })
            .child(col)
            .child(close_btn)
    }
}

/// Thread que ouve mudanças de posse da seleção CLIPBOARD (X11 XFIXES) e sobe um
/// contador a cada evento = "foi copiado agora", mesmo que o texto seja igual.
/// O clipboard-watcher lê este contador p/ re-disparar o price-check no mesmo
/// item. Best-effort: se o XFIXES/X11 falhar (ex. Wayland nativo), a thread sai
/// e o contador fica a 0 → o watcher cai no dedup de texto.
fn spawn_clipboard_monitor() -> Arc<AtomicU64> {
    let counter = Arc::new(AtomicU64::new(0));
    let out = counter.clone();
    std::thread::spawn(move || {
        if let Err(e) = run_clipboard_monitor(&counter) {
            eprintln!("[xfixes] monitor de clipboard falhou (fallback p/ dedup de texto): {e}");
        }
    });
    out
}

fn run_clipboard_monitor(counter: &AtomicU64) -> Result<(), Box<dyn std::error::Error>> {
    use x11rb::connection::Connection;
    use x11rb::protocol::xfixes::{ConnectionExt as XfixesExt, SelectionEventMask};
    use x11rb::protocol::xproto::ConnectionExt as XprotoExt;
    use x11rb::protocol::Event;

    let (conn, screen_num) = x11rb::connect(None)?;
    // query_version ativa a extensão (obrigatório antes de a usar).
    conn.xfixes_query_version(5, 0)?.reply()?;
    let root = conn.setup().roots[screen_num].root;
    let clipboard = conn.intern_atom(false, b"CLIPBOARD")?.reply()?.atom;
    conn.xfixes_select_selection_input(root, clipboard, SelectionEventMask::SET_SELECTION_OWNER)?;
    conn.flush()?;
    loop {
        if let Event::XfixesSelectionNotify(_) = conn.wait_for_event()? {
            counter.fetch_add(1, Ordering::Relaxed);
        }
    }
}

fn socket_color(c: &str) -> SocketColor {
    match c.to_ascii_uppercase().as_str() {
        "R" => SocketColor::Red,
        "G" => SocketColor::Green,
        "B" => SocketColor::Blue,
        "A" => SocketColor::Abyss,
        _ => SocketColor::White,
    }
}

fn fmt_num(v: f64) -> String {
    if v.fract() == 0.0 {
        format!("{}", v as i64)
    } else {
        format!("{v}")
    }
}

/// WindowOptions da janela OVERLAY: PopUp → no backend X11 do gpui vira
/// override-redirect + `_NET_WM_WINDOW_TYPE_NOTIFICATION` = SEMPRE no topo sobre
/// o jogo, sem decoração WM, fora da taskbar, não rouba foco (igual a
/// always_on_top+decorations(false)+skip_taskbar da app Tauri). Fundo
/// transparente (só o card desenha). Posição = centrada sobre a janela do jogo.
fn overlay_window_options(app: &App) -> WindowOptions {
    // Vertical (card em cima, Trade por baixo) → mais estreito e mais alto.
    let ov_size = size(px(CARD_W + 40.0), px(820.0));
    let screen = app.primary_display().map(|d| d.bounds()).unwrap_or(Bounds {
        origin: gpui::Point {
            x: px(0.0),
            y: px(0.0),
        },
        size: size(px(1920.0), px(1080.0)),
    });
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(overlay_bounds_over_game(
            ov_size, screen,
        ))),
        window_decorations: Some(WindowDecorations::Client),
        window_background: WindowBackgroundAppearance::Transparent,
        kind: WindowKind::PopUp,
        focus: false,
        show: true,
        is_resizable: false,
        app_id: Some("exilepanel-gpui-overlay".into()),
        ..Default::default()
    }
}

/// Bounds do overlay: centrado SOBRE a janela do jogo (xdotool), senão no centro
/// do monitor esquerdo. Evita cair na junção dos 2 monitores (XWayland = 1 ecrã X).
fn overlay_bounds_over_game(
    ov: gpui::Size<gpui::Pixels>,
    screen: Bounds<gpui::Pixels>,
) -> Bounds<gpui::Pixels> {
    let sx = f32::from(screen.origin.x);
    let sy = f32::from(screen.origin.y);
    let sw = f32::from(screen.size.width);
    let sh = f32::from(screen.size.height);
    let w = f32::from(ov.width);
    let h = f32::from(ov.height);
    let (cx, cy) = game_window_center().unwrap_or_else(|| {
        // Sem jogo: centro do monitor esquerdo (assume 2 monitores iguais se >3000px).
        let mon_w = if sw >= 3000.0 { sw / 2.0 } else { sw };
        (sx + mon_w / 2.0, sy + sh / 2.0)
    });
    // Ajuste fino da posição horizontal do overlay (pedido do user). Negativo =
    // esquerda. -70→-50; tapava o painel do stash → mover à direita: -50→-10.
    const SHIFT_X: f32 = -10.0;
    Bounds {
        origin: gpui::Point {
            x: px(cx - w / 2.0 + SHIFT_X),
            y: px(cy - h / 2.0),
        },
        size: ov,
    }
}

/// Centro da janela do jogo (X,Y,W,H via `xdotool`), em coordenadas do ecrã X.
fn game_window_center() -> Option<(f32, f32)> {
    let out = std::process::Command::new("xdotool")
        .args([
            "search",
            "--name",
            "Path of Exile",
            "getwindowgeometry",
            "--shell",
        ])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8_lossy(&out.stdout);
    let (mut x, mut y, mut w, mut h) = (None, None, None, None);
    for line in s.lines() {
        if let Some(v) = line.strip_prefix("X=") {
            if x.is_none() {
                x = v.trim().parse::<f32>().ok();
            }
        } else if let Some(v) = line.strip_prefix("Y=") {
            if y.is_none() {
                y = v.trim().parse::<f32>().ok();
            }
        } else if let Some(v) = line.strip_prefix("WIDTH=") {
            if w.is_none() {
                w = v.trim().parse::<f32>().ok();
            }
        } else if let Some(v) = line.strip_prefix("HEIGHT=") {
            if h.is_none() {
                h = v.trim().parse::<f32>().ok();
            }
        }
    }
    Some((x? + w? / 2.0, y? + h? / 2.0))
}

fn main() {
    crate::perf::init();
    ui::i18n::set_language(&auth::settings().language);
    for (game, version) in &auth::settings().tree_versions {
        core::gamedata::set_tree_version_choice(game, Some(version));
    }
    application().run(|cx: &mut App| {
        let _startup = crate::perf::span("app.init");
        if let Err(e) = cx.text_system().add_fonts(vec![Cow::Borrowed(FONTIN)]) {
            eprintln!("falha a carregar Fontin: {e:#}");
        }
        // Estado do price-check PARTILHADO entre a janela principal (tab 0) e a
        // janela overlay. Um só clipboard-watcher alimenta ambas.
        let theme = Theme::by_name(&auth::theme_name());
        // Tema ativo global: os componentes de ui leem-no em cada render.
        Theme::install(theme.clone(), cx);
        let price = cx.new(|_| PriceCheck::new(theme));

        // Personagem ativa no arranque = última build aberta (ecrã Builds). Se
        // houver, a app abre logo nessa personagem (tab Personagens); senão
        // arranca no Price Check. Substitui o antigo hardcode ChillieBlock.
        let recent = crate::perf::time("app.most_recent_build", || {
            core::db::open_file(auth::user_db_path())
                .ok()
                .and_then(|conn| most_recent_build(&conn, &auth::game()))
        });
        if let Some(name) = &recent {
            price.update(cx, |pc, _| pc.active_char = Some(name.clone()));
        }
        // Com build recente → abre na Personagens (overview); senão na Builds.
        let initial_tab = if recent.is_some() {
            nav_index("Personagens")
        } else {
            nav_index("Builds")
        };
        // Dev: abrir directamente num ecrã (ex. EXILEPANEL_START_TAB=Gems) p/
        // reproduzir crashes de render sem clicar.
        let initial_tab = std::env::var("EXILEPANEL_START_TAB")
            .ok()
            .map(|t| nav_index(&t))
            .unwrap_or(initial_tab);

        // Janela PRINCIPAL: barra de título do SO (movível, não some no alt-tab),
        // Janela principal opaca (feedback do Fábio); o overlay do price-check
        // continua transparente (overlay_window_options).
        let bounds = Bounds::centered(None, size(px(940.0), px(660.0)), cx);
        let price_main = price.clone();
        let main_window = cx
            .open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    window_decorations: Some(WindowDecorations::Server),
                    window_background: WindowBackgroundAppearance::Opaque,
                    kind: WindowKind::Normal,
                    focus: true,
                    show: true,
                    is_resizable: true,
                    app_id: Some("exilepanel-gpui".into()),
                    icon: crate::brand_icon::window_icon(),
                    ..Default::default()
                },
                |_, cx| {
                    cx.new(|cx| {
                        // A janela principal repinta quando o estado partilhado muda
                        // (novo item do clipboard, resultados do Trade).
                        cx.observe(&price_main, |_, _, cx| cx.notify()).detach();
                        ExileApp::new(price_main, initial_tab)
                    })
                },
            )
            .unwrap();
        // Fechar a janela PRINCIPAL mata a app toda (senão o overlay PopUp —
        // override-redirect, sem botão de fechar — fica órfão no ecrã).
        let main_id = main_window.window_id();
        cx.on_window_closed(move |cx, id| {
            if id == main_id {
                cx.quit();
            }
        })
        .detach();

        // O overlay NÃO abre ao arranque — é o clipboard-watcher que o abre ao
        // copiar um item (sobre o jogo) e o fecha passado o timeout. Assim, entre
        // price-checks não há janela a tapar o jogo nem a apanhar cliques.
        price.update(cx, |pc, cx| pc.start_clipboard_watch(cx));

        cx.activate(true);
    });
}

/// Dono dum scan de upgrades: jogo + personagem.
fn upgrades_owner_key(game: &str, name: &str) -> String {
    format!("{game}:{name}")
}

/// Origem dos dados de um nó numa árvore feita à mão (tooltip / listas).
fn tree_data_label(d: &core::tree_id_map::NodeInfo) -> String {
    if d.manually_edited {
        return ui::t("Filled in by hand (Admin)").to_string();
    }
    match d.source.as_str() {
        "placeholder" => ui::t("Placeholder: no official data yet (position from the 1.0 planner)").to_string(),
        "same_cluster_prev" => ui::t("Copied from an identical cluster of the previous tree — to confirm").to_string(),
        "same_jewel_socket_prev" => ui::t("Jewel socket in the same place as in the previous tree — to confirm").to_string(),
        "class_start_prev_position" => ui::t("Class start matched by position — to confirm").to_string(),
        "ascendancy_prev" => ui::t("Ascendancy copied from the previous tree — to confirm").to_string(),
        "official_keystone" => ui::t("Official 1.0 text (patch notes)").to_string(),
        "preview_placed" | "preview_marker" | "preview_known_unplaced" => ui::t("Revealed before release").to_string(),
        other => other.to_string(),
    }
}

/// Delta de um nó da árvore dentro do tooltip («Este nó» / «Com o caminho
/// (N pontos)»), com as mesmas linhas do painel de delta dos outros hovers,
/// numa caixa funda própria para não se misturar com os stats do nó.
fn tree_delta_inset(
    th: &Theme,
    allocated: bool,
    count: usize,
    single: ContribState,
    path: ContribState,
) -> AnyElement {
    let header = if allocated { ui::t("If removed:") } else { ui::t("If allocated:") };
    let path_title = if allocated {
        ui::tf("With dependents ({} nodes)", &[&count])
    } else {
        ui::tf("With the path ({} points)", &[&count])
    };
    let panel = ui::DeltaPanel::new(header)
        .section(Some(ui::t("This node").into()), single)
        .section(Some(path_title.into()), if count > 1 { path } else { ContribState::None });
    div()
        .mt_2()
        .py_1()
        .bg(th.delta_bg)
        .border_1()
        .border_color(th.border_subtle)
        .rounded_sm()
        .child(ui::delta_panel_body(th, &panel))
        .into_any_element()
}
