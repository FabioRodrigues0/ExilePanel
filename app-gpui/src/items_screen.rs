//! Ecrã Items — master-detail: à ESQUERDA todo o equipamento da personagem
//! (lista legível, estilo PoB Redux / o antigo tab de Tauri); seleciona-se um
//! item e à DIREITA abre o seu detalhe + edição (qualidade, ligar/desligar
//! mods). Lê do read-model normalizado (`core::build_view::items`), a mesma
//! fonte do cálculo; editar muta o rascunho e recalcula.
use crate::ExileApp;
use core::build_view::{ItemView, ModLineView, PropView};
use gpui::{
    div, img, linear_color_stop, linear_gradient, prelude::*, px, rgb, AnyElement, Context, Hsla,
    SharedString,
};
use ui::theme::Theme;
use ui::FONT;

/// Cores FIXAS do jogo p/ o tooltip de item (NÃO vêm do theme — o tooltip
/// replica a caixa de item do PoE, como o price-check; não devem mudar com o
/// tema, nota do user).
mod game {
    pub const BG: u32 = 0x0a0a0a;
    pub const NORMAL: u32 = 0xc8c8c8;
    pub const MAGIC: u32 = 0x8888ff;
    pub const RARE: u32 = 0xffff77;
    pub const UNIQUE: u32 = 0xaf6025;
    pub const BASE: u32 = 0x7f7f7f;
    pub const MOD: u32 = 0x8888ff; // azul dos mods (augmented)
    pub const IMPLICIT: u32 = 0x8888ff;
    pub const CORRUPT: u32 = 0xd20000;
    pub const CRAFTED: u32 = 0xb4c9ff; // mods craftados (bancada) — azul claro, como no PoB/jogo
    pub const FRACTURED: u32 = 0xa29162; // mods fraturados — tom tan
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
pub(crate) struct ItemTip {
    pub it: ItemView,
}

impl gpui::Render for ItemTip {
    fn render(&mut self, _w: &mut gpui::Window, _cx: &mut Context<Self>) -> impl IntoElement {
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

        // Propriedades (Armadura / Escudo de Energia / Qualidade / …) do JSON.
        let props: Vec<&PropView> =
            it.properties.iter().filter(|p| !p.name.is_empty()).collect();
        let mut has_meta = false;
        for p in &props {
            has_meta = true;
            let vcolor = if p.name.eq_ignore_ascii_case("Quality") { game::MOD } else { white };
            let mut row = div().flex().gap_1().items_baseline().text_size(px(12.0));
            if p.values.is_empty() {
                row = row.child(div().text_color(rgb(game::BASE)).child(SharedString::from(p.name.clone())));
            } else {
                row = row
                    .child(div().text_color(rgb(game::BASE)).child(SharedString::from(format!("{}:", p.name))))
                    .child(div().text_color(rgb(vcolor)).child(SharedString::from(p.values.join(", "))));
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
                    .child(div().text_color(rgb(game::BASE)).child("Nível do item:"))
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
                        .child(SharedString::from(format!("Qualidade: +{q}%"))),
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
                    format!("Nível {}", r.value)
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
                    .child(SharedString::from(format!("Requer {}", req_parts.join(", ")))),
            );
        }

        let impls: Vec<&ModLineView> =
            it.mods.iter().filter(|m| m.active && m.kind.eq_ignore_ascii_case("implicit")).collect();
        let expls: Vec<&ModLineView> =
            it.mods.iter().filter(|m| m.active && !m.kind.eq_ignore_ascii_case("implicit")).collect();

        if !impls.is_empty() {
            if has_meta {
                body = body.child(sep());
            }
            for m in &impls {
                body = body.child(
                    div()
                        .w_full()
                        .text_color(rgb(game::IMPLICIT))
                        .text_size(px(12.5))
                        .child(SharedString::from(m.text.clone())),
                );
            }
        }
        if !expls.is_empty() {
            if has_meta || !impls.is_empty() {
                body = body.child(sep());
            }
            for m in &expls {
                // Cor por tipo de mod: craftado (bancada) azul-claro, fraturado
                // tan, resto azul normal. (Os dados só trazem kind='crafted'
                // depois de re-importar — ver importer; o tooltip já está pronto.)
                let mc = if m.kind.eq_ignore_ascii_case("crafted") {
                    game::CRAFTED
                } else if m.kind.eq_ignore_ascii_case("fractured") {
                    game::FRACTURED
                } else {
                    game::MOD
                };
                body = body.child(
                    div()
                        .w_full()
                        .text_color(rgb(mc))
                        .text_size(px(12.5))
                        .child(SharedString::from(m.text.clone())),
                );
            }
        }
        if it.corrupted {
            body = body.child(sep());
            body = body.child(
                div().text_color(rgb(game::CORRUPT)).text_size(px(12.0)).child("Corrompido"),
            );
        }

        div()
            .flex()
            .flex_col()
            .w(px(340.0))
            .bg(rgb(game::BG))
            .border_1()
            .border_color(rgb(mix(rc, 0.6)))
            .font_family(FONT)
            .child(header)
            .child(body)
    }
}

/// Ícone do item: `img()` do ficheiro em cache (ver `crate::icons`) ou um
/// quadrado-placeholder enquanto não há arte (personagens de PoB, ou ainda a
/// descarregar).
fn item_ico(th: &Theme, url: Option<&str>, w: f32, h: f32) -> AnyElement {
    // O download guarda pelo URL RESOLVIDO (PoB `.dds` → poe2db `.webp`); por isso
    // resolver primeiro, senão o `.dds` cru nunca bate na cache.
    // `object_fit: Contain` faz a imagem adaptar-se à célula: enche a largura
    // (ex. cinto largo) ou a altura (ex. arma/escudo altos) mantendo o rácio.
    if let Some(path) = url
        .and_then(crate::icons::resolve)
        .and_then(|r| crate::icons::cached(&r))
    {
        return img(path)
            .w(px(w))
            .h(px(h))
            .object_fit(gpui::ObjectFit::Contain)
            .rounded_sm()
            .into_any_element();
    }
    div()
        .w(px(w))
        .h(px(h))
        .flex_shrink_0()
        .bg(th.bg_2)
        .border_1()
        .border_color(th.line_0)
        .rounded_sm()
        .into_any_element()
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
        "Weapon" | "Weapon1" => "Arma",
        "Offhand" | "Weapon2" => "Secundária",
        "Helm" => "Capacete",
        "BodyArmour" => "Peito",
        "Gloves" => "Luvas",
        "Boots" => "Botas",
        "Amulet" => "Amuleto",
        "Ring" => "Anel E",
        "Ring2" => "Anel D",
        "Belt" => "Cinto",
        "Flask" => "Frasco",
        "Charm" => "Amuleto menor",
        "Trinket" => "Bugiganga",
        other => other,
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
    let mut v = core::build_view::items(&conn, &crate::auth::game(), name).unwrap_or_default();
    v.sort_by_key(|it| slot_rank(it.slot.as_deref().unwrap_or("")));
    v
}

/// Item sets da personagem: (nome, ativo).
pub(crate) fn load_sets(active: &Option<String>) -> Vec<(String, bool)> {
    let Some(name) = active else {
        return Vec::new();
    };
    let Some(conn) = core::db::open_file(crate::auth::user_db_path()).ok() else {
        return Vec::new();
    };
    core::build_edit::list_sets(&conn, &crate::auth::game(), name).unwrap_or_default()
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
                .bg(if is_active { th.bg_2 } else { th.bg_1 })
                .border_1()
                .border_color(if is_active { th.focus } else { th.line_1 })
                .rounded_sm()
                .cursor_pointer()
                .hover(|s| s.bg(th.bg_hover))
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
            .bg(th.bg_2)
            .border_1()
            .border_color(th.line_1)
            .rounded_sm()
            .cursor_pointer()
            .hover(|s| s.bg(th.bg_hover))
            .text_color(th.fg_0)
            .font_family(FONT)
            .text_size(px(11.0))
            .child("+ Duplicar")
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
        .bg(th.bg_2)
        .border_1()
        .border_color(th.line_1)
        .rounded_xs()
        .cursor_pointer()
        .hover(|s| s.bg(th.bg_hover))
        .text_color(th.fg_0)
        .font_family(FONT)
        .text_size(px(13.0))
        .child(label)
        .on_click(cx.listener(move |app, _, _, cx| {
            let (game, item_id) = (game.clone(), item_id.clone());
            app.apply_edit(cx, move |c, ch| {
                core::build_edit::set_item_quality(c, &game, ch, &item_id, target)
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

/// Célula do boneco com um item concreto: arte + tinta de raridade, hover =
/// tooltip, clique = selecionar.
fn doll_item_cell(
    th: &Theme,
    it: &ItemView,
    selected: &Option<String>,
    cx: &mut Context<ExileApp>,
    w: f32,
    h: f32,
) -> AnyElement {
    let iid = it.item_id.clone();
    let tip = it.clone();
    let is_sel = selected.as_deref() == Some(it.item_id.as_str());
    div()
        .id(SharedString::from(format!("doll-{}", it.item_id)))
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
        .child(item_ico(th, it.icon.as_deref(), w - 4.0, h - 4.0))
        .tooltip(move |_w, app| app.new(|_| ItemTip { it: tip.clone() }).into())
        .on_click(cx.listener(move |app, _, _, cx| {
            app.selected_item = Some(iid.clone());
            cx.notify();
        }))
        .into_any_element()
}

/// Quadrado vazio rotulado (slot sem item).
fn doll_empty(th: &Theme, label: &str, w: f32, h: f32) -> AnyElement {
    div()
        .w(px(w))
        .h(px(h))
        .flex_shrink_0()
        .rounded_sm()
        .border_1()
        .border_color(th.line_0)
        .bg(th.bg_1)
        .flex()
        .items_center()
        .justify_center()
        .text_color(th.ramp_3)
        .font_family(FONT)
        .text_size(px(9.0))
        .child(SharedString::from(label.to_string()))
        .into_any_element()
}

/// Célula do boneco por slot: o item desse slot, ou um quadrado vazio rotulado.
fn doll_cell(
    th: &Theme,
    items: &[ItemView],
    slot: &'static str,
    label: &'static str,
    selected: &Option<String>,
    cx: &mut Context<ExileApp>,
    w: f32,
    h: f32,
) -> AnyElement {
    match items
        .iter()
        .find(|x| x.slot.as_deref() == Some(slot) && x.container == "equipment")
    {
        Some(it) => doll_item_cell(th, it, selected, cx, w, h),
        None => doll_empty(th, label, w, h),
    }
}

/// Um item do slot "Flask" é na verdade um Charm (PoE2) se a base acabar em
/// "Charm" — esses vão p/ a fila de charms, não a dos frascos.
fn is_charm(it: &ItemView) -> bool {
    it.base_type.as_deref().is_some_and(|b| b.trim().ends_with("Charm"))
}

/// Boneco de equipamento (grelha ~estilo jogo). Slots grandes (2×) exceto
/// anéis/amuleto (pequenos); cinto só mais largo. Charms, frascos e viscera
/// em filas próprias por baixo.
pub(crate) fn doll(th: &Theme, items: &[ItemView], selected: &Option<String>, cx: &mut Context<ExileApp>) -> AnyElement {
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
        doll_cell(th, items, slot, label, selected, cx, w, h)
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
    main = main.child(cell("Weapon", "Arma", wpn_w, wpn_h, cx));

    // Coluna interior esquerda (encostada ao peito): Anel E ao nível do Anel D
    // (centro do peito); Luvas logo por baixo, encostada ao anel.
    main = main.child(
        div()
            .flex()
            .flex_col()
            .gap_0()
            .items_end()
            .child(spacer(ring_top))
            .child(cell("Ring", "Anel E", sm, sm, cx))
            .child(spacer(GAP))
            .child(cell("Gloves", "Luvas", sq.0, sq.1, cx)),
    );

    // Coluna central: Elmo · Peito · Cinto (cinto = largura do peito).
    main = main.child(
        div()
            .flex()
            .flex_col()
            .gap_1()
            .items_center()
            .child(cell("Helm", "Elmo", sq.0, sq.1, cx))
            .child(cell("BodyArmour", "Peito", tall.0, tall.1, cx))
            .child(cell("Belt", "Cinto", belt.0, belt.1, cx)),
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
            .child(cell("Ring2", "Anel D", sm, sm, cx))
            .child(spacer(GAP))
            .child(cell("Boots", "Botas", sq.0, sq.1, cx)),
    );

    // Escudo/secundária: canto superior direito, alto (até à base das botas).
    main = main.child(cell("Offhand", "Sec", wpn_w, wpn_h, cx));

    col = col.child(main);

    // ── Fila de Charms (PoE2: slot "Flask" cuja base acaba em "Charm") ──────
    let charms: Vec<&ItemView> = items
        .iter()
        .filter(|x| x.slot.as_deref() == Some("Flask") && is_charm(x))
        .collect();
    if !charms.is_empty() {
        col = col.child(
            div().pt_1().w_full().text_center().text_color(th.ramp_3).font_family(FONT).text_size(px(10.0)).child("Charms"),
        );
        let mut row = div().flex().flex_wrap().justify_center().w_full().gap_1();
        for c in charms {
            row = row.child(doll_item_cell(th, c, selected, cx, sm, sm));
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
            div().pt_1().w_full().text_center().text_color(th.ramp_3).font_family(FONT).text_size(px(10.0)).child("Frascos"),
        );
        let mut row = div().flex().flex_wrap().justify_center().w_full().gap_1();
        for f in flasks {
            row = row.child(doll_item_cell(th, f, selected, cx, 44.0, 72.0));
        }
        col = col.child(row);
    }

    // ── Fila de Viscera (slots de órgão PoE1: "Incursion*"). Sempre visível
    // como 4 slots (Cabeça/Corpo/Braço/Perna), preenchidos se existir item.
    let viscera: &[(&str, &str)] = &[
        ("IncursionHead", "Cabeça"),
        ("IncursionBody", "Corpo"),
        ("IncursionArmLeft", "Braço"),
        ("IncursionLegLeft", "Perna"),
    ];
    col = col.child(
        div().pt_1().w_full().text_center().text_color(th.ramp_3).font_family(FONT).text_size(px(10.0)).child("Viscera"),
    );
    let mut vrow = div().flex().flex_wrap().justify_center().w_full().gap_1();
    for (slot, label) in viscera {
        match items.iter().find(|x| x.slot.as_deref() == Some(*slot)) {
            Some(it) => vrow = vrow.child(doll_item_cell(th, it, selected, cx, sm, sm)),
            None => vrow = vrow.child(doll_empty(th, label, sm, sm)),
        }
    }
    col = col.child(vrow);

    col.into_any_element()
}

/// Painel de detalhe + edição do item selecionado (à direita).
fn item_detail(th: &Theme, it: &ItemView, cx: &mut Context<ExileApp>) -> AnyElement {
    let mut card = div()
        .flex()
        .flex_col()
        .gap_1()
        .p_3()
        .bg(th.bg_1)
        .border_1()
        .border_color(th.line_1)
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
    card = card.child(
        div()
            .flex()
            .items_center()
            .gap_2()
            .pb_1()
            .child(item_ico(th, it.icon.as_deref(), 44.0, 44.0))
            .child(head),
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
                .child("Qualidade"),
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
            (q + 1).min(100),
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
                .text_color(th.bad)
                .font_family(FONT)
                .text_size(px(11.0))
                .child("Corrupted"),
        );
    }
    card = card.child(meta);

    // Mods — clicar liga/desliga (line-through quando off).
    card = card.child(div().h(px(1.0)).bg(th.line_0).my_1());
    for (mi, m) in it.mods.iter().enumerate() {
        let color = if !m.active {
            th.ramp_3
        } else if m.kind.eq_ignore_ascii_case("implicit") {
            th.ramp_2
        } else {
            th.c_magic
        };
        let iid = it.item_id.clone();
        let (line_index, active_now) = (m.line_index, m.active);
        card = card.child(
            div()
                .id(SharedString::from(format!("d-mod-{mi}")))
                .py_0p5()
                .text_color(color)
                .font_family(FONT)
                .text_size(px(13.0))
                .cursor_pointer()
                .hover(|s| s.text_color(th.fg_0))
                .when(!active_now, |d| d.line_through())
                .child(SharedString::from(m.text.clone()))
                .on_click(cx.listener(move |app, _, _, cx| {
                    let (game, iid) = (crate::auth::game(), iid.clone());
                    app.apply_edit(cx, move |c, ch| {
                        core::build_edit::set_mod_active(
                            c,
                            &game,
                            ch,
                            "item",
                            &iid,
                            line_index,
                            !active_now,
                        )
                    });
                })),
        );
    }

    // Zona de upgrades (vindos do stash) — feature principal desta coluna, a
    // ligar quando houver query ao stash + arte dos items.
    card = card.child(div().h(px(1.0)).bg(th.line_0).my_1());
    card = card.child(
        div()
            .pt_1()
            .text_color(th.ramp_3)
            .font_family(FONT)
            .text_size(px(11.0))
            .child("Upgrades do stash — em breve."),
    );

    div()
        .id("item-detail")
        .size_full()
        .overflow_y_scroll()
        .child(card)
        .into_any_element()
}

/// ABA "Equipar": mostra um select (dropdown) por slot de equipamento,
/// listando os items do pool que servem nesse slot. Mudar o select troca
/// o item equipado nesse slot via build_edit::set_slot_item.
fn render_equipar_tab(
    th: &Theme,
    items: &[ItemView],
    selected: &Option<String>,
    cx: &mut Context<ExileApp>,
) -> AnyElement {
    // Slots de equipamento em ordem
    let equip_slots = [
        ("Weapon", "Arma"),
        ("Offhand", "Secundária"),
        ("Helm", "Capacete"),
        ("BodyArmour", "Peito"),
        ("Gloves", "Luvas"),
        ("Boots", "Botas"),
        ("Belt", "Cinto"),
        ("Amulet", "Amuleto"),
        ("Ring", "Anel E"),
        ("Ring2", "Anel D"),
    ];

    let mut col = div().flex().flex_col().gap_0p5();

    col = col.child(
        div()
            .text_color(th.ramp_3)
            .font_family(FONT)
            .text_size(px(11.0))
            .pb_1()
            .child("EQUIPAR"),
    );

    for (slot_id, slot_label) in equip_slots {
        // Item atualmente equipado neste slot (container 'equipment')
        let current = items
            .iter()
            .find(|it| it.slot.as_deref() == Some(slot_id) && it.container == "equipment");
        // Items que servem neste slot (equipados + pool com o mesmo slot)
        let candidates: Vec<&ItemView> = items
            .iter()
            .filter(|it| it.slot.as_deref() == Some(slot_id))
            .collect();

        let mut row = div()
            .flex()
            .items_center()
            .gap_2()
            .px_2()
            .py_1()
            .rounded_xs()
            .bg(th.bg_1)
            .border_1()
            .border_color(th.line_0);

        // Label do slot
        row = row.child(
            div()
                .w(px(90.0))
                .flex_shrink_0()
                .text_color(th.ramp_3)
                .font_family(FONT)
                .text_size(px(11.0))
                .child(SharedString::from(slot_label.to_string())),
        );

        // Candidatos como chips SEMPRE clicáveis (um por item que serve no slot).
        // O equipado está destacado; clicar noutro equipa-o (troca container via
        // set_slot_item). Sem candidatos → "— vazio —".
        if candidates.is_empty() {
            row = row.child(
                div()
                    .flex_1()
                    .text_color(th.ramp_3)
                    .font_family(FONT)
                    .text_size(px(12.0))
                    .child("— vazio —"),
            );
        } else {
            let mut opts = div().flex().flex_wrap().gap_1().flex_1();
            for (idx, cand) in candidates.iter().enumerate() {
                let is_sel = current.map(|c| c.item_id == cand.item_id).unwrap_or(false);
                let cand_id = cand.item_id.clone();
                let cand_label = cand.label();
                let slot_id_owned = slot_id.to_string();
                let btn = div()
                    .id(SharedString::from(format!("slot-opt-{slot_id}-{idx}")))
                    .cursor_pointer()
                    .px_2()
                    .py_0p5()
                    .rounded_sm()
                    .border_1()
                    .border_color(if is_sel { th.focus } else { th.line_1 })
                    .bg(if is_sel { th.bg_2 } else { th.bg_0 })
                    .text_color(if is_sel { th.fg_0 } else { th.ramp_2 })
                    .font_family(FONT)
                    .text_size(px(11.0))
                    .hover(|s| s.bg(th.bg_hover))
                    .child(SharedString::from(cand_label))
                    .on_click(cx.listener(move |app, _, _, cx| {
                        let game = crate::auth::game();
                        let slot = slot_id_owned.clone();
                        let item_id = cand_id.clone();
                        app.apply_edit(cx, move |conn, ch| {
                            core::build_edit::set_slot_item(conn, &game, ch, &slot, &item_id)
                        });
                    }));
                opts = opts.child(btn);
            }
            row = row.child(opts);
        }

        col = col.child(row);
    }

    col.into_any_element()
}

/// ABA "Disponíveis": lista legível do pool de items da personagem.
/// Aqui o utilizador pode adicionar/apagar items (só os 'user').
fn render_disponiveis_tab(
    th: &Theme,
    items: &[ItemView],
    selected: &Option<String>,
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
                    .child("DISPONÍVEIS"),
            )
            .child(
                // Botão "Adicionar item" — MVP: abre prompt para colar texto do item
                div()
                    .id("items-add-item-btn")
                    .cursor_pointer()
                    .px_2()
                    .py_1()
                    .bg(th.bg_2)
                    .border_1()
                    .border_color(th.line_1)
                    .rounded_sm()
                    .text_color(th.fg_0)
                    .font_family(FONT)
                    .text_size(px(11.0))
                    .hover(|s| s.bg(th.bg_hover))
                    .child("+ Adicionar item")
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.add_item_from_clipboard(cx);
                    })),
            ),
    );

    // ABA "Disponíveis" = TODOS os itens (equipados + pool). Os equipados/API
    // mostram-se mas NÃO se apagam; só os adicionados pelo user (item_id "user:…").
    for (i, it) in items.iter().enumerate() {
        let slot = it.slot.clone().unwrap_or_default();
        let is_sel = selected.as_deref() == Some(it.item_id.as_str());
        let iid = it.item_id.clone();
        let tip_it = it.clone();
        let base = it.base_type.clone().unwrap_or_default();
        let has_name = it.name.as_deref().is_some_and(|n| !n.is_empty());
        // Só os itens do user (item_id "user:…") são apagáveis.
        let is_user = it.item_id.starts_with("user:");

        let mut row = div()
            .id(SharedString::from(format!("item-row-{i}")))
            .flex()
            .items_center()
            .gap_3()
            .px_2()
            .py_1()
            .rounded_xs()
            .cursor_pointer()
            .bg(if is_sel { th.bg_2 } else { th.bg_1 })
            .border_1()
            .border_color(if is_sel { th.focus } else { th.line_0 })
            .hover(|s| s.bg(th.bg_hover))
            .tooltip(move |_w, app| app.new(|_| ItemTip { it: tip_it.clone() }).into());

        row = row.child(
            div()
                .w(px(90.0))
                .flex_shrink_0()
                .text_color(th.ramp_3)
                .font_family(FONT)
                .text_size(px(11.0))
                .child(SharedString::from(slot_label(&slot).to_string())),
        );
        row = row.child(
            div()
                .flex_1()
                .text_color(rarity_color(th, it.rarity.as_deref()))
                .font_family(FONT)
                .text_size(px(13.0))
                .child(SharedString::from(it.label())),
        );
        row = row.child(
            div()
                .text_color(th.ramp_3)
                .font_family(FONT)
                .text_size(px(12.0))
                .child(SharedString::from(if has_name { base } else { String::new() })),
        );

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

        row = row.on_click(cx.listener(move |app, _, _, cx| {
            app.selected_item = Some(iid.clone());
            cx.notify();
        }));

        col = col.child(row);
    }

    col.into_any_element()
}

pub fn render(
    th: &Theme,
    _game: &str,
    active: Option<String>,
    selected: Option<String>,
    items_subtab: u8,
    cx: &mut Context<ExileApp>,
) -> AnyElement {
    let items = load_items(&active);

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
        .border_color(th.line_1)
        .font_family(FONT)
        .text_color(th.fg_0)
        .child(
            div()
                .text_color(th.c_rare)
                .font_family(FONT)
                .text_size(px(20.0))
                .child("Items"),
        )
        .child(set_bar(th, &load_sets(&active), cx));

    if active.is_none() {
        return dollcol
            .child(
                div()
                    .text_color(th.ramp_3)
                    .text_size(px(12.0))
                    .child("Abre uma build no separador Builds."),
            )
            .into_any_element();
    }
    if items.is_empty() {
        return dollcol
            .child(
                div()
                    .text_color(th.ramp_3)
                    .text_size(px(12.0))
                    .child("Sem equipamento."),
            )
            .into_any_element();
    }

    dollcol = dollcol.child(doll(th, &items, &selected, cx));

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
        .border_color(th.line_1)
        .font_family(FONT);

    // Abas no topo da coluna do meio
    let tab_labels = ["Equipar", "Disponíveis"];
    let mut tabs = div().flex().gap_1().mb_2();
    for (idx, label) in tab_labels.iter().enumerate() {
        let is_active = items_subtab == idx as u8;
        let idx_u8 = idx as u8;
        tabs = tabs.child(
            div()
                .id(SharedString::from(format!("items-tab-{idx}")))
                .px_3()
                .py_1()
                .rounded_sm()
                .border_1()
                .border_color(if is_active { th.focus } else { th.line_1 })
                .bg(if is_active { th.bg_2 } else { th.bg_1 })
                .text_color(if is_active { th.fg_0 } else { th.ramp_2 })
                .font_family(FONT)
                .text_size(px(11.0))
                .cursor_pointer()
                .hover(|s| s.bg(th.bg_hover))
                .child(SharedString::from(label.to_string()))
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.items_subtab = idx_u8;
                    cx.notify();
                })),
        );
    }
    listcol = listcol.child(tabs);

    // Conteúdo da aba ativa
    if items_subtab == 0 {
        // ABA "Equipar": selects por slot
        listcol = listcol.child(render_equipar_tab(th, &items, &selected, cx));
    } else {
        // ABA "Disponíveis": lista legível do pool (movida daqui)
        listcol = listcol.child(render_disponiveis_tab(th, &items, &selected, cx));
    }

    // ── Coluna 3: detalhe/edição do item selecionado ───────────────────────
    let sel_item = selected
        .as_deref()
        .and_then(|id| items.iter().find(|it| it.item_id == id));
    let right_body: AnyElement = match sel_item {
        Some(it) => item_detail(th, it, cx),
        None => div()
            .p_3()
            .text_color(th.ramp_3)
            .font_family(FONT)
            .text_size(px(13.0))
            .child("Seleciona um item para ver e editar.")
            .into_any_element(),
    };
    let right = div().flex_1().h_full().p_1().child(right_body);

    div()
        .id("items-screen")
        .flex()
        .size_full()
        .child(dollcol)
        .child(listcol)
        .child(right)
        .into_any_element()
}
