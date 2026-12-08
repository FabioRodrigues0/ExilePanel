//! Ecrã Items: modal de edição do item seleccionado, sockets de runas (PoE2)
//! e colapso das secções de deltas. O estado vive em `ExileApp::item_editing`;
//! o render recebe um snapshot ([`ItemsExtras`]) montado antes do render —
//! nunca se lê o `ExileApp` dentro dele.

use std::collections::HashMap;
use std::rc::Rc;

use core::item_edit::{self, ItemDraft, ModChoice, SocketState, CORRUPTED, PREFIX, SUFFIX};
use gpui::{Context, Entity};
use ui::{
    EditorAffixView, EditorLineView, ItemEditorActions, ItemEditorView, RollView, Select,
    SelectEvent, SelectOption,
};

use crate::{auth, ExileApp};

/// Id da opção «vazio» nos selects de socket.
const EMPTY: &str = "__empty__";

/// Modal aberto.
pub(crate) struct EditorState {
    draft: ItemDraft,
    choices: HashMap<&'static str, Vec<ModChoice>>,
    /// Select por afixo (só os que podem mudar de mod).
    mod_selects: Vec<Option<Entity<Select>>>,
    corrupt_select: Option<Entity<Select>>,
    error: Option<String>,
}

/// Sockets do item seleccionado (PoE2), com um select por socket.
pub(crate) struct SocketCache {
    item_id: String,
    state: SocketState,
    selects: Vec<Entity<Select>>,
}

#[derive(Default)]
pub(crate) struct ItemEditing {
    modal: Option<EditorState>,
    sockets: Option<SocketCache>,
}

/// Snapshot p/ o render do ecrã Items.
pub(crate) struct ItemsExtras {
    pub editor: Option<(ItemEditorView, ItemEditorActions)>,
    pub collapsed: Vec<String>,
    pub sockets: Option<SocketsView>,
    /// Atributos atuais da personagem (p/ assinalar requisitos em falta).
    pub attrs: Option<ui::Attributes>,
}

pub(crate) struct SocketsView {
    pub count: usize,
    pub max: usize,
    pub selects: Vec<Entity<Select>>,
}

fn affix_tag(a: &item_edit::EditAffix) -> String {
    let kind = match a.affix.as_deref() {
        Some(PREFIX) => ui::t("Prefix"),
        Some(SUFFIX) => ui::t("Suffix"),
        Some(CORRUPTED) => ui::t("Corrupted implicit"),
        _ => match a.kind.as_str() {
            "implicit" => ui::t("Implicit"),
            "enchant" => ui::t("Enchant"),
            "rune" => ui::t("Rune"),
            "bonded" => ui::t("Bonded"),
            "crafted" => ui::t("Crafted"),
            "fractured" => ui::t("Fractured"),
            _ => ui::t("Explicit"),
        },
    };
    match a.tier {
        Some(t) if t > 0 => format!("{kind} · T{t}"),
        _ => kind.to_string(),
    }
}

fn choice_option(c: &ModChoice) -> SelectOption {
    let name = c.name.as_deref().map(|n| format!(" ({n})")).unwrap_or_default();
    SelectOption::new(c.key.clone(), format!("T{} {}{name}", c.tier, c.label()))
}

