//! Ecrã Items — master-detail: à ESQUERDA todo o equipamento da personagem
//! (lista legível, estilo PoB Redux / o antigo tab de Tauri); seleciona-se um
//! item e à DIREITA abre o seu detalhe + edição (qualidade, ligar/desligar
//! mods). Lê do read-model normalizado (`core::build_view::items`), a mesma
//! fonte do cálculo; editar muta o rascunho e recalcula.
use crate::ExileApp;
use core::build_view::{ItemView, ModKind, ModLineView, PropView, SocketView};
use gpui::{
    div, linear_color_stop, linear_gradient, prelude::*, px, rgb, AnyElement, Context, Entity, Hsla,
    SharedString,
};
use std::collections::HashMap;
use ui::theme::Theme;
use ui::contrib::ContribState;
use ui::{Select, SelectEvent, SelectOption, FONT};

/// Como filtrar candidatos / ocupante dum select da aba Equipar.
#[derive(Clone, Copy, Debug)]
enum EquipSlotKind {
    /// Slot único (Helm, Ring, IncursionHead, …).
    Unique(&'static str),
    /// Frasco/charm: `slot="Flask"` + índice `x` (+ filtro charm).
    Flask { x: i64, charm: bool },
}

/// Uma linha da aba Equipar.
#[derive(Clone, Debug)]
struct EquipSlotDef {
    /// Chave estável no mapa de `Select`s.
    key: String,
    label: &'static str,
    kind: EquipSlotKind,
    /// Slot API a gravar em `set_slot_item_at`.
    api_slot: &'static str,
    /// Índice `x` (só frascos/charms).
    x: Option<i64>,
}

/// Linhas da aba Equipar: gear + frascos/charms + viscera (só PoE1).
fn equip_slot_defs(game: &str) -> Vec<EquipSlotDef> {
    let mut out = Vec::new();
    let gear: &[(&str, &str)] = &[
        ("Weapon", ui::t("Weapon")),
        ("Offhand", ui::t("Secondary")),
        ("Helm", ui::t("Helmet")),
        ("BodyArmour", ui::t("Chest")),
        ("Gloves", ui::t("Gloves")),
        ("Boots", ui::t("Boots")),
        ("Belt", ui::t("Belt")),
        ("Amulet", ui::t("Amulet")),
        ("Ring", ui::t("Ring L")),
        ("Ring2", ui::t("Ring R")),
    ];
    for (slot, label) in gear {
        out.push(EquipSlotDef {
            key: (*slot).to_string(),
            label,
            kind: EquipSlotKind::Unique(slot),
            api_slot: slot,
            x: None,
        });
    }

    // Frascos: PoE1 tem 5; PoE2 tem 2 + charms (x≥2).
    let flask_n = if game == "poe2" { 2 } else { 5 };
    for i in 0..flask_n {
        out.push(EquipSlotDef {
            key: format!("Flask#{i}"),
            label: match i {
                0 => ui::t("Flask 1"),
                1 => ui::t("Flask 2"),
                2 => ui::t("Flask 3"),
                3 => ui::t("Flask 4"),
                _ => ui::t("Flask 5"),
            },
            kind: EquipSlotKind::Flask { x: i, charm: false },
            api_slot: "Flask",
            x: Some(i),
        });
    }
    if game == "poe2" {
        // Até 6 charms: Charm N ↔ x = N+1 (mesmo mapeamento do import).
        let charms: [(i64, &'static str); 6] = [
            (2, ui::t("Charm 1")),
            (3, ui::t("Charm 2")),
            (4, ui::t("Charm 3")),
            (5, ui::t("Charm 4")),
            (6, ui::t("Charm 5")),
            (7, ui::t("Charm 6")),
        ];
        for (i, label) in charms {
            out.push(EquipSlotDef {
                key: format!("Charm#{i}"),
                label,
                kind: EquipSlotKind::Flask { x: i, charm: true },
                api_slot: "Flask",
                x: Some(i),
            });
        }
    }

    // Viscera: só PoE1 (no PoE2 não existem) — sempre visíveis, mesmo vazios.
    if game == "poe2" {
        return out;
    }
    let viscera: &[(&str, &str)] = &[
        ("IncursionHead", ui::t("Viscera head")),
        ("IncursionBody", ui::t("Viscera body")),
        ("IncursionArmLeft", ui::t("Viscera arm")),
        ("IncursionLegLeft", ui::t("Viscera leg")),
    ];
    for (slot, label) in viscera {
        out.push(EquipSlotDef {
            key: (*slot).to_string(),
            label,
            kind: EquipSlotKind::Unique(slot),
            api_slot: slot,
            x: None,
        });
    }
    out
}

fn item_matches_kind(it: &ItemView, kind: EquipSlotKind) -> bool {
    match kind {
        EquipSlotKind::Unique(slot) => it.slot.as_deref() == Some(slot),
        EquipSlotKind::Flask { charm, .. } => {
            it.slot.as_deref() == Some("Flask") && is_charm(it) == charm
        }
    }
}

fn item_occupies(it: &ItemView, def: &EquipSlotDef) -> bool {
    if it.container != "equipment" {
        return false;
    }
    match def.kind {
        EquipSlotKind::Unique(slot) => it.slot.as_deref() == Some(slot),
        EquipSlotKind::Flask { x, charm } => {
            it.slot.as_deref() == Some("Flask")
                && it.x.unwrap_or(0) == x
                && is_charm(it) == charm
        }
    }
}

fn select_option_for(it: &ItemView) -> SelectOption {
    let mut opt = SelectOption::new(it.item_id.clone(), it.label());
    if let Some(r) = &it.rarity {
        opt = opt.with_rarity(r.clone());
    }
    opt
}

fn item_mod_texts(it: &ItemView) -> Vec<String> {
    it.mods
        .iter()
        .filter(|m| m.active && !m.text.is_empty())
        .map(|m| m.text.clone())
        .collect()
}

fn item_by_id<'a>(items: &'a [ItemView], id: &str) -> Option<&'a ItemView> {
    items.iter().find(|it| it.item_id == id)
}

/// Jewel actual **neste socket** (fonte de verdade), não a opção hovered.
fn jewel_current_in_socket(
    app: &ExileApp,
    socket_index: i64,
) -> (String, String, Vec<String>) {
    let empty = core::account::jewel_edit::EMPTY_JEWEL_ID;
    if let Some(j) = app
        .vc_jewel_rows
        .as_ref()
        .and_then(|rows| rows.iter().find(|r| r.socket_index == socket_index))
        .and_then(|r| r.jewel.as_ref())
    {
        return (j.id.clone(), j.name.clone(), j.mods.clone());
    }
    (empty.to_string(), ui::t("Empty").into(), Vec::new())
}

fn jewel_label_mods_by_id(app: &ExileApp, id: &str) -> (String, Vec<String>) {
    let empty = core::account::jewel_edit::EMPTY_JEWEL_ID;
    if id.is_empty() || id == empty {
        return (ui::t("Empty").into(), Vec::new());
    }
    if let Some(j) = app
        .vc_jewel_rows
        .as_ref()
        .into_iter()
        .flatten()
        .filter_map(|r| r.jewel.as_ref())
        .find(|j| j.id == id)
    {
        return (j.name.clone(), j.mods.clone());
    }
    if let Some(c) = app.stash_jewel_cands.iter().find(|c| c.id == id) {
        return (c.name.clone(), c.mods.clone());
    }
    (id.to_string(), Vec::new())
}

/// Cores FIXAS da caixa do tooltip de item (fundo/raridade — replica a caixa
/// de item do PoE, como o price-check; não mudam com o tema, nota do user).
/// As cores por tipo de mod e dos sockets vêm de `th.items`.
mod game {
    pub const BG: u32 = 0x0a0a0a;
    pub const NORMAL: u32 = 0xc8c8c8;
    pub const MAGIC: u32 = 0x8888ff;
    pub const RARE: u32 = 0xffff77;
    pub const UNIQUE: u32 = 0xaf6025;
    pub const BASE: u32 = 0x7f7f7f;
}

/// Cor do texto de um tipo de mod (tokens `th.items`).
fn mod_kind_color(th: &Theme, k: ModKind) -> Hsla {
    let ic = &th.items;
    match k {
        ModKind::Enchant => ic.mod_enchant,
        ModKind::Rune => ic.mod_rune,
        ModKind::Bonded => ic.mod_bonded,
        ModKind::Implicit => ic.mod_implicit,
        ModKind::Fractured => ic.mod_fractured,
        ModKind::Explicit => ic.mod_explicit,
        ModKind::Crafted => ic.mod_crafted,
        ModKind::Desecrated => ic.mod_desecrated,
    }
}

/// Etiqueta pequena do tipo de mod (implicit/explicit não levam: a secção
/// já diz o que são).
fn mod_kind_tag(k: ModKind) -> Option<&'static str> {
    match k {
        ModKind::Enchant => Some(ui::t("Enchant")),
        ModKind::Rune => Some(ui::t("Rune")),
        ModKind::Bonded => Some(ui::t("Bonded")),
        ModKind::Fractured => Some(ui::t("Fractured")),
        ModKind::Crafted => Some(ui::t("Crafted")),
        ModKind::Desecrated => Some(ui::t("Desecrated")),
        ModKind::Implicit | ModKind::Explicit => None,
    }
}

/// Etiqueta pequena com contorno na cor do tipo de mod.
fn mod_tag_chip(c: Hsla, tag: &'static str, size: f32) -> gpui::Div {
    div()
        .flex_none()
        .px_1()
        .rounded_sm()
        .border_1()
        .border_color(c.opacity(0.55))
        .text_color(c.opacity(0.9))
        .text_size(px(size))
        .child(tag)
}

