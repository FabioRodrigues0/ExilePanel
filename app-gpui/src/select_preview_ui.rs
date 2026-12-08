//! Preview com delta nos `ui::Select` (BRIEF_TREE_ROUND5 A).
//!
//! Métodos de `ExileApp` + tipos de cache. O Select emite `Hovered` → debounce
//! 120 ms → cálculo em background → painel `ui::option_preview` ao lado do menu.

use crate::{
    equip_item_deltas, auth, ContribSlot, ExileApp, SupportCandState, SupportCandView,
};
use gpui::{App, Context, IntoElement};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use ui::{
    option_preview, pending_preview, ready_from_entries, ContribEntry, ContribState,
    OptionPreviewData, PreviewModRow, Theme,
};

/// Estado dum preview de opção no Select (delta + mods lado-a-lado).
#[derive(Clone, Debug)]
pub(crate) enum SelectPreviewLoad {
    Calculating {
        header: String,
        current_label: String,
        option_label: String,
        mod_rows: Vec<PreviewModRow>,
    },
    Ready {
        header: String,
        current_label: String,
        option_label: String,
        mod_rows: Vec<PreviewModRow>,
        entries: Vec<ContribEntry>,
    },
    Empty {
        header: String,
        current_label: String,
        option_label: String,
        mod_rows: Vec<PreviewModRow>,
    },
}

impl SelectPreviewLoad {
    fn to_data(&self) -> OptionPreviewData {
        match self {
            Self::Calculating {
                header,
                current_label,
                option_label,
                mod_rows,
            } => OptionPreviewData {
                header: header.clone(),
                deltas: ContribState::Pending,
                current_label: current_label.clone(),
                option_label: option_label.clone(),
                mod_rows: mod_rows.clone(),
            },
            Self::Ready {
                header,
                current_label,
                option_label,
                mod_rows,
                entries,
            } => ready_from_entries(
                header.clone(),
                current_label,
                option_label,
                entries.clone(),
                mod_rows.clone(),
            ),
            Self::Empty {
                header,
                current_label,
                option_label,
                mod_rows,
            } => OptionPreviewData {
                header: header.clone(),
                deltas: ContribState::Ready(Vec::new()),
                current_label: current_label.clone(),
                option_label: option_label.clone(),
                mod_rows: mod_rows.clone(),
            },
        }
    }
}

#[derive(Clone)]
struct SelectPreviewReq {
    key: String,
    ctx: core::select_preview::PreviewContext,
    scope: String,
    option_id: String,
    header: String,
    current_label: String,
    option_label: String,
    mod_rows: Vec<PreviewModRow>,
}

fn parse_gem_scope(scope: &str) -> (i64, Option<i64>) {
    // "12:3" → (group, Some(position)); "12" → (group, None) p/ add.
    if let Some((g, p)) = scope.split_once(':') {
        (
            g.parse().unwrap_or(0),
            Some(p.parse().unwrap_or(0)),
        )
    } else {
        (scope.parse().unwrap_or(0), None)
    }
}

impl ExileApp {
    pub(crate) fn invalidate_select_preview(&mut self) {
        self.select_preview_version = self.select_preview_version.wrapping_add(1);
        self.select_preview_cache.clear();
        self.select_preview_gen = self.select_preview_gen.wrapping_add(1);
    }

    /// Elemento do preview para o Select (lido no render do Select via callback).
    pub(crate) fn select_preview_element(
        &self,
        ctx: core::select_preview::PreviewContext,
        scope: &str,
        option_id: &str,
        theme: &Theme,
    ) -> Option<gpui::AnyElement> {
        let key = core::select_preview::cache_key(
            ctx,
            scope,
            option_id,
            self.select_preview_version,
        );
        let data = match self.select_preview_cache.get(&key) {
            Some(load) => load.to_data(),
            None => pending_preview(ui::t("Calculating…"), "…", "…"),
        };
        Some(option_preview(theme, &data).into_any_element())
    }