impl ExileApp {
    /// Abre o modal de edição do item (rascunho em memória).
    pub(crate) fn open_item_editor(&mut self, item_id: String, cx: &mut Context<Self>) {
        let Some(ch) = self.active_char_name(cx) else {
            return;
        };
        let game = auth::game();
        let loaded = self.with_dbs(|user, gdb| -> Result<(ItemDraft, HashMap<&'static str, Vec<ModChoice>>), String> {
            let draft = item_edit::load_draft(user, gdb, &game, &ch, &item_id)?;
            let mut choices = HashMap::new();
            for affix in [PREFIX, SUFFIX, CORRUPTED] {
                choices.insert(affix, item_edit::mod_choices(gdb, &game, &draft.base_type, affix)?);
            }
            Ok((draft, choices))
        });
        let (draft, choices) = match loaded {
            Some(Ok(v)) => v,
            Some(Err(e)) => {
                self.calc_load = crate::CalcLoad::Err(e);
                cx.notify();
                return;
            }
            None => return,
        };
        let theme = self.theme.clone();
        let mut mod_selects = Vec::with_capacity(draft.affixes.len());
        for (i, a) in draft.affixes.iter().enumerate() {
            if !a.changeable() || a.affix.as_deref() == Some(CORRUPTED) {
                mod_selects.push(None);
                continue;
            }
            // Afixo desconhecido: prefixos e sufixos.
            let opts: Vec<SelectOption> = match a.affix.as_deref() {
                Some(PREFIX) => choices[PREFIX].iter().map(choice_option).collect(),
                Some(SUFFIX) => choices[SUFFIX].iter().map(choice_option).collect(),
                _ => choices[PREFIX].iter().chain(&choices[SUFFIX]).map(choice_option).collect(),
            };
            let sel = Select::new(cx);
            let selected = a.mod_key.clone().unwrap_or_default();
            sel.update(cx, |s, cx| {
                s.set_theme(theme.clone());
                s.set_placeholder(ui::t("— keep the current mod —"));
                s.set_options(opts, cx);
                s.set_selected(selected, cx);
            });
            cx.subscribe(&sel, move |app, _sel, ev, cx| {
                if let SelectEvent::Changed(key) = ev {
                    app.editor_set_mod(i, key.clone(), cx);
                }
            })
            .detach();
            mod_selects.push(Some(sel));
        }
        let corrupt_select = (!choices[CORRUPTED].is_empty()).then(|| {
            let sel = Select::new(cx);
            let opts: Vec<SelectOption> = choices[CORRUPTED].iter().map(choice_option).collect();
            let selected = draft
                .affixes
                .iter()
                .find(|a| a.affix.as_deref() == Some(CORRUPTED))
                .and_then(|a| a.mod_key.clone())
                .unwrap_or_default();
            sel.update(cx, |s, cx| {
                s.set_theme(theme.clone());
                s.set_placeholder(ui::t("— choose a corrupted implicit —"));
                s.set_options(opts, cx);
                s.set_selected(selected, cx);
            });
            cx.subscribe(&sel, |app, _sel, ev, cx| {
                if let SelectEvent::Changed(key) = ev {
                    app.editor_corrupt(key.clone(), cx);
                }
            })
            .detach();
            sel
        });
        self.item_editing.modal = Some(EditorState {
            draft,
            choices,
            mod_selects,
            corrupt_select,
            error: None,
        });
        cx.notify();
    }

    fn editor_set_mod(&mut self, idx: usize, key: String, cx: &mut Context<Self>) {
        let Some(m) = self.item_editing.modal.as_mut() else {
            return;
        };
        let choice = [PREFIX, SUFFIX]
            .iter()
            .flat_map(|a| m.choices[a].iter())
            .find(|c| c.key == key)
            .cloned();
        if let Some(c) = choice {
            m.draft.set_mod(idx, &c);
        }
        cx.notify();
    }

    fn editor_corrupt(&mut self, key: String, cx: &mut Context<Self>) {
        let Some(m) = self.item_editing.modal.as_mut() else {
            return;
        };
        if let Some(c) = m.choices[CORRUPTED].iter().find(|c| c.key == key).cloned() {
            // O implicit novo entra antes dos explícitos: os selects por
            // afixo deslocam-se com ele.
            let before = m.draft.affixes.len();
            m.draft.corrupt_with(&c);
            if m.draft.affixes.len() > before {
                let at = m
                    .draft
                    .affixes
                    .iter()
                    .position(|a| a.affix.as_deref() == Some(CORRUPTED))
                    .unwrap_or(0);
                m.mod_selects.insert(at, None);
                self.rewire_mod_selects(cx);
            }
        }
        cx.notify();
    }

    /// Re-subscreve os selects de mod com os índices actuais dos afixos.
    fn rewire_mod_selects(&mut self, cx: &mut Context<Self>) {
        let Some(m) = self.item_editing.modal.as_mut() else {
            return;
        };
        let theme = self.theme.clone();
        let mut fresh = Vec::with_capacity(m.mod_selects.len());
        for (i, old) in m.mod_selects.iter().enumerate() {
            let Some(old) = old else {
                fresh.push(None);
                continue;
            };
            let (opts, selected) = {
                let s = old.read(cx);
                (s.options().to_vec(), s.selected().to_string())
            };
            let sel = Select::new(cx);
            sel.update(cx, |s, cx| {
                s.set_theme(theme.clone());
                s.set_placeholder(ui::t("— keep the current mod —"));
                s.set_options(opts, cx);
                s.set_selected(selected, cx);
            });
            cx.subscribe(&sel, move |app, _sel, ev, cx| {
                if let SelectEvent::Changed(key) = ev {
                    app.editor_set_mod(i, key.clone(), cx);
                }
            })
            .detach();
            fresh.push(Some(sel));
        }
        m.mod_selects = fresh;
    }