/// Mods do item agrupados nas secções do jogo: [enchant + socketed,
/// implicit, explicit]. Dentro da 1.ª secção: enchant → rune → bonded; nas
/// outras fica a ordem do item. `with_inactive` inclui as linhas desligadas.
pub(crate) fn mod_sections(it: &ItemView, with_inactive: bool) -> [Vec<(&ModLineView, ModKind)>; 3] {
    let mut out: [Vec<(&ModLineView, ModKind)>; 3] = Default::default();
    for m in it.mods.iter().filter(|m| (with_inactive || m.active) && !m.text.is_empty()) {
        let k = m.display_kind();
        out[k.section() as usize].push((m, k));
    }
    out[0].sort_by_key(|(_, k)| *k);
    out
}

/// `SocketView` (core) → `ui::SocketSpec`, com a arte do item encaixado se
/// já estiver em cache.
pub(crate) fn socket_specs(sockets: &[SocketView]) -> Vec<ui::SocketSpec> {
    sockets
        .iter()
        .enumerate()
        .map(|(i, s)| ui::SocketSpec {
            colour: s.colour.clone(),
            linked_next: sockets.get(i + 1).is_some_and(|n| s.linked_to(n)),
            item: s.item.as_ref().map(|it| ui::SocketedSpec {
                name: it.name.clone(),
                kind: it.kind.clone(),
                icon: it
                    .icon
                    .as_deref()
                    .and_then(crate::icons::resolve)
                    .and_then(|r| crate::icons::cached(&r)),
                mods: it
                    .mods
                    .iter()
                    .map(|m| ui::SocketedLine {
                        text: m.text.clone(),
                        bonded: m.kind == ModKind::Bonded,
                        inactive: m.inactive,
                    })
                    .collect(),
            }),
        })
        .collect()
}

/// Sockets do item (vazio se não tem). `interactive` = hover por socket.
pub(crate) fn item_sockets_el(th: &Theme, it: &ItemView, id: &str, size: f32, interactive: bool) -> Option<AnyElement> {
    (!it.sockets.is_empty())
        .then(|| ui::item_sockets(th, id, &socket_specs(&it.sockets), size, interactive))
}

fn rarity_fixed(rarity: Option<&str>) -> u32 {
    match rarity.unwrap_or("").to_ascii_lowercase().as_str() {
        "magic" => game::MAGIC,
        "rare" => game::RARE,
        "unique" | "foil" => game::UNIQUE,
        _ => game::NORMAL,
    }
}

/// Mistura uma cor RGB em direção ao preto por `f` (0=preto, 1=cor). Serve p/
/// derivar o fundo/borda escuros do cabeçalho e os separadores a partir da cor
/// de raridade, como a caixa de item do jogo.
fn mix(c: u32, f: f32) -> u32 {
    let ch = |sh: u32| (((c >> sh) & 0xff) as f32 * f).round().clamp(0.0, 255.0) as u32;
    (ch(16) << 16) | (ch(8) << 8) | ch(0)
}

/// Tooltip de item com o visual FIXO do jogo (independente do theme) — réplica
/// da caixa de item do PoE: cabeçalho a gradiente de raridade, texto centrado,
/// secções separadas por linhas suaves, implícitos em bloco próprio.
///
/// O delta vai num painel próprio colado ao lado (`ui::with_delta_panel`),
/// não dentro da caixa. O estado é copiado do `contrib_cache` do `ExileApp`
/// no `observe` (nunca no render) — senão ficava preso em «A calcular…».
pub(crate) struct ItemTip {
    pub it: ItemView,
    pub th: Theme,
    /// Cabeçalho do painel («Se equipado em Botas:» / «Se removido, perdes:»).
    pub contrib_header: SharedString,
    /// Estado do delta (`None` = sem painel).
    pub contrib: ContribState,
}

impl ItemTip {
    /// Constrói o tooltip e observa o host p/ actualizar quando a contrib chega.
    pub(crate) fn new(
        it: ItemView,
        th: Theme,
        contrib_key: Option<String>,
        contrib_header: impl Into<SharedString>,
        host: Option<Entity<ExileApp>>,
        cx: &mut Context<Self>,
    ) -> Self {
        let read = |h: &Entity<ExileApp>, key: &str, cx: &gpui::App| {
            h.read(cx).contrib_state(key).unwrap_or(ContribState::Pending)
        };
        let contrib = match (&host, &contrib_key) {
            (Some(h), Some(key)) => {
                let key2 = key.clone();
                cx.observe(h, move |this: &mut Self, h, cx| {
                    this.contrib = read(&h, &key2, cx);
                    cx.notify();
                })
                .detach();
                read(h, key, cx)
            }
            _ => ContribState::None,
        };
        Self { it, th, contrib_header: contrib_header.into(), contrib }
    }
}

/// Largura fixa da caixa de item (o painel de delta cola-se ao lado).
const ITEM_TIP_W: f32 = 340.0;

impl gpui::Render for ItemTip {
    fn render(&mut self, window: &mut gpui::Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let it = &self.it;
        let rc = rarity_fixed(it.rarity.as_deref());
        let title = rgb(rc);
        let named = it.name.as_deref().is_some_and(|n| !n.is_empty());

        // ── Cabeçalho (nome + base) a gradiente escuro de raridade ──────────
        let mut header = div()
            .w_full()
            .flex()
            .flex_col()
            .items_center()
            .px_3()
            .py_1p5()
            .bg(linear_gradient(
                180.0,
                linear_color_stop(rgb(mix(rc, 0.32)), 0.0),
                linear_color_stop(rgb(mix(rc, 0.1)), 1.0),
            ))
            .border_b_1()
            .border_color(rgb(mix(rc, 0.5)))
            .text_color(title)
            .text_center();
        header = header.child(div().text_size(px(15.0)).child(SharedString::from(it.label())));
        if named {
            if let Some(base) = &it.base_type {
                header = header.child(
                    div().text_size(px(12.5)).child(SharedString::from(base.clone())),
                );
            }
        }

        // ── Corpo: propriedades, separadores, mods ──────────────────────────
        let white = 0xffffffu32;
        let sep = || div().h(px(1.0)).w(px(210.0)).my_1p5().bg(rgb(mix(rc, 0.55)));
        let mut body = div()
            .flex()
            .flex_col()
            .items_center()
            .w_full()
            .px_3()
            .py_2()
            .gap_0p5()
            .text_center();

        // Sockets (o hover por socket não existe dentro de um tooltip; os mods
        // das runas estão na secção própria, logo abaixo).
        if let Some(s) = item_sockets_el(&self.th, it, "tip-sockets", 13.0, false) {
            body = body.child(div().pb_1().child(s));
        }

        // Propriedades (Armadura / Escudo de Energia / Qualidade / …) do JSON.
        let props: Vec<&PropView> =
            it.properties.iter().filter(|p| !p.name.is_empty()).collect();
        let mut has_meta = false;
        for p in &props {
            has_meta = true;
            let vcolor = if p.name.eq_ignore_ascii_case("Quality") { self.th.items.mod_explicit.into() } else { gpui::Rgba::from(rgb(white)) };
            // Quebra em vez de sair da caixa (valores longos de armas).
            let mut row = div()
                .max_w_full()
                .flex()
                .flex_wrap()
                .justify_center()
                .gap_x_1()
                .items_baseline()
                .text_size(px(12.0));
            if p.values.is_empty() {
                row = row.child(div().text_color(rgb(game::BASE)).child(SharedString::from(p.name.clone())));
            } else {
                row = row
                    .child(div().text_color(rgb(game::BASE)).child(SharedString::from(format!("{}:", p.name))))
                    .child(div().text_color(vcolor).child(SharedString::from(p.values.join(", "))));
            }
            body = body.child(row);
        }

        // Nível do item (JSON `ilvl`, senão o normalizado).
        if let Some(il) = it.ilvl {
            has_meta = true;
            body = body.child(
                div()
                    .flex()
                    .gap_1()
                    .items_baseline()
                    .text_size(px(12.0))
                    .child(div().text_color(rgb(game::BASE)).child(ui::t("Item level:")))
                    .child(div().text_color(rgb(white)).child(SharedString::from(il.to_string()))),
            );
        }
        // Se não há propriedades no JSON (chars de PoB), mostra a qualidade
        // normalizada como fallback.
        if props.is_empty() {
            if let Some(q) = it.quality.filter(|q| *q > 0) {
                has_meta = true;
                body = body.child(
                    div()
                        .text_color(rgb(game::BASE))
                        .text_size(px(12.0))
                        .child(SharedString::from(ui::tf("Quality: +{}%", &[&q]))),
                );
            }
        }

        // Requisitos ("Requer Level 68 (gem), 100 Str (gem), …").
        let req_parts: Vec<String> = it
            .requirements
            .iter()
            .filter(|r| !r.value.is_empty())
            .map(|r| {
                let core = if r.name.eq_ignore_ascii_case("Level") {
                    ui::tf("Level {}", &[&r.value])
                } else {
                    format!("{} {}", r.value, r.name)
                };
                match &r.suffix {
                    Some(s) if !s.is_empty() => format!("{core} {s}"),
                    _ => core,
                }
            })
            .collect();
        if !req_parts.is_empty() {
            has_meta = true;
            body = body.child(
                div()
                    .w_full()
                    .text_color(rgb(game::BASE))
                    .text_size(px(12.0))
                    .child(SharedString::from(ui::tf("Requires {}", &[&req_parts.join(", ")]))),
            );
        }

        // Mods em secções separadas, pela ordem do jogo: enchant/socketed →
        // implicit → explicit (fractured/crafted/desecrated marcados) →
        // corrupted.
        let th = &self.th;
        let mut need_sep = has_meta;
        for sec in mod_sections(it, false) {
            if sec.is_empty() {
                continue;
            }
            if need_sep {
                body = body.child(sep());
            }
            need_sep = true;
            let any_inactive = sec.iter().any(|(m, _)| m.inactive);
            for (m, k) in sec {
                let c = mod_kind_color(th, k);
                // Linha que o cálculo não conta: esbatida e riscada.
                let c = if m.inactive { c.opacity(ui::INACTIVE_ALPHA) } else { c };
                let mut row = div()
                    .w_full()
                    .flex()
                    .justify_center()
                    .items_center()
                    .gap_1()
                    .text_size(px(12.5));
                if let Some(tag) = mod_kind_tag(k) {
                    row = row.child(mod_tag_chip(c, tag, 9.5));
                }
                row = row.child(
                    div()
                        .min_w_0()
                        .text_color(c)
                        .when(m.inactive, |d| d.line_through())
                        .child(SharedString::from(m.text.clone())),
                );
                body = body.child(row);
            }
            if any_inactive {
                body = body.child(ui::inactive_bonded_note(th).text_center());
            }
        }
        if it.corrupted {
            body = body.child(sep());
            body = body.child(
                div().text_color(th.items.mod_corrupted).text_size(px(12.0)).child(ui::t("Corrupted")),
            );
        }

        let tip = div()
            .flex()
            .flex_col()
            .w(px(ITEM_TIP_W))
            .flex_none()
            .overflow_hidden()
            .bg(rgb(game::BG))
            .border_1()
            .border_color(rgb(mix(rc, 0.6)))
            .font_family(FONT)
            .child(header)
            .child(body)
            .into_any_element();
        let panel = ui::DeltaPanel::single(self.contrib_header.clone(), self.contrib.clone());
        ui::with_delta_panel(&self.th, tip, ITEM_TIP_W, Some(&panel), window)
    }
}