    /// Debounce ~120 ms no hover → cálculo em background.
    ///
    /// `current_id` = o que está **realmente** no slot/socket (nunca o id da
    /// opção hovered). Se `current_id == option_id`, não calcula (já seleccionado).
    pub(crate) fn schedule_select_preview(
        &mut self,
        ctx: core::select_preview::PreviewContext,
        scope: String,
        current_id: String,
        option_id: String,
        current_label: String,
        option_label: String,
        current_mods: Vec<String>,
        option_mods: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        let empty = core::account::jewel_edit::EMPTY_JEWEL_ID;
        let version = self.select_preview_version;
        let key = core::select_preview::cache_key(ctx, &scope, &option_id, version);
        if self.select_preview_cache.contains_key(&key) {
            cx.notify();
            return;
        }
        let same = core::select_preview::is_same_choice(&current_id, &option_id, empty);
        let (current_label, option_label) = core::select_preview::disambiguate_labels(
            &current_id,
            &current_label,
            &option_id,
            &option_label,
            empty,
        );
        let removing = core::select_preview::normalize_choice_id(&option_id, empty).is_empty();
        let header = ui::i18n::tr(&core::select_preview::preview_header_ex(
            &current_label,
            &option_label,
            removing,
            same,
        ));
        let mod_rows: Vec<PreviewModRow> =
            core::select_preview::compare_mod_lines(&current_mods, &option_mods)
                .into_iter()
                .map(|r| PreviewModRow {
                    current: r.current,
                    option: r.option,
                })
                .collect();

        // Já seleccionado: mostra cabeçalho sem disparar calc (delta seria 0).
        if same {
            self.select_preview_cache.insert(
                key,
                SelectPreviewLoad::Empty {
                    header,
                    current_label,
                    option_label,
                    mod_rows,
                },
            );
            cx.notify();
            return;
        }

        self.select_preview_cache.insert(
            key.clone(),
            SelectPreviewLoad::Calculating {
                header: header.clone(),
                current_label: current_label.clone(),
                option_label: option_label.clone(),
                mod_rows: mod_rows.clone(),
            },
        );
        let gen = self.select_preview_gen.wrapping_add(1);
        self.select_preview_gen = gen;
        cx.notify();

        let req = SelectPreviewReq {
            key,
            ctx,
            scope,
            option_id,
            header,
            current_label,
            option_label,
            mod_rows,
        };
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(120))
                .await;
            let _ = this.update(cx, |app, cx| {
                if app.select_preview_gen != gen {
                    return;
                }
                app.start_select_preview(req, cx);
            });
        })
        .detach();
    }

    fn start_select_preview(&mut self, req: SelectPreviewReq, cx: &mut Context<Self>) {
        if matches!(
            self.select_preview_cache.get(&req.key),
            Some(SelectPreviewLoad::Ready { .. } | SelectPreviewLoad::Empty { .. })
        ) {
            return;
        }
        let Some(name) = self.active_char_name(cx) else {
            return;
        };
        let game = auth::game();
        let ws = 0i64;
        let stash_cands = self.stash_jewel_cands.clone();
        let gem_hint: Option<SupportCandView> = match &self.support_cand {
            SupportCandState::Ready { list, .. } | SupportCandState::Scanning { list, .. } => list
                .iter()
                .find(|c| c.granted_effect_id == req.option_id)
                .cloned(),
            SupportCandState::Idle => None,
        };
        let gem_level = gem_hint
            .as_ref()
            .map(|c| c.natural_max_level.max(1))
            .unwrap_or(20);

        let slot: ContribSlot = Arc::new(Mutex::new(None));
        let worker_slot = slot.clone();
        let req_bg = req.clone();
        std::thread::spawn(move || {
            let res = (|| {
                let mut conn = core::db::open_file(auth::user_db_path())?;
                let game_db = core::db::open_file(auth::game_db_path())?;
                match req_bg.ctx {
                    core::select_preview::PreviewContext::Slot => {
                        equip_item_deltas(&conn, &game_db, &game, &name, &req_bg.option_id, ws)
                    }
                    core::select_preview::PreviewContext::Jewel => {
                        let socket: i64 = req_bg
                            .scope
                            .strip_prefix("Jewel#")
                            .and_then(|s| s.parse().ok())
                            .unwrap_or(0);
                        let iid = if req_bg.option_id == core::account::jewel_edit::EMPTY_JEWEL_ID {
                            None
                        } else {
                            Some(req_bg.option_id.as_str())
                        };
                        core::account::jewel_edit::preview_socket_swap(
                            &mut conn,
                            &game_db,
                            &game,
                            &name,
                            socket,
                            iid,
                            &stash_cands,
                        )
                    }
                    core::select_preview::PreviewContext::GemSwap
                    | core::select_preview::PreviewContext::GemAdd => {
                        let (group, position) = parse_gem_scope(&req_bg.scope);
                        let gem = gem_hint
                            .map(|c| core::gem_edit::SupportGemInfo {
                                name: c.name,
                                granted_effect_id: c.granted_effect_id,
                                natural_max_level: c.natural_max_level,
                            })
                            .ok_or_else(|| ui::t("unknown candidate").to_string())?;
                        let level = core::calc::skills::snap_level(
                            &core::calc::skills::stored_levels(&game_db, &game, &gem.granted_effect_id),
                            gem_level.min(gem.natural_max_level.max(1)),
                        );
                        if req_bg.ctx == core::select_preview::PreviewContext::GemAdd {
                            core::gem_edit::preview_add_deltas(
                                &conn, &game_db, &game, &name, group, &gem, level,
                            )
                        } else {
                            core::gem_edit::preview_swap_deltas(
                                &conn,
                                &game_db,
                                &game,
                                &name,
                                group,
                                position.unwrap_or(0),
                                &gem,
                                level,
                            )
                        }
                    }
                }
            })();
            if let Ok(mut g) = worker_slot.lock() {
                *g = Some(res);
            }
        });

        let key = req.key.clone();
        let meta = req;
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(200))
                .await;
            let taken = slot.lock().ok().and_then(|mut g| g.take());
            if let Some(res) = taken {
                let _ = this.update(cx, |app, cx| {
                    let load = match res {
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
                                SelectPreviewLoad::Empty {
                                    header: meta.header.clone(),
                                    current_label: meta.current_label.clone(),
                                    option_label: meta.option_label.clone(),
                                    mod_rows: meta.mod_rows.clone(),
                                }
                            } else {
                                SelectPreviewLoad::Ready {
                                    header: meta.header.clone(),
                                    current_label: meta.current_label.clone(),
                                    option_label: meta.option_label.clone(),
                                    mod_rows: meta.mod_rows.clone(),
                                    entries,
                                }
                            }
                        }
                        Err(_) => SelectPreviewLoad::Empty {
                            header: meta.header.clone(),
                            current_label: meta.current_label.clone(),
                            option_label: meta.option_label.clone(),
                            mod_rows: meta.mod_rows.clone(),
                        },
                    };
                    app.select_preview_cache.insert(key.clone(), load);
                    cx.notify();
                });
                break;
            }
        })
        .detach();
    }

    /// Gancho `EXILEPANEL_DEBUG_SELECT_PREVIEW=<contexto>:<option_index>`.
    ///
    /// Select estável: primeira chave ordenada (`Jewel#0`, `Jewel#1`, … /
    /// slots / gem keys). O índice N é a opção N **desse** select (0 = primeira
    /// linha do menu, tipicamente «Vazio» nos jewels).
    pub(crate) fn apply_select_preview_debug(&mut self, cx: &mut Context<Self>) {
        if self.select_preview_debug_done {
            return;
        }
        let Ok(raw) = std::env::var("EXILEPANEL_DEBUG_SELECT_PREVIEW") else {
            return;
        };
        let raw = raw.trim().to_string();
        if raw.is_empty() {
            return;
        }
        let (ctx_s, idx_s) = raw.split_once(':').unwrap_or((raw.as_str(), "0"));
        let idx: usize = idx_s.parse().unwrap_or(0);
        let Some(ctx) = core::select_preview::PreviewContext::parse(ctx_s) else {
            return;
        };
        self.select_preview_debug_done = true;
        let sel = match ctx {
            core::select_preview::PreviewContext::Slot => first_select_by_key(&self.slot_selects),
            core::select_preview::PreviewContext::Jewel => {
                first_select_by_key(&self.jewel_selects)
            }
            core::select_preview::PreviewContext::GemSwap
            | core::select_preview::PreviewContext::GemAdd => {
                first_select_by_key(&self.support_swap_selects)
            }
        };
        if let Some(sel) = sel {
            sel.update(cx, |s, cx| s.debug_open_preview(idx, cx));
        }
    }
}

fn first_select_by_key(
    map: &std::collections::HashMap<String, gpui::Entity<ui::Select>>,
) -> Option<gpui::Entity<ui::Select>> {
    let mut keys: Vec<&String> = map.keys().collect();
    keys.sort();
    keys.first().and_then(|k| map.get(*k).cloned())
}

/// Liga o callback de preview num Select acabado de criar / já existente.
pub(crate) fn wire_select_preview(
    app_entity: &gpui::Entity<ExileApp>,
    sel: &gpui::Entity<ui::Select>,
    ctx: core::select_preview::PreviewContext,
    scope: String,
    cx: &mut App,
) {
    let host = app_entity.clone();
    let host_cb = app_entity.clone();
    let scope_cb = scope.clone();
    let ctx_cb = ctx;
    sel.update(cx, |s, cx| {
        s.set_option_preview(
            &host,
            std::sync::Arc::new(move |option_id, app| {
                let theme = host_cb.read(app).theme.clone();
                host_cb
                    .read(app)
                    .select_preview_element(ctx_cb, &scope_cb, option_id, &theme)
            }),
            cx,
        );
    });
}