    fn editor_roll(&mut self, a: usize, l: usize, s: usize, v: f64, cx: &mut Context<Self>) {
        if let Some(m) = self.item_editing.modal.as_mut() {
            m.draft.set_value(a, l, s, v);
            cx.notify();
        }
    }

    pub(crate) fn close_item_editor(&mut self, cx: &mut Context<Self>) {
        self.item_editing.modal = None;
        cx.notify();
    }

    /// Grava o rascunho como item novo «(copy)» no pool; o equipado fica igual.
    fn save_item_editor(&mut self, cx: &mut Context<Self>) {
        let Some(ch) = self.active_char_name(cx) else {
            return;
        };
        let Some(m) = self.item_editing.modal.as_ref() else {
            return;
        };
        let game = auth::game();
        let draft = m.draft.clone();
        let suffix = ui::t(" (copy)");
        let r = self
            .with_user_db(|c| item_edit::save_copy(c, &game, &ch, &draft, suffix))
            .unwrap_or_else(|| Err(ui::t("Local DB unavailable").to_string()));
        match r {
            Ok(new_id) => {
                self.item_editing.modal = None;
                self.selected_item = Some(new_id);
                self.slot_selects_fp.clear();
                // O item novo está no pool (não muda o calc), mas os
                // read-models e os selects de slot têm de o ver.
                self.start_calc(ch, cx);
            }
            Err(e) => {
                if let Some(m) = self.item_editing.modal.as_mut() {
                    m.error = Some(e);
                }
                cx.notify();
            }
        }
    }

    /// Abre/fecha uma secção de deltas (lembrado nas settings).
    pub(crate) fn toggle_delta_section(&mut self, id: &str, cx: &mut Context<Self>) {
        let list = &mut self.settings.collapsed_delta_sections;
        if let Some(i) = list.iter().position(|c| c == id) {
            list.remove(i);
        } else {
            list.push(id.to_string());
        }
        self.save_settings();
        cx.notify();
    }