/// Ícone do item: resolve URL → cache (`crate::icons`) e desenha via `ui::item_icon`.
fn item_ico(th: &Theme, url: Option<&str>, w: f32, h: f32) -> AnyElement {
    let path = url
        .and_then(crate::icons::resolve)
        .and_then(|r| crate::icons::cached(&r));
    ui::item_icon(th, path.as_deref(), w, h)
}

fn rarity_color(th: &Theme, rarity: Option<&str>) -> Hsla {
    // A BD guarda em minúsculas (rare/unique/magic/normal).
    match rarity.unwrap_or("").to_ascii_lowercase().as_str() {
        "magic" => th.c_magic,
        "rare" => th.c_rare,
        "unique" | "foil" => th.c_unique,
        _ => th.c_normal,
    }
}

fn slot_label(id: &str) -> &str {
    match id {
        "Weapon" | "Weapon1" => ui::t("Weapon"),
        "Offhand" | "Weapon2" => ui::t("Secondary"),
        "Helm" => ui::t("Helmet"),
        "BodyArmour" => ui::t("Chest"),
        "Gloves" => ui::t("Gloves"),
        "Boots" => ui::t("Boots"),
        "Amulet" => ui::t("Amulet"),
        "Ring" => ui::t("Ring L"),
        "Ring2" => ui::t("Ring R"),
        "Belt" => ui::t("Belt"),
        "Flask" => ui::t("Flask"),
        "Charm" => ui::t("Lesser amulet"),
        "Trinket" => ui::t("Trinket"),
        other => other,
    }
}

/// Cabeçalho do painel de delta de um item: «Se removido, perdes:» para um
/// equipado; «Se equipado em <slot>:» para um do pool.
fn equip_delta_header(is_equip: bool, slot: &str) -> String {
    if is_equip {
        ui::t("If removed, you lose:").to_string()
    } else if slot.is_empty() {
        ui::t("If equipped:").to_string()
    } else {
        ui::tf("If equipped in {}:", &[&slot_label(slot)])
    }
}

fn slot_rank(id: &str) -> i32 {
    match id {
        "Weapon" | "Weapon1" => 0,
        "Offhand" | "Weapon2" => 1,
        "Helm" => 2,
        "BodyArmour" => 3,
        "Gloves" => 4,
        "Boots" => 5,
        "Amulet" => 6,
        "Ring" => 7,
        "Ring2" => 8,
        "Belt" => 9,
        "Flask" => 20,
        "Charm" => 21,
        _ => 15,
    }
}

pub(crate) fn load_items(active: &Option<String>) -> Vec<ItemView> {
    let Some(name) = active else {
        return Vec::new();
    };
    let Some(conn) = core::db::open_file(crate::auth::user_db_path()).ok() else {
        return Vec::new();
    };
    load_items_from(&conn, name)
}

pub(crate) fn load_items_from(conn: &core::rusqlite::Connection, name: &str) -> Vec<ItemView> {
    crate::perf::time("items.load_items", || {
        let mut v = core::build_view::items(conn, &crate::auth::game(), name).unwrap_or_default();
        v.sort_by_key(|it| slot_rank(it.slot.as_deref().unwrap_or("")));
        v
    })
}

/// Item sets da personagem: (nome, ativo).
pub(crate) fn load_sets(active: &Option<String>) -> Vec<(String, bool)> {
    let Some(name) = active else {
        return Vec::new();
    };
    let Some(conn) = core::db::open_file(crate::auth::user_db_path()).ok() else {
        return Vec::new();
    };
    load_sets_from(&conn, name)
}

pub(crate) fn load_sets_from(conn: &core::rusqlite::Connection, name: &str) -> Vec<(String, bool)> {
    crate::perf::time("items.load_sets", || {
        core::build_edit::list_sets(conn, &crate::auth::game(), name).unwrap_or_default()
    })
}

/// Barra de item sets: chips (clicar troca) + "Duplicar" (duplica o atual e
/// edita a cópia). Substitui o antigo "Guardar variante".
pub(crate) fn set_bar(th: &Theme, sets: &[(String, bool)], cx: &mut Context<ExileApp>) -> AnyElement {
    let mut bar = div().flex().flex_wrap().items_center().gap_1();
    for (name, active) in sets {
        let (nm, is_active) = (name.clone(), *active);
        bar = bar.child(
            div()
                .id(SharedString::from(format!("set-{name}")))
                .px_2()
                .py_0p5()
                .bg(if is_active { th.surface_card_header } else { th.surface_card })
                .border_1()
                .border_color(if is_active { th.focus } else { th.line_1 })
                .rounded_sm()
                .cursor_pointer()
                .hover(|s| s.bg(th.surface_hover))
                .text_color(if is_active { th.c_rare } else { th.ramp_2 })
                .font_family(FONT)
                .text_size(px(11.0))
                .child(SharedString::from(name.clone()))
                .on_click(cx.listener(move |app, _, _, cx| app.switch_item_set(nm.clone(), cx))),
        );
    }
    bar = bar.child(
        div()
            .id("set-dup")
            .px_2()
            .py_0p5()
            .bg(th.surface_card_header)
            .border_1()
            .border_color(th.border_subtle)
            .rounded_sm()
            .cursor_pointer()
            .hover(|s| s.bg(th.surface_hover))
            .text_color(th.fg_0)
            .font_family(FONT)
            .text_size(px(11.0))
            .child(ui::t("+ Duplicate"))
            .on_click(cx.listener(|app, _, _, cx| app.duplicate_item_set(cx))),
    );
    bar.into_any_element()
}

/// Botão [−]/[+] de qualidade de um item.
fn qstepper(
    cx: &mut Context<ExileApp>,
    th: &Theme,
    id: String,
    item_id: String,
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
            let (game, item_id) = (game.clone(), item_id.clone());
            app.apply_edit(cx, move |c, ch| {
                let game_db = core::db::open_file(crate::auth::game_db_path())?;
                core::build_edit::set_item_quality(c, &game_db, &game, ch, &item_id, target)
            });
        }))
        .into_any_element()
}

/// Tinta de fundo (rgba) de uma célula do boneco, por raridade — como os slots
/// do inventário do jogo.
fn rarity_tint(rarity: Option<&str>) -> u32 {
    match rarity.unwrap_or("").to_ascii_lowercase().as_str() {
        "magic" => 0x28286e59,
        "rare" => 0x6e641e40,
        "unique" | "foil" => 0x783c144d,
        _ => 0x14141466,
    }
}

/// Overlay do badge de upgrades no canto do slot (se houver).
fn doll_with_upgrade_badge(
    th: &Theme,
    slot: Option<&str>,
    upgrades: &crate::stash_screen::UpgradesLoad,
    cell: AnyElement,
    cx: &mut Context<ExileApp>,
) -> AnyElement {
    let badge = slot.and_then(|s| crate::upgrades_panel::slot_upgrade_badge(th, s, upgrades, cx));
    let Some(badge) = badge else {
        return cell;
    };
    div()
        .relative()
        .child(cell)
        .child(
            div()
                .absolute()
                .right(px(1.0))
                .top(px(1.0))
                .child(badge),
        )
        .into_any_element()
}

/// Célula do boneco com um item concreto: arte + tinta de raridade, hover =
/// tooltip, clique = selecionar.
fn doll_item_cell(
    th: &Theme,
    it: &ItemView,
    selected: &Option<String>,
    upgrades: &crate::stash_screen::UpgradesLoad,
    cx: &mut Context<ExileApp>,
    w: f32,
    h: f32,
) -> AnyElement {
    let iid = it.item_id.clone();
    let tip = it.clone();
    let is_sel = selected.as_deref() == Some(it.item_id.as_str());
    let is_equip = it.container == "equipment";
    let key = format!("item:{}", iid);
    // O callback do `.tooltip()` recebe `&mut gpui::App`, não o ExileApp —
    // lê-se o estado via Entity.
    let host = cx.entity();
    // Sockets grandes por cima da arte, centrados, como no inventário do jogo
    // (1 centrado, 2 lado a lado, 2×2…), com a arte da runa encaixada.
    let sockets = (!it.sockets.is_empty()).then(|| {
        div().absolute().top_0().left_0().child(ui::item_sockets_overlay(
            th,
            &format!("doll-sk-{}", it.item_id),
            &socket_specs(&it.sockets),
            w,
            h,
            true,
        ))
    });
    let cell = div()
        .id(SharedString::from(format!("doll-{}", it.item_id)))
        .relative()
        .w(px(w))
        .h(px(h))
        .flex_shrink_0()
        .rounded_sm()
        .border_1()
        .border_color(if is_sel { th.focus } else { th.line_1 })
        .bg(gpui::rgba(rarity_tint(it.rarity.as_deref())))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .hover(|s| s.border_color(th.c_rare))
        // Hover sobre item equipado dispara o cálculo de contribuição (idem o
        // clique, que abre o detalhe).
        .on_mouse_move(cx.listener({
            let key = key.clone();
            move |app, _, _, cx| {
                if is_equip {
                    app.start_contrib(key.clone(), cx);
                }
            }
        }))
        .child(item_ico(th, it.icon.as_deref(), w - 4.0, h - 4.0))
        .children(sockets)
        .tooltip({
            let key = key.clone();
            let host = host.clone();
            move |_w, app| {
                let th = host.read_with(app, |exile, _| exile.theme.clone());
                let contrib_key = is_equip.then(|| key.clone());
                let host_obs = is_equip.then(|| host.clone());
                app.new(|cx| {
                    ItemTip::new(
                        tip.clone(),
                        th,
                        contrib_key,
                        ui::t("If removed, you lose:"),
                        host_obs,
                        cx,
                    )
                })
                .into()
            }
        })
        .on_click(cx.listener({
            let key = key.clone();
            move |app, _, _, cx| {
                // Clicar outra vez no item seleccionado desmarca-o (volta ao
                // painel de upgrades sugeridos).
                if app.selected_item.as_deref() == Some(iid.as_str()) {
                    app.selected_item = None;
                    cx.notify();
                    return;
                }
                app.selected_item = Some(iid.clone());
                if is_equip {
                    app.start_contrib(key.clone(), cx);
                }
                cx.notify();
            }
        }))
        .into_any_element();
    doll_with_upgrade_badge(th, it.slot.as_deref(), upgrades, cell, cx)
}

/// Quadrado vazio rotulado (slot sem item).
fn doll_empty(
    th: &Theme,
    label: &str,
    slot: Option<&str>,
    upgrades: &crate::stash_screen::UpgradesLoad,
    cx: &mut Context<ExileApp>,
    w: f32,
    h: f32,
) -> AnyElement {
    let cell = div()
        .w(px(w))
        .h(px(h))
        .flex_shrink_0()
        .rounded_sm()
        .border_1()
        .border_color(th.line_0)
        .bg(th.surface_card)
        .flex()
        .items_center()
        .justify_center()
        .text_color(th.ramp_3)
        .font_family(FONT)
        .text_size(px(9.0))
        .child(SharedString::from(label.to_string()))
        .into_any_element();
    doll_with_upgrade_badge(th, slot, upgrades, cell, cx)
}

/// Célula do boneco por slot: o item desse slot, ou um quadrado vazio rotulado.
fn doll_cell(
    th: &Theme,
    items: &[ItemView],
    slot: &'static str,
    label: &'static str,
    selected: &Option<String>,
    upgrades: &crate::stash_screen::UpgradesLoad,
    cx: &mut Context<ExileApp>,
    w: f32,
    h: f32,
) -> AnyElement {
    match items
        .iter()
        .find(|x| x.slot.as_deref() == Some(slot) && x.container == "equipment")
    {
        Some(it) => doll_item_cell(th, it, selected, upgrades, cx, w, h),
        None => doll_empty(th, label, Some(slot), upgrades, cx, w, h),
    }
}

/// Charm slots do cálculo para a fila de charms do boneco.
pub(crate) fn charm_slots_spec(r: &core::calc::CalcResult) -> Option<ui::CharmSlotsSpec> {
    let c = r.charm_slots.as_ref()?;
    Some(ui::CharmSlotsSpec {
        total: c.total.max(0.) as usize,
        max: c.max.max(0.) as usize,
        uncapped: c.uncapped,
        slot_sources: c.slot_sources(),
        sources: c.sources.iter().map(|s| (s.source.clone(), s.value)).collect(),
    })
}

/// Um item do slot "Flask" é na verdade um Charm (PoE2) se a base acabar em
/// "Charm" — esses vão p/ a fila de charms, não a dos frascos.
fn is_charm(it: &ItemView) -> bool {
    it.base_type.as_deref().is_some_and(|b| b.trim().ends_with("Charm"))
}

/// Boneco de equipamento (grelha ~estilo jogo). Slots grandes (2×) exceto
/// anéis/amuleto (pequenos); cinto só mais largo. Charms, frascos e viscera
/// em filas próprias por baixo.
pub(crate) fn doll(
    th: &Theme,
    game: &str,
    items: &[ItemView],
    selected: &Option<String>,
    upgrades: &crate::stash_screen::UpgradesLoad,
    charm_slots: Option<&ui::CharmSlotsSpec>,
    cx: &mut Context<ExileApp>,
) -> AnyElement {
    // Formas tipo jogo:
    //  • Retângulos ALTOS (w<h): arma, peito, secundária (escudo/foci/buckler).
    //  • Quadrados: elmo, luvas, botas.
    //  • Pequenos: anéis, amuleto (ficam ENTRE arma↔peito e peito↔secundária).
    //  • Cinto: baixo e largo.
    let body_w = 92.0_f32;
    let tall = (body_w, 164.0_f32); // arma · peito · escudo
    let sq = (96.0_f32, 96.0_f32); // elmo · luvas · botas
    let sm = 52.0_f32; // anéis · amuleto
    let belt = (body_w, 52.0_f32); // cinto = largura do peito (pedido)
    let cell = |slot: &'static str, label: &'static str, w: f32, h: f32, cx: &mut Context<ExileApp>| {
        doll_cell(th, items, slot, label, selected, upgrades, cx, w, h)
    };
    let spacer = |h: f32| div().h(px(h));
    // Geometria vertical da coluna central (elmo→peito→cinto) p/ alinhar as
    // colunas interiores (anéis/luvas/botas) por espaçadores.
    const GAP: f32 = 4.0;
    let helm_h = sq.1;
    let body_top = helm_h + GAP; // y onde começa o peito (e o amuleto)
    // Anel D fica por baixo do amuleto (≈ centro do peito). Anel E alinha com ele.
    let ring_top = body_top + sm + GAP;
    // Arma/escudo: topo alinha com topo do elmo; base alinha com a base dos
    // anéis. Largura +25% (ficam maiores que o peito).
    let wpn_h = ring_top + sm; // = base do anel
    let wpn_w = body_w * 1.25;

    let mut col = div().flex().flex_col().gap_1().pb_1();

    // Área principal: Arma · [AnelE/Luvas] · [Elmo/Peito/Cinto] · [Amu/AnelD/Botas] · Escudo.
    let mut main = div().flex().gap_1().items_start();

    // Arma: canto superior esquerdo, alta (até à base das luvas).
    main = main.child(cell("Weapon", ui::t("Weapon"), wpn_w, wpn_h, cx));

    // Coluna interior esquerda (encostada ao peito): Anel E ao nível do Anel D
    // (centro do peito); Luvas logo por baixo, encostada ao anel.
    main = main.child(
        div()
            .flex()
            .flex_col()
            .gap_0()
            .items_end()
            .child(spacer(ring_top))
            .child(cell("Ring", ui::t("Ring L"), sm, sm, cx))
            .child(spacer(GAP))
            .child(cell("Gloves", ui::t("Gloves"), sq.0, sq.1, cx)),
    );

    // Coluna central: Elmo · Peito · Cinto (cinto = largura do peito).
    main = main.child(
        div()
            .flex()
            .flex_col()
            .gap_1()
            .items_center()
            .child(cell("Helm", ui::t("Helm"), sq.0, sq.1, cx))
            .child(cell("BodyArmour", ui::t("Chest"), tall.0, tall.1, cx))
            .child(cell("Belt", ui::t("Belt"), belt.0, belt.1, cx)),
    );

    // Coluna interior direita: Amuleto (topo do peito) · Anel D · Botas
    // (encostada ao Anel D).
    main = main.child(
        div()
            .flex()
            .flex_col()
            .gap_0()
            .items_start()
            .child(spacer(body_top))
            .child(cell("Amulet", "Amu", sm, sm, cx))
            .child(spacer(GAP))
            .child(cell("Ring2", ui::t("Ring R"), sm, sm, cx))
            .child(spacer(GAP))
            .child(cell("Boots", ui::t("Boots"), sq.0, sq.1, cx)),
    );

    // Escudo/secundária: canto superior direito, alto (até à base das botas).
    main = main.child(cell("Offhand", "Sec", wpn_w, wpn_h, cx));

    col = col.child(main);

    // ── Fila de Charms (PoE2: slot "Flask" cuja base acaba em "Charm") ──────
    let charms: Vec<&ItemView> = items
        .iter()
        .filter(|x| x.slot.as_deref() == Some("Flask") && is_charm(x))
        .collect();
    if let Some(spec) = charm_slots {
        // Slots do cálculo: ocupados, vazios e bloqueados até ao máximo.
        let cells = charms.iter().map(|c| doll_item_cell(th, c, selected, upgrades, cx, sm, sm)).collect();
        col = col.child(ui::charm_slots_row(th, "doll-charms", spec, cells, sm, sm));
    } else if !charms.is_empty() {
        col = col.child(
            div().pt_1().w_full().text_center().text_color(th.ramp_3).font_family(FONT).text_size(px(10.0)).child(ui::t("Charms")),
        );
        let mut row = div().flex().flex_wrap().justify_center().w_full().gap_1();
        for c in charms {
            row = row.child(doll_item_cell(th, c, selected, upgrades, cx, sm, sm));
        }
        col = col.child(row);
    }

    // ── Fila de Frascos (slot "Flask" que NÃO é charm) ─────────────────────
    let flasks: Vec<&ItemView> = items
        .iter()
        .filter(|x| x.slot.as_deref() == Some("Flask") && !is_charm(x))
        .collect();
    if !flasks.is_empty() {
        col = col.child(
            div().pt_1().w_full().text_center().text_color(th.ramp_3).font_family(FONT).text_size(px(10.0)).child(ui::t("Flasks")),
        );
        let mut row = div().flex().flex_wrap().justify_center().w_full().gap_1();
        for f in flasks {
            row = row.child(doll_item_cell(th, f, selected, upgrades, cx, 44.0, 72.0));
        }
        col = col.child(row);
    }

    // ── Fila de Viscera (slots de órgão PoE1: "Incursion*"). Sempre visível
    // no PoE1 como 4 slots (Cabeça/Corpo/Braço/Perna), preenchidos se existir
    // item. No PoE2 não existem vísceras.
    if game == "poe2" {
        return col.into_any_element();
    }
    let viscera: &[(&str, &str)] = &[
        ("IncursionHead", ui::t("Head")),
        ("IncursionBody", ui::t("Body")),
        ("IncursionArmLeft", ui::t("Arm")),
        ("IncursionLegLeft", ui::t("Leg")),
    ];
    col = col.child(
        div().pt_1().w_full().text_center().text_color(th.ramp_3).font_family(FONT).text_size(px(10.0)).child("Viscera"),
    );
    let mut vrow = div().flex().flex_wrap().justify_center().w_full().gap_1();
    for (slot, label) in viscera {
        match items.iter().find(|x| x.slot.as_deref() == Some(*slot)) {
            Some(it) => vrow = vrow.child(doll_item_cell(th, it, selected, upgrades, cx, sm, sm)),
            None => vrow = vrow.child(doll_empty(th, label, Some(*slot), upgrades, cx, sm, sm)),
        }
    }
    col = col.child(vrow);

    col.into_any_element()
}