    /// Edição dos sockets (PoE2) no próprio item, como a qualidade.
    fn apply_socket_edit(
        &mut self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&core::rusqlite::Connection, &core::rusqlite::Connection, &str, &str) -> Result<SocketState, String>,
    ) {
        let Some(ch) = self.active_char_name(cx) else {
            return;
        };
        let game = auth::game();
        let r = self
            .with_dbs(|u, g| f(u, g, &game, &ch))
            .unwrap_or_else(|| Err(ui::t("Local DB unavailable").to_string()));
        self.item_editing.sockets = None;
        match r {
            Ok(_) => self.start_calc(ch, cx),
            Err(e) => {
                self.calc_load = crate::CalcLoad::Err(e);
                cx.notify();
            }
        }
    }

    fn sockets_for(&mut self, item_id: &str, cx: &mut Context<Self>) -> Option<SocketsView> {
        let stale = self.item_editing.sockets.as_ref().map_or(true, |s| s.item_id != item_id);
        if stale {
            self.item_editing.sockets = None;
            let ch = self.active_char_name(cx)?;
            let game = auth::game();
            let (state, base) = self
                .with_dbs(|u, g| {
                    let st = item_edit::socket_state(u, g, &game, &ch, item_id).ok()?;
                    let base: String = u
                        .query_row(
                            "SELECT COALESCE(base_type, '') FROM character_items WHERE game = ?1 AND character = ?2 AND item_id = ?3",
                            (&game, &ch, item_id),
                            |r| r.get(0),
                        )
                        .ok()?;
                    let runes = item_edit::rune_choices(g, &game, &base);
                    Some((st, runes))
                })
                .flatten()?;
            let runes = base;
            if state.max == 0 {
                self.item_editing.sockets =
                    Some(SocketCache { item_id: item_id.to_string(), state, selects: vec![] });
                return None;
            }
            let theme = self.theme.clone();
            let mut selects = vec![];
            for (i, cur) in state.runes.iter().enumerate() {
                let mut opts = vec![SelectOption::new(EMPTY, ui::t("— empty —"))];
                opts.extend(runes.iter().map(|r| SelectOption::new(r.clone(), r.clone())));
                let sel = Select::new(cx);
                let selected = cur.clone().unwrap_or_else(|| EMPTY.to_string());
                sel.update(cx, |s, cx| {
                    s.set_theme(theme.clone());
                    s.set_options(opts, cx);
                    s.set_selected(selected, cx);
                });
                let iid = item_id.to_string();
                cx.subscribe(&sel, move |app, _sel, ev, cx| {
                    if let SelectEvent::Changed(id) = ev {
                        let rune = (id != EMPTY).then(|| id.clone());
                        let iid = iid.clone();
                        app.apply_socket_edit(cx, move |u, g, game, ch| {
                            item_edit::set_socket_rune(u, g, game, ch, &iid, i, rune.as_deref())
                        });
                    }
                })
                .detach();
                selects.push(sel);
            }
            self.item_editing.sockets = Some(SocketCache { item_id: item_id.to_string(), state, selects });
        }
        let s = self.item_editing.sockets.as_ref()?;
        (s.state.max > 0).then(|| SocketsView {
            count: s.state.runes.len(),
            max: s.state.max,
            selects: s.selects.clone(),
        })
    }

    /// Muda o número de sockets do item (preso ao máximo da base).
    pub(crate) fn set_item_sockets(&mut self, item_id: String, n: usize, cx: &mut Context<Self>) {
        self.apply_socket_edit(cx, move |u, g, game, ch| item_edit::set_socket_count(u, g, game, ch, &item_id, n));
    }

    /// Snapshot do editor/sockets/colapso p/ o render do ecrã Items.
    pub(crate) fn items_extras(&mut self, selected: Option<&str>, cx: &mut Context<Self>) -> ItemsExtras {
        let sockets = match selected {
            Some(id) if self.settings.game == "poe2" => self.sockets_for(id, cx),
            _ => None,
        };
        let editor = self.item_editing.modal.as_ref().map(|m| {
            let affixes = m
                .draft
                .affixes
                .iter()
                .enumerate()
                .map(|(i, a)| EditorAffixView {
                    tag: affix_tag(a),
                    lines: a
                        .lines
                        .iter()
                        .map(|l| EditorLineView {
                            text: l.text.clone(),
                            rolls: if l.rollable() {
                                l.ranges
                                    .iter()
                                    .zip(&l.values)
                                    .map(|((lo, hi), v)| RollView { value: *v, lo: *lo, hi: *hi, step: l.step() })
                                    .collect()
                            } else {
                                vec![]
                            },
                        })
                        .collect(),
                    mod_select: m.mod_selects.get(i).cloned().flatten(),
                })
                .collect();
            let rarity_color = match m.draft.rarity.to_ascii_lowercase().as_str() {
                "magic" => self.theme.c_magic,
                "rare" => self.theme.c_rare,
                "unique" | "foil" => self.theme.c_unique,
                _ => self.theme.c_normal,
            };
            let view = ItemEditorView {
                title: m.draft.name.clone(),
                base: m.draft.base_type.clone(),
                rarity_color,
                corrupted: m.draft.corrupted,
                affixes,
                corrupt_select: m.corrupt_select.clone(),
                error: m.error.clone(),
            };
            let host = cx.entity().downgrade();
            let (h1, h2, h3) = (host.clone(), host.clone(), host);
            let actions = ItemEditorActions {
                on_roll: Rc::new(move |a, l, s, v, _w, app| {
                    let _ = h1.update(app, |exile, cx| exile.editor_roll(a, l, s, v, cx));
                }),
                on_save: Rc::new(move |_w, app| {
                    let _ = h2.update(app, |exile, cx| exile.save_item_editor(cx));
                }),
                on_cancel: Rc::new(move |_w, app| {
                    let _ = h3.update(app, |exile, cx| exile.close_item_editor(cx));
                }),
            };
            (view, actions)
        });
        ItemsExtras {
            editor,
            collapsed: self.settings.collapsed_delta_sections.clone(),
            sockets,
            attrs: match &self.calc_load {
                // Só com os três atributos no resultado: sem eles qualquer
                // requisito parecia em falta.
                crate::CalcLoad::Done(r) => {
                    let stat = |k: &str| r.stats.get(k).map(|s| s.value);
                    match (stat("Str"), stat("Dex"), stat("Int")) {
                        (Some(str_), Some(dex), Some(int)) => {
                            Some(ui::Attributes { level: r.level, str_, dex, int })
                        }
                        _ => None,
                    }
                }
                _ => None,
            },
        }
    }
}