/// Painel de detalhe + edição do item selecionado (à direita).
fn item_detail(
    th: &Theme,
    it: &ItemView,
    sel_contrib: Option<ContribState>,
    upgrades: &crate::stash_screen::UpgradesLoad,
    extras: &crate::item_editor::ItemsExtras,
    cx: &mut Context<ExileApp>,
) -> AnyElement {
    let mut card = div()
        .flex()
        .flex_col()
        .gap_1()
        .p_3()
        .bg(th.surface_card)
        .border_1()
        .border_color(th.border_subtle)
        .rounded_sm();

    // Cabeçalho: nome (raridade) + base.
    let mut head = div().flex().flex_col().gap_0p5().pb_1();
    head = head.child(
        div()
            .text_color(rarity_color(th, it.rarity.as_deref()))
            .font_family(FONT)
            .text_size(px(17.0))
            .child(SharedString::from(it.label())),
    );
    if it.name.as_deref().is_some_and(|n| !n.is_empty()) {
        if let Some(base) = &it.base_type {
            head = head.child(
                div()
                    .text_color(th.ramp_2)
                    .font_family(FONT)
                    .text_size(px(12.0))
                    .child(SharedString::from(base.clone())),
            );
        }
    }
    let edit_id = it.item_id.clone();
    card = card.child(
        div()
            .flex()
            .items_center()
            .gap_2()
            .pb_1()
            .child(item_ico(th, it.icon.as_deref(), 44.0, 44.0))
            .child(head.flex_1())
            .children(item_sockets_el(th, it, "detail-sk", 14.0, true))
            .child(
                div()
                    .id("d-item-edit")
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.open_item_editor(edit_id.clone(), cx);
                    }))
                    .child(ui::button(th, ui::t("Edit"), false)),
            ),
    );

    // Qualidade (editável) + ilvl + corrupted.
    let q = it.quality.unwrap_or(0);
    let item_id = it.item_id.clone();
    let mut meta = div()
        .flex()
        .items_center()
        .gap_2()
        .py_1()
        .child(
            div()
                .text_color(th.ramp_3)
                .font_family(FONT)
                .text_size(px(11.0))
                .child(ui::t("Quality")),
        )
        .child(qstepper(
            cx,
            th,
            "d-iq-".into(),
            item_id.clone(),
            (q - 1).max(0),
            "−",
        ))
        .child(
            div()
                .min_w(px(34.0))
                .text_color(th.c_gem)
                .font_family(FONT)
                .text_size(px(12.0))
                .child(SharedString::from(format!("{q}%"))),
        )
        .child(qstepper(
            cx,
            th,
            "d-iq+".into(),
            item_id,
            q + 1, // limite do jogo aplicado em set_item_quality (game DB)
            "+",
        ));
    if let Some(ilvl) = it.ilvl {
        meta = meta.child(
            div()
                .text_color(th.ramp_3)
                .font_family(FONT)
                .text_size(px(11.0))
                .child(SharedString::from(format!("iN {ilvl}"))),
        );
    }
    if it.corrupted {
        meta = meta.child(
            div()
                .text_color(th.items.mod_corrupted)
                .font_family(FONT)
                .text_size(px(11.0))
                .child(ui::t("Corrupted")),
        );
    }
    card = card.child(meta);

    // Mods (só leitura — editar abre o modal e grava uma cópia), nas secções
    // do jogo com a cor/etiqueta de cada tipo, como no tooltip.
    for sec in mod_sections(it, true) {
        if sec.is_empty() {
            continue;
        }
        card = card.child(div().h(px(1.0)).bg(th.line_0).my_1());
        let any_inactive = sec.iter().any(|(m, _)| m.active && m.inactive);
        for (m, k) in sec {
            let c = if !m.active {
                th.ramp_3
            } else if m.inactive {
                mod_kind_color(th, k).opacity(ui::INACTIVE_ALPHA)
            } else {
                mod_kind_color(th, k)
            };
            let mut row = div().flex().items_center().gap_1p5().py_0p5().font_family(FONT);
            if let Some(tag) = mod_kind_tag(k) {
                row = row.child(mod_tag_chip(c, tag, 10.0));
            }
            row = row.child(
                div()
                    .min_w_0()
                    .text_color(c)
                    .text_size(px(13.0))
                    .when(!m.active || m.inactive, |d| d.line_through())
                    .child(SharedString::from(m.text.clone())),
            );
            card = card.child(row);
        }
        if any_inactive {
            card = card.child(ui::inactive_bonded_note(th));
        }
    }

    // Sockets de runas (só PoE2): o que está em cada um + número de sockets.
    if let Some(sk) = &extras.sockets {
        card = card.child(div().h(px(1.0)).bg(th.line_0).my_1());
        let mut head = div().flex().items_center().gap_2().child(
            div()
                .text_color(th.ramp_3)
                .font_family(FONT)
                .text_size(px(11.0))
                .child(SharedString::from(ui::tf("Sockets {}/{}", &[&sk.count, &sk.max]))),
        );
        if sk.count > 0 {
            let (iid, n) = (it.item_id.clone(), sk.count - 1);
            head = head.child(
                div()
                    .id("d-sock-dec")
                    .on_click(cx.listener(move |app, _, _, cx| app.set_item_sockets(iid.clone(), n, cx)))
                    .child(ui::button(th, ui::t("− Socket"), false)),
            );
        }
        if sk.count < sk.max {
            let (iid, n) = (it.item_id.clone(), sk.count + 1);
            head = head.child(
                div()
                    .id("d-sock-inc")
                    .on_click(cx.listener(move |app, _, _, cx| app.set_item_sockets(iid.clone(), n, cx)))
                    .child(ui::button(th, ui::t("+ Socket"), false)),
            );
        }
        card = card.child(head);
        for sel in &sk.selects {
            card = card.child(div().py_0p5().child(sel.clone()));
        }
    }

    // Contribuição do item seleccionado (equipado). O start_contrib é disparado
    // no clique/hover; aqui só se lê o cache. (t86 = dono do bloco upgrades abaixo.)
    if it.container == "equipment" {
        let key = format!("item:{}", it.item_id);
        // Snapshot passado pelo ExileApp::render (ler a entidade aqui faz
        // panic: o ExileApp está em update durante o render).
        let _ = &key;
        let state = sel_contrib.unwrap_or(ContribState::Pending);
        let host = cx.entity().downgrade();
        let toggle: ui::SectionToggle = std::rc::Rc::new(move |id, _w, app| {
            let _ = host.update(app, |exile, cx| exile.toggle_delta_section(id, cx));
        });
        card = card.child(div().h(px(1.0)).bg(th.line_0).my_1());
        card = card.child(ui::delta_sections_block(
            th,
            ui::t("If you remove this you lose:"),
            &state,
            &extras.collapsed,
            toggle,
        ));
    }

    // Zona de upgrades do stash (dono: t86) — filtra a última pesquisa por slot.
    card = card.child(div().h(px(1.0)).bg(th.line_0).my_1());
    card = card.child(crate::upgrades_panel::for_slot(th, it.slot.as_deref(), upgrades, cx));

    div()
        .id("item-detail")
        .size_full()
        .overflow_y_scroll()
        .child(card)
        .into_any_element()
}

/// Fingerprint dos candidatos/equipados por slot — muda só quando a lista muda.
fn slot_selects_fingerprint(game: &str, items: &[ItemView]) -> String {
    let mut s = String::new();
    s.push_str(game);
    s.push('|');
    for def in equip_slot_defs(game) {
        let current = items
            .iter()
            .find(|it| item_occupies(it, &def))
            .map(|it| it.item_id.as_str())
            .unwrap_or("");
        s.push_str(&def.key);
        s.push(':');
        s.push_str(current);
        s.push('|');
        let mut cands: Vec<&str> = items
            .iter()
            .filter(|it| item_matches_kind(it, def.kind))
            .map(|it| it.item_id.as_str())
            .collect();
        cands.sort_unstable();
        for c in cands {
            s.push_str(c);
            s.push(',');
        }
        s.push(';');
    }
    s
}

/// Cria / actualiza os `Select` por slot (só quando o fingerprint muda).
pub(crate) fn sync_slot_selects(
    app: &mut ExileApp,
    items: &[ItemView],
    cx: &mut Context<ExileApp>,
) {
    let game = app.settings.game.clone();
    let fp = slot_selects_fingerprint(&game, items);
    if fp == app.slot_selects_fp && !app.slot_selects.is_empty() {
        return;
    }
    app.slot_selects_fp = fp;
    let theme = app.theme.clone();
    let defs = equip_slot_defs(&game);
    let host = cx.entity();

    for def in defs {
        let opts: Vec<SelectOption> = items
            .iter()
            .filter(|it| item_matches_kind(it, def.kind))
            .map(select_option_for)
            .collect();
        let selected = items
            .iter()
            .find(|it| item_occupies(it, &def))
            .map(|it| it.item_id.clone())
            .unwrap_or_default();
        let scope = def.key.clone();

        if let Some(sel) = app.slot_selects.get(&def.key).cloned() {
            sel.update(cx, |s, cx| {
                s.set_theme(theme.clone());
                s.set_options(opts, cx);
                s.set_selected(selected, cx);
            });
            crate::select_preview_ui::wire_select_preview(
                &host,
                &sel,
                core::select_preview::PreviewContext::Slot,
                scope,
                cx,
            );
        } else {
            let sel = Select::new(cx);
            let api_slot = def.api_slot.to_string();
            let slot_x = def.x;
            let scope_sub = scope.clone();
            let def_for_occ = EquipSlotDef {
                key: def.key.clone(),
                label: def.label,
                kind: def.kind,
                api_slot: def.api_slot,
                x: def.x,
            };
            sel.update(cx, |s, cx| {
                s.set_theme(theme.clone());
                s.set_placeholder(ui::t("— empty —"));
                s.set_options(opts, cx);
                s.set_selected(selected, cx);
            });
            crate::select_preview_ui::wire_select_preview(
                &host,
                &sel,
                core::select_preview::PreviewContext::Slot,
                scope.clone(),
                cx,
            );
            cx.subscribe(&sel, move |app, sel, ev, cx| {
                match ev {
                    SelectEvent::Changed(item_id) => {
                        let item_id = item_id.trim().to_string();
                        if item_id.is_empty() {
                            return;
                        }
                        let game = crate::auth::game();
                        let slot = api_slot.clone();
                        let iid = item_id.clone();
                        let x = slot_x;
                        app.selected_item = Some(item_id);
                        app.slot_selects_fp.clear();
                        app.apply_edit(cx, move |conn, ch| {
                            core::build_edit::set_slot_item_at(conn, &game, ch, &slot, x, &iid)
                        });
                    }
                    SelectEvent::Hovered(Some(option_id)) => {
                        let items = app.vc_items.clone().unwrap_or_default();
                        // Actual = o que ocupa o slot (nunca a opção hovered).
                        // Cruza com selected() do Select como fallback de id.
                        let cur = items.iter().find(|it| item_occupies(it, &def_for_occ));
                        let selected_id = sel.read(cx).selected().to_string();
                        let current_id = cur
                            .map(|it| it.item_id.clone())
                            .filter(|id| !id.is_empty())
                            .unwrap_or(selected_id);
                        let cur_label = cur
                            .map(|it| it.label())
                            .or_else(|| {
                                item_by_id(&items, &current_id).map(|it| it.label())
                            })
                            .unwrap_or_else(|| "—".into());
                        let cur_mods = cur
                            .map(item_mod_texts)
                            .or_else(|| item_by_id(&items, &current_id).map(item_mod_texts))
                            .unwrap_or_default();
                        let opt = item_by_id(&items, option_id);
                        let opt_label = opt
                            .map(|it| it.label())
                            .unwrap_or_else(|| option_id.clone());
                        let opt_mods = opt.map(item_mod_texts).unwrap_or_default();
                        app.schedule_select_preview(
                            core::select_preview::PreviewContext::Slot,
                            scope_sub.clone(),
                            current_id,
                            option_id.clone(),
                            cur_label,
                            opt_label,
                            cur_mods,
                            opt_mods,
                            cx,
                        );
                    }
                    SelectEvent::Hovered(None) => {}
                }
            })
            .detach();
            app.slot_selects.insert(def.key, sel);
        }
    }
}

/// ABA "Equipar": um `ui::Select` por slot (gear, frascos, viscera).
fn render_equipar_tab(
    th: &Theme,
    game: &str,
    slot_selects: &HashMap<String, Entity<Select>>,
    jewel_rows: &[core::account::jewel_edit::JewelSocketRow],
    jewel_selects: &HashMap<String, Entity<Select>>,
    cx: &mut Context<ExileApp>,
) -> AnyElement {
    let mut col = div().flex().flex_col().gap_0p5();

    col = col.child(
        div()
            .text_color(th.ramp_3)
            .font_family(FONT)
            .text_size(px(11.0))
            .pb_1()
            .child(ui::t("EQUIP")),
    );

    for def in equip_slot_defs(game) {
        let mut row = div()
            .flex()
            .items_center()
            .gap_2()
            .px_2()
            .py_1()
            .rounded_xs()
            .bg(th.surface_card)
            .border_1()
            .border_color(th.line_0);

        row = row.child(
            div()
                .w(px(100.0))
                .flex_shrink_0()
                .text_color(th.ramp_3)
                .font_family(FONT)
                .text_size(px(11.0))
                .child(SharedString::from(def.label.to_string())),
        );

        // Sempre Select (mesmo vazio) — Viscera/frascos vazios ficam escolhíveis.
        if let Some(sel) = slot_selects.get(&def.key) {
            row = row.child(div().flex_1().min_w(px(140.0)).child(sel.clone()));
        } else {
            row = row.child(
                div()
                    .flex_1()
                    .text_color(th.ramp_3)
                    .font_family(FONT)
                    .text_size(px(12.0))
                    .child("…"),
            );
        }

        col = col.child(row);
    }

    col = col.child(render_tree_jewels_section(th, jewel_rows, jewel_selects, cx));
    col.into_any_element()
}

/// ItemView mínimo a partir duma candidata (p/ ItemTip).
fn item_view_from_cand(c: &core::account::jewel_edit::JewelCand) -> ItemView {
    ItemView {
        item_id: c.id.clone(),
        slot: Some("PassiveJewels".into()),
        rarity: Some(c.rarity.clone()),
        name: Some(c.name.clone()),
        base_type: Some(c.base_type.clone()),
        ilvl: c.raw.get("ilvl").and_then(|v| v.as_i64()),
        quality: None,
        corrupted: c.raw.get("corrupted").and_then(|v| v.as_bool()).unwrap_or(false),
        icon: c.icon.clone(),
        properties: Vec::new(),
        requirements: Vec::new(),
        mods: c
            .mods
            .iter()
            .enumerate()
            .map(|(i, t)| ModLineView {
                line_index: i as i64,
                kind: "explicit".into(),
                text: t.clone(),
                template: t.clone(),
                values: "[]".into(),
                active: true,
                ..Default::default()
            })
            .collect(),
        sockets: Vec::new(),
        container: "jewels".into(),
        x: c.raw.get("x").and_then(|v| v.as_i64()),
    }
}

/// Fingerprint dos sockets/candidatas de jewel — evita re-sync a cada frame.
fn jewel_selects_fingerprint(
    rows: &[core::account::jewel_edit::JewelSocketRow],
    cands: &[core::account::jewel_edit::JewelCand],
) -> String {
    let mut s = String::new();
    for r in rows {
        s.push_str(&format!(
            "{}:{}:{};",
            r.socket_index,
            r.allocated as u8,
            r.jewel.as_ref().map(|j| j.id.as_str()).unwrap_or("")
        ));
    }
    s.push('|');
    let mut ids: Vec<&str> = cands.iter().map(|c| c.id.as_str()).collect();
    ids.sort_unstable();
    for id in ids {
        s.push_str(id);
        s.push(',');
    }
    s
}

/// Cria / actualiza os `Select` por socket de jewel.
pub(crate) fn sync_jewel_selects(
    app: &mut ExileApp,
    rows: &[core::account::jewel_edit::JewelSocketRow],
    cands: &[core::account::jewel_edit::JewelCand],
    cx: &mut Context<ExileApp>,
) {
    let fp = jewel_selects_fingerprint(rows, cands);
    if fp == app.jewel_selects_fp && !app.jewel_selects.is_empty() {
        return;
    }
    app.jewel_selects_fp = fp;
    let theme = app.theme.clone();
    let host = cx.entity();

    let mut opts: Vec<SelectOption> = vec![SelectOption::new(
        core::account::jewel_edit::EMPTY_JEWEL_ID,
        ui::t("Empty"),
    )];
    // Dedup por id (socketed + stash).
    let mut seen = std::collections::HashSet::new();
    for c in cands {
        if seen.insert(c.id.clone()) {
            let mut opt = SelectOption::new(c.id.clone(), c.name.clone());
            opt = opt.with_rarity(c.rarity.clone());
            opts.push(opt);
        }
    }

    for row in rows {
        let key = format!("Jewel#{}", row.socket_index);
        let selected = row
            .jewel
            .as_ref()
            .map(|j| j.id.clone())
            .unwrap_or_else(|| core::account::jewel_edit::EMPTY_JEWEL_ID.to_string());
        let socket_index = row.socket_index;
        let allocated = row.allocated;

        if let Some(sel) = app.jewel_selects.get(&key).cloned() {
            sel.update(cx, |s, cx| {
                s.set_theme(theme.clone());
                s.set_options(opts.clone(), cx);
                s.set_selected(selected, cx);
            });
            crate::select_preview_ui::wire_select_preview(
                &host,
                &sel,
                core::select_preview::PreviewContext::Jewel,
                key.clone(),
                cx,
            );
        } else {
            let sel = Select::new(cx);
            let scope = key.clone();
            sel.update(cx, |s, cx| {
                s.set_theme(theme.clone());
                s.set_placeholder(ui::t("Empty"));
                s.set_options(opts.clone(), cx);
                s.set_selected(selected, cx);
            });
            crate::select_preview_ui::wire_select_preview(
                &host,
                &sel,
                core::select_preview::PreviewContext::Jewel,
                scope.clone(),
                cx,
            );
            let _ = allocated; // UI cinzenta; edição de draft continua permitida.
            cx.subscribe(&sel, move |app, sel, ev, cx| {
                match ev {
                    SelectEvent::Changed(item_id) => {
                        let iid = item_id.trim().to_string();
                        app.jewel_selects_fp.clear();
                        app.apply_jewel_edit(socket_index, Some(iid), cx);
                    }
                    SelectEvent::Hovered(Some(option_id)) => {
                        // Actual = jewel no socket (vc_jewel_rows), NUNCA a opção.
                        // selected() só confirma; se divergir, manda o socket.
                        let (current_id, cur_label, cur_mods) =
                            jewel_current_in_socket(app, socket_index);
                        // selected() deve bater com o socket; se o select ainda
                        // não sincronizou, manda sempre o socket (não a opção).
                        let _ = sel.read(cx).selected();
                        let (opt_label, opt_mods) =
                            jewel_label_mods_by_id(app, option_id);
                        app.schedule_select_preview(
                            core::select_preview::PreviewContext::Jewel,
                            scope.clone(),
                            current_id,
                            option_id.clone(),
                            cur_label,
                            opt_label,
                            cur_mods,
                            opt_mods,
                            cx,
                        );
                    }
                    SelectEvent::Hovered(None) => {}
                }
            })
            .detach();
            app.jewel_selects.insert(key, sel);
        }
    }
}

/// Secção «Jewels da árvore»: uma linha por socket.
fn render_tree_jewels_section(
    th: &Theme,
    rows: &[core::account::jewel_edit::JewelSocketRow],
    jewel_selects: &HashMap<String, Entity<Select>>,
    cx: &mut Context<ExileApp>,
) -> AnyElement {
    let mut col = div().flex().flex_col().gap_0p5().mt_3();
    col = col.child(
        div()
            .text_color(th.ramp_3)
            .font_family(FONT)
            .text_size(px(11.0))
            .pb_1()
            .child(ui::t("TREE JEWELS")),
    );

    // `list_jewel_sockets` já devolve só alocados; filtro defensivo na UI.
    let rows: Vec<_> = rows.iter().filter(|r| r.allocated).collect();
    if rows.is_empty() {
        return col
            .child(
                div()
                    .text_color(th.ramp_3)
                    .font_family(FONT)
                    .text_size(px(12.0))
                    .child(ui::t("No jewel sockets allocated in this tree.")),
            )
            .into_any_element();
    }

    let host = cx.entity();
    for row in rows {
        let key = format!("Jewel#{}", row.socket_index);
        let label = ui::tf("Socket {}", &[&(row.socket_index + 1)]);
        let tip_cand = row.jewel.clone();

        let mut row_el = div()
            .id(SharedString::from(format!("jewel-sock-{}", row.socket_index)))
            .flex()
            .items_center()
            .gap_2()
            .px_2()
            .py_1()
            .rounded_xs()
            .bg(th.surface_card)
            .border_1()
            .border_color(th.line_0);

        // Ícone da jewel actual (ou placeholder).
        let ico = item_ico(th, tip_cand.as_ref().and_then(|c| c.icon.as_deref()), 28.0, 28.0);
        row_el = row_el.child(ico);

        row_el = row_el.child(
            div()
                .w(px(72.0))
                .flex_shrink_0()
                .text_color(th.ramp_2)
                .font_family(FONT)
                .text_size(px(11.0))
                .child(SharedString::from(label)),
        );

        if let Some(sel) = jewel_selects.get(&key) {
            let sock = row.socket_index;
            let mut sel_wrap = div()
                .id(SharedString::from(format!("jewel-sel-{sock}")))
                .flex_1()
                .min_w(px(140.0))
                .child(sel.clone());
            if let Some(c) = tip_cand {
                let tip_it = item_view_from_cand(&c);
                let tip_th = th.clone();
                let host_obs = host.clone();
                sel_wrap = sel_wrap.tooltip(move |_w, app| {
                    app.new(|cx| {
                        ItemTip::new(
                            tip_it.clone(),
                            tip_th.clone(),
                            None,
                            "",
                            Some(host_obs.clone()),
                            cx,
                        )
                    })
                    .into()
                });
            }
            row_el = row_el.child(sel_wrap);
        } else {
            row_el = row_el.child(
                div()
                    .flex_1()
                    .text_color(th.ramp_3)
                    .font_family(FONT)
                    .text_size(px(12.0))
                    .child("…"),
            );
        }

        col = col.child(row_el);
    }

    col.into_any_element()
}

/// ABA "Disponíveis": lista legível do pool de items da personagem.
/// Aqui o utilizador pode adicionar/apagar items (só os 'user').
fn render_disponiveis_tab(
    th: &Theme,
    items: &[ItemView],
    selected: &Option<String>,
    attrs: Option<ui::Attributes>,
    cx: &mut Context<ExileApp>,
) -> AnyElement {
    let mut col = div().flex().flex_col().gap_0p5();

    col = col.child(
        div()
            .flex()
            .items_center()
            .justify_between()
            .pb_1()
            .child(
                div()
                    .text_color(th.ramp_3)
                    .font_family(FONT)
                    .text_size(px(11.0))
                    .child(ui::t("AVAILABLE")),
            )
            .child(
                // Botão "Adicionar item" — MVP: abre prompt para colar texto do item
                div()
                    .id("items-add-item-btn")
                    .cursor_pointer()
                    .px_2()
                    .py_1()
                    .bg(th.surface_card_header)
                    .border_1()
                    .border_color(th.border_subtle)
                    .rounded_sm()
                    .text_color(th.fg_0)
                    .font_family(FONT)
                    .text_size(px(11.0))
                    .hover(|s| s.bg(th.surface_hover))
                    .child(ui::t("+ Add item"))
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.add_item_from_clipboard(cx);
                    })),
            ),
    );

    // ABA "Disponíveis" = TODOS os itens (equipados + pool). Os equipados/API
    // mostram-se mas NÃO se apagam; só os adicionados pelo user (item_id "user:…").
    let host = cx.entity();
    for (i, it) in items.iter().enumerate() {
        let slot = it.slot.clone().unwrap_or_default();
        let is_sel = selected.as_deref() == Some(it.item_id.as_str());
        let iid = it.item_id.clone();
        let tip_it = it.clone();
        let base = it.base_type.clone().unwrap_or_default();
        let has_name = it.name.as_deref().is_some_and(|n| !n.is_empty());
        // Só os itens do user (item_id "user:…") são apagáveis.
        let is_user = it.item_id.starts_with("user:");
        let is_equip = it.container == "equipment";
        let contrib_key = if is_equip {
            format!("item:{}", iid)
        } else {
            format!("equip:{}", iid)
        };
        let contrib_header: SharedString = equip_delta_header(is_equip, &slot).into();

        let mut row = div()
            .id(SharedString::from(format!("item-row-{i}")))
            .flex()
            .items_center()
            .gap_3()
            .px_2()
            .py_1()
            .rounded_xs()
            .cursor_pointer()
            .bg(if is_sel { th.surface_card_header } else { th.surface_card })
            .border_1()
            .border_color(if is_sel { th.focus } else { th.line_0 })
            .hover(|s| s.bg(th.surface_hover))
            .on_mouse_move(cx.listener({
                let key = contrib_key.clone();
                move |app, _, _, cx| {
                    app.start_contrib(key.clone(), cx);
                }
            }))
            .tooltip({
                let host = host.clone();
                let key = contrib_key.clone();
                let header = contrib_header.clone();
                move |_w, app| {
                    let th = host.read_with(app, |exile, _| exile.theme.clone());
                    let tip_it = tip_it.clone();
                    let key = key.clone();
                    let header = header.clone();
                    let host_obs = host.clone();
                    app.new(move |cx| {
                        ItemTip::new(tip_it, th, Some(key), header, Some(host_obs), cx)
                    })
                    .into()
                }
            });

        row = row.child(
            div()
                .w(px(90.0))
                .flex_shrink_0()
                .text_color(th.ramp_3)
                .font_family(FONT)
                .text_size(px(11.0))
                .child(SharedString::from(slot_label(&slot).to_string())),
        );
        row = row.child(item_ico(th, it.icon.as_deref(), 28.0, 28.0));
        row = row.child(
            div()
                .flex_1()
                .text_color(rarity_color(th, it.rarity.as_deref()))
                .font_family(FONT)
                .text_size(px(13.0))
                .child(SharedString::from(it.label())),
        );
        if let Some(s) = item_sockets_el(th, it, &format!("row-sk-{i}"), 9.0, true) {
            row = row.child(div().flex_none().child(s));
        }
        row = row.child(
            div()
                .text_color(th.ramp_3)
                .font_family(FONT)
                .text_size(px(12.0))
                .child(SharedString::from(if has_name { base } else { String::new() })),
        );
        // Requisitos que a personagem ainda não cumpre (nível/atributos).
        if let Some(have) = &attrs {
            let unmet = ui::unmet_requirements(
                it.requirements.iter().map(|r| (r.name.as_str(), r.value.as_str())),
                have,
            );
            row = row.children(ui::req_badge(th, &unmet));
        }

        // Botão apagar (só para items 'user') ou ícone cadeado para 'api'
        if is_user {
            let iid_clone = iid.clone();
            row = row.child(
                div()
                    .id(SharedString::from(format!("item-del-{i}")))
                    .cursor_pointer()
                    .px_1()
                    .text_color(th.bad)
                    .font_family(FONT)
                    .text_size(px(12.0))
                    .hover(|s| s.text_color(th.fg_0))
                    .child("🗑")
                    .on_click(cx.listener(move |app, _, _, cx| {
                        let game = crate::auth::game();
                        let ch = app.active_char_name(cx).unwrap_or_default();
                        let item_id = iid_clone.clone();
                        app.apply_edit(cx, move |conn, ch| {
                            core::build_edit::delete_user_item(conn, &game, ch, &item_id)
                        });
                    })),
            );
        } else {
            row = row.child(
                div()
                    .px_1()
                    .text_color(th.ramp_3)
                    .font_family(FONT)
                    .text_size(px(12.0))
                    .child("🔒"),
            );
        }

        row = row.on_click(cx.listener({
            let key = contrib_key.clone();
            move |app, _, _, cx| {
                if app.selected_item.as_deref() == Some(iid.as_str()) {
                    app.selected_item = None;
                    cx.notify();
                    return;
                }
                app.selected_item = Some(iid.clone());
                app.start_contrib(key.clone(), cx);
                cx.notify();
            }
        }));

        col = col.child(row);
    }

    col.into_any_element()
}

pub fn render(
    th: &Theme,
    game: &str,
    active: Option<String>,
    selected: Option<String>,
    items_subtab: u8,
    slot_selects: &HashMap<String, Entity<Select>>,
    jewel_selects: &HashMap<String, Entity<Select>>,
    jewel_rows: &[core::account::jewel_edit::JewelSocketRow],
    sel_contrib: Option<ContribState>,
    upgrades: &crate::stash_screen::UpgradesLoad,
    stash_tabs: &crate::stash_screen::TabsLoad,
    upgrade_rules: &core::account::upgrades::UpgradeRules,
    items: &[ItemView],
    extras: &crate::item_editor::ItemsExtras,
    charm_slots: Option<&ui::CharmSlotsSpec>,
    cx: &mut Context<ExileApp>,
) -> AnyElement {

    // ── Coluna 1: boneco de equipamento (imagens tipo jogo) ────────────────
    // Fica SÓ com o boneco; a lista legível passa p/ a coluna própria ao lado
    // (pedido do user: items de cima e lista de baixo em colunas separadas).
    let mut dollcol = div()
        .id("items-doll")
        .flex()
        .flex_col()
        .gap_2()
        .p_3()
        .w(px(580.0))
        .flex_shrink_0()
        .h_full()
        .overflow_y_scroll()
        .border_r_1()
        .border_color(th.border_subtle)
        .font_family(FONT)
        .text_color(th.fg_0)
        .child(
            div()
                .text_color(th.c_rare)
                .font_family(FONT)
                .text_size(px(20.0))
                .child(ui::t("Items")),
        )
        .child(set_bar(th, &load_sets(&active), cx));

    if active.is_none() {
        return dollcol
            .child(
                div()
                    .text_color(th.ramp_3)
                    .text_size(px(12.0))
                    .child(ui::t("Open a build in the Builds tab.")),
            )
            .into_any_element();
    }
    if items.is_empty() {
        return dollcol
            .child(
                div()
                    .text_color(th.ramp_3)
                    .text_size(px(12.0))
                    .child(ui::t("No equipment.")),
            )
            .into_any_element();
    }

    dollcol = dollcol.child(doll(th, game, &items, &selected, upgrades, charm_slots, cx));

    // ── Coluna 2: sub-tabs "Equipar" / "Disponíveis" ─────────────────────────
    let mut listcol = div()
        .id("items-list")
        .flex()
        .flex_col()
        .gap_0p5()
        .p_3()
        .flex_1()
        .h_full()
        .overflow_y_scroll()
        .border_r_1()
        .border_color(th.border_subtle)
        .font_family(FONT);

    // Abas no topo da coluna do meio
    let tab_labels = [ui::t("Equip"), ui::t("Available")];
    let mut mid_tabs = div().flex().gap_1().mb_2();
    for (idx, label) in tab_labels.iter().enumerate() {
        let is_active = items_subtab == idx as u8;
        let idx_u8 = idx as u8;
        mid_tabs = mid_tabs.child(
            div()
                .id(SharedString::from(format!("items-tab-{idx}")))
                .px_3()
                .py_1()
                .rounded_sm()
                .border_1()
                .border_color(if is_active { th.focus } else { th.line_1 })
                .bg(if is_active { th.surface_card_header } else { th.surface_card })
                .text_color(if is_active { th.fg_0 } else { th.ramp_2 })
                .font_family(FONT)
                .text_size(px(11.0))
                .cursor_pointer()
                .hover(|s| s.bg(th.surface_hover))
                .child(SharedString::from(label.to_string()))
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.items_subtab = idx_u8;
                    cx.notify();
                })),
        );
    }
    listcol = listcol.child(mid_tabs);

    // Conteúdo da aba ativa
    if items_subtab == 0 {
        // ABA "Equipar": ui::Select por slot + jewels da árvore
        listcol = listcol.child(render_equipar_tab(
            th,
            game,
            slot_selects,
            jewel_rows,
            jewel_selects,
            cx,
        ));
    } else {
        // ABA "Disponíveis": lista legível do pool (movida daqui)
        listcol = listcol.child(render_disponiveis_tab(th, &items, &selected, extras.attrs, cx));
    }

    // ── Coluna 3: detalhe do item OU painel de upgrades (sem selecção) ─────
    let sel_item = selected
        .as_deref()
        .and_then(|id| items.iter().find(|it| it.item_id == id));
    let right_body: AnyElement = match sel_item {
        Some(it) => div()
            .flex()
            .flex_col()
            .gap_1()
            .size_full()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .id("items-detail-back")
                            .cursor_pointer()
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.selected_item = None;
                                cx.notify();
                            }))
                            .child(ui::button(th, ui::t("← Suggested upgrades"), false)),
                    )
                    .child(
                        div()
                            .text_color(th.ramp_3)
                            .font_family(FONT)
                            .text_size(px(11.0))
                            .child(ui::t("Click the selected item again to deselect it.")),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .child(item_detail(th, it, sel_contrib, upgrades, extras, cx)),
            )
            .into_any_element(),
        None => div()
            .id("items-right-upgrades")
            .flex()
            .flex_col()
            .gap_2()
            .p_2()
            .size_full()
            .min_h_0()
            .child(
                div()
                    .flex_none()
                    .text_color(th.ramp_3)
                    .font_family(FONT)
                    .text_size(px(12.0))
                    .child(ui::t("Select an item to edit — or see upgrades below.")),
            )
            .child(crate::upgrades_panel::suggested_panel(
                th, game, stash_tabs, upgrades, upgrade_rules, cx,
            ))
            .into_any_element(),
    };
    let right = div().flex_1().h_full().p_1().child(right_body);

    let mut root = div()
        .id("items-screen")
        .relative()
        .flex()
        .size_full()
        .child(dollcol)
        .child(listcol)
        .child(right);
    if let Some((view, actions)) = &extras.editor {
        root = root.child(ui::item_editor_modal(th, view, actions));
    }
    root.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::build_view::{SocketedMod, SocketedView};

    fn line(i: i64, kind: &str, text: &str, flags: &[&str]) -> ModLineView {
        ModLineView {
            line_index: i,
            kind: kind.into(),
            text: text.into(),
            template: text.into(),
            values: "[]".into(),
            active: true,
            flags: flags.iter().map(|f| f.to_string()).collect(),
            link_ref: None,
            inactive: false,
        }
    }

    fn item(mods: Vec<ModLineView>, sockets: Vec<SocketView>) -> ItemView {
        ItemView {
            item_id: "i".into(),
            slot: Some("Helm".into()),
            rarity: Some("rare".into()),
            name: None,
            base_type: Some("Helm".into()),
            ilvl: None,
            quality: None,
            corrupted: false,
            icon: None,
            properties: vec![],
            requirements: vec![],
            mods,
            sockets,
            container: "equipment".into(),
            x: None,
        }
    }

    /// Secções pela ordem do jogo; runas nunca se misturam com os explicit.
    #[test]
    fn mod_sections_follow_game_order() {
        let mut off = line(9, "explicit", "Off", &[]);
        off.active = false;
        let it = item(
            vec![
                line(0, "explicit", "X", &[]),
                line(1, "rune", "R", &[]),
                line(2, "implicit", "I", &[]),
                line(3, "explicit", "C", &["crafted"]),
                line(4, "bonded", "B", &[]),
                line(5, "enchant", "E", &[]),
                line(6, "fractured", "F", &[]),
                line(7, "explicit", "D", &["desecrated"]),
                off,
            ],
            vec![],
        );
        let secs = mod_sections(&it, false);
        let texts = |i: usize| secs[i].iter().map(|(m, _)| m.text.as_str()).collect::<Vec<_>>();
        assert_eq!(texts(0), ["E", "R", "B"]);
        assert_eq!(texts(1), ["I"]);
        assert_eq!(texts(2), ["X", "C", "F", "D"]);
        let kinds: Vec<_> = secs[2].iter().map(|(_, k)| *k).collect();
        assert_eq!(kinds, [ModKind::Explicit, ModKind::Crafted, ModKind::Fractured, ModKind::Desecrated]);
        assert!(mod_kind_tag(ModKind::Fractured).is_some());
        assert!(mod_kind_tag(ModKind::Explicit).is_none());
    }

    #[test]
    fn socket_specs_links_and_socketed() {
        let poe1 = vec![
            SocketView { group: 0, colour: Some("R".into()), kind: None, item: None },
            SocketView { group: 0, colour: Some("G".into()), kind: None, item: None },
            SocketView { group: 1, colour: Some("B".into()), kind: None, item: None },
        ];
        let s = socket_specs(&poe1);
        assert_eq!(s.iter().map(|x| x.linked_next).collect::<Vec<_>>(), [true, false, false]);

        let poe2 = vec![
            SocketView {
                group: 0,
                colour: None,
                kind: Some("rune".into()),
                item: Some(SocketedView {
                    name: "Iron Rune".into(),
                    kind: "rune".into(),
                    icon: None,
                    mods: vec![
                        SocketedMod { kind: ModKind::Rune, text: "+10% Armour".into(), inactive: false },
                        SocketedMod { kind: ModKind::Bonded, text: "+5 Life".into(), inactive: true },
                    ],
                }),
            },
            SocketView { group: 1, colour: None, kind: Some("rune".into()), item: None },
        ];
        let s = socket_specs(&poe2);
        assert!(!s[0].linked_next);
        let it = s[0].item.as_ref().unwrap();
        assert_eq!(it.name, "Iron Rune");
        assert_eq!(it.mods.iter().map(|m| (m.bonded, m.inactive)).collect::<Vec<_>>(), [(false, false), (true, true)]);
        assert!(s[1].item.is_none());
        assert!(item_sockets_el(&Theme::dark(), &item(vec![], vec![]), "x", 10.0, false).is_none());
    }
}
