//! Small interactive select / dropdown (gpui `Render` view).
//!
//! Sibling of the visual-only [`crate::components::dropdown`]: this one opens a
//! list, tracks selection, and emits [`SelectEvent`] on change / hover.
//!
//! The open menu is absolutely positioned + `deferred` so it overlays content
//! below without expanding the Select's layout height. Optional option-preview
//! (delta / comparação) aparece **ao lado** do menu via
//! [`Select::set_option_preview`] — o pai calcula em background e o callback
//! lê a cache (padrão `ItemTip` + `contrib_cache`).
//!
//! ## Preview API
//! ```ignore
//! // 1) Pai observa Hovered → start_select_preview(…)
//! cx.subscribe(&sel, |app, _, ev, cx| {
//!     match ev {
//!         SelectEvent::Hovered(Some(id)) => app.schedule_select_preview(…, id, cx),
//!         SelectEvent::Hovered(None) => {},
//!         SelectEvent::Changed(id) => { /* persist */ }
//!     }
//! });
//! // 2) Callback lê cache e devolve OptionPreview element
//! sel.update(cx, |s, cx| {
//!     s.set_option_preview(&host, Arc::new(|id, app| { /* … */ }), cx);
//! });
//! ```
//!
//! Wiring (parent side):
//! ```ignore
//! let sel = ui::Select::new(cx);
//! sel.update(cx, |s, cx| {
//!     s.set_theme(theme);
//!     s.set_options(vec![ui::SelectOption { id: "a".into(), label: "A".into() }], cx);
//!     s.set_selected("a", cx);
//! });
//! cx.subscribe(&sel, |this, _sel, ev: &ui::SelectEvent, cx| {
//!     if let ui::SelectEvent::Changed(id) = ev { /* persist id */ }
//! }).detach();
//! ```

use std::sync::Arc;

use gpui::{
    anchored, deferred, div, prelude::*, px, Anchor, AnyElement, App, Context, Entity,
    EventEmitter, FocusHandle, Focusable, Hsla, IntoElement, MouseButton, SharedString, Window,
};

use crate::theme::{Theme, FONT};

/// Callback do preview: recebe o id da opção hovered e devolve o elemento
/// (ou `None` se ainda não há dados / preview desligado para esta opção).
pub type OptionPreviewFn = Arc<dyn Fn(&str, &App) -> Option<AnyElement> + Send + Sync>;

/// One row in the open menu.
#[derive(Clone, Debug)]
pub struct SelectOption {
    pub id: String,
    pub label: String,
    /// Optional rarity (`normal`/`magic`/`rare`/`unique`/…) → `Theme::rarity` color.
    pub rarity: Option<String>,
}

impl SelectOption {
    pub fn new(id: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            rarity: None,
        }
    }

    pub fn with_rarity(mut self, rarity: impl Into<String>) -> Self {
        self.rarity = Some(rarity.into());
        self
    }

    fn text_color(&self, th: &Theme) -> Hsla {
        self.rarity
            .as_deref()
            .map(|r| th.rarity(r))
            .unwrap_or(th.fg_0)
    }
}

/// Events emitted when the user picks an option or hovers one in the open menu.
#[derive(Clone, Debug, PartialEq)]
pub enum SelectEvent {
    /// The selected id changed (user click).
    Changed(String),
    /// Hover sobre uma opção do menu aberto. `None` = saiu do hover.
    /// O pai usa isto p/ disparar o cálculo de preview (debounce no pai).
    Hovered(Option<String>),
}

/// Interactive dropdown: closed trigger («label ▼») + floating option list.
pub struct Select {
    focus_handle: FocusHandle,
    theme: Theme,
    options: Vec<SelectOption>,
    selected_id: String,
    open: bool,
    placeholder: SharedString,
    /// Opção sob o rato (menu aberto).
    hovered_id: Option<String>,
    /// Preview ao lado do menu (itens/gems/jewels). `None` = selects sem preview
    /// (liga, idioma, tema, …).
    option_preview: Option<OptionPreviewFn>,
    preview_observing: bool,
    /// Força hover (gancho `EXILEPANEL_DEBUG_SELECT_PREVIEW`).
    debug_force_hover: bool,
}

impl Select {
    /// Create an empty select, wrapped in an [`Entity`].
    pub fn new(cx: &mut gpui::App) -> Entity<Self> {
        cx.new(|cx| Self {
            focus_handle: cx.focus_handle(),
            theme: Theme::dark(),
            options: Vec::new(),
            selected_id: String::new(),
            open: false,
            placeholder: SharedString::from(crate::i18n::t("Choose…")),
            hovered_id: None,
            option_preview: None,
            preview_observing: false,
            debug_force_hover: false,
        })
    }

    pub fn set_theme(&mut self, theme: Theme) {
        self.theme = theme;
    }

    pub fn set_placeholder(&mut self, placeholder: impl Into<SharedString>) {
        self.placeholder = placeholder.into();
    }

    /// Liga o slot de preview e observa `host` p/ re-render quando a cache do
    /// pai actualiza (padrão `ItemTip` / `contrib_cache`).
    pub fn set_option_preview<T: 'static>(
        &mut self,
        host: &Entity<T>,
        preview: OptionPreviewFn,
        cx: &mut Context<Self>,
    ) {
        self.option_preview = Some(preview);
        if !self.preview_observing {
            cx.observe(host, |_, _, cx| cx.notify()).detach();
            self.preview_observing = true;
        }
        cx.notify();
    }

    /// Desliga o preview (selects de settings, etc.).
    pub fn clear_option_preview(&mut self, cx: &mut Context<Self>) {
        self.option_preview = None;
        cx.notify();
    }

    /// Replace the option list (does not emit). Keeps `selected_id` as-is.
    pub fn set_options(&mut self, options: Vec<SelectOption>, cx: &mut Context<Self>) {
        self.options = options;
        cx.notify();
    }

    /// Set the selected id (does not emit). Closes the menu **only** when the
    /// id actually changes — calling this every parent render with the same id
    /// must not shut a menu the user just opened (ver league select / stash).
    pub fn set_selected(&mut self, id: impl Into<String>, cx: &mut Context<Self>) {
        let id = id.into();
        if self.selected_id == id {
            return;
        }
        self.selected_id = id;
        if !self.debug_force_hover {
            self.open = false;
            self.hovered_id = None;
        }
        cx.notify();
    }

    pub fn selected(&self) -> &str {
        &self.selected_id
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn options(&self) -> &[SelectOption] {
        &self.options
    }

    pub fn hovered_id(&self) -> Option<&str> {
        self.hovered_id.as_deref()
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.open = false;
        self.hovered_id = None;
        self.debug_force_hover = false;
        cx.notify();
    }

    /// Abre o menu e simula hover na opção `index` (gancho de debug / captura).
    /// Emite [`SelectEvent::Hovered`] para o pai disparar o cálculo.
    pub fn debug_open_preview(&mut self, option_index: usize, cx: &mut Context<Self>) {
        self.open = true;
        self.debug_force_hover = true;
        if let Some(opt) = self.options.get(option_index).cloned() {
            self.hovered_id = Some(opt.id.clone());
            cx.emit(SelectEvent::Hovered(Some(opt.id)));
        } else {
            self.hovered_id = None;
        }
        cx.notify();
    }

    fn selected_option(&self) -> Option<&SelectOption> {
        self.options.iter().find(|o| o.id == self.selected_id)
    }

    fn selected_label(&self) -> SharedString {
        if let Some(opt) = self.selected_option() {
            return SharedString::from(opt.label.clone());
        }
        if self.selected_id.is_empty() {
            self.placeholder.clone()
        } else {
            SharedString::from(self.selected_id.clone())
        }
    }

    fn set_hovered(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        if self.hovered_id == id {
            return;
        }
        self.hovered_id = id.clone();
        cx.emit(SelectEvent::Hovered(id));
        cx.notify();
    }
}

impl EventEmitter<SelectEvent> for Select {}

impl Focusable for Select {
    fn focus_handle(&self, _cx: &gpui::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for Select {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let th = self.theme.clone();
        let open = self.open;
        let selected_id = self.selected_id.clone();
        let hovered_id = self.hovered_id.clone();
        let label = self.selected_label();
        let label_color = self
            .selected_option()
            .map(|o| o.text_color(&th))
            .unwrap_or(th.ramp_3);
        let options = self.options.clone();
        let has_preview = self.option_preview.is_some();

        let trigger = div()
            .id("select-trigger")
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .w_full()
            .px_2()
            .py_1()
            .rounded_xs()
            .border_1()
            .border_color(if open { th.focus } else { th.line_1 })
            .bg(th.surface_input)
            .font_family(FONT)
            .text_size(px(12.0))
            .cursor_pointer()
            .hover(|s| s.border_color(th.line_2))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _ev, window, cx| {
                    this.open = !this.open;
                    if !this.open {
                        this.hovered_id = None;
                        this.debug_force_hover = false;
                        cx.emit(SelectEvent::Hovered(None));
                    }
                    this.focus_handle.focus(window, cx);
                    cx.notify();
                }),
            )
            .child(div().text_color(label_color).child(label))
            .child(
                div()
                    .text_color(th.ramp_2)
                    .text_size(px(10.0))
                    .child(if open { "▲" } else { "▼" }),
            );

        // Só o trigger conta para a altura — o menu flutua por cima do resto.
        let mut root = div()
            .track_focus(&self.focus_handle)
            .key_context("Select")
            .relative()
            .w_full()
            .child(trigger);

        if open {
            // Largura do trigger: o menu `anchored` foge ao overflow dos
            // ancestors (ex. stash `overflow_y_scroll`), como o PopoverMenu do Zed.
            let mut menu = div()
                .id("select-menu")
                .mt(px(2.0))
                .w_full()
                .min_w(px(180.0))
                .max_h(px(220.0))
                .overflow_y_scroll()
                .rounded_xs()
                .border_1()
                .border_color(th.border_strong)
                .bg(th.surface_elevated)
                .occlude()
                .shadow_md()
                .flex()
                .flex_col();

            if options.is_empty() {
                menu = menu.child(
                    div()
                        .px_2()
                        .py_1()
                        .text_color(th.ramp_3)
                        .font_family(FONT)
                        .text_size(px(12.0))
                        .child(crate::i18n::t("No options")),
                );
            } else {
                for opt in options {
                    let id = opt.id.clone();
                    let is_sel = id == selected_id;
                    let is_hov = hovered_id.as_deref() == Some(id.as_str());
                    let row_th = th.clone();
                    let text_color = opt.text_color(&row_th);
                    let row_id = id.clone();
                    menu = menu.child(
                        div()
                            .id(SharedString::from(format!("select-opt-{id}")))
                            .px_2()
                            .py_1()
                            .cursor_pointer()
                            .bg(if is_hov {
                                row_th.surface_hover
                            } else if is_sel {
                                row_th.bg_2
                            } else {
                                row_th.bg_0
                            })
                            .hover(|s| s.bg(row_th.surface_hover))
                            .on_hover(cx.listener(move |this, hovered, _window, cx| {
                                if this.debug_force_hover {
                                    return;
                                }
                                if *hovered {
                                    this.set_hovered(Some(row_id.clone()), cx);
                                } else if this.hovered_id.as_deref() == Some(row_id.as_str()) {
                                    this.set_hovered(None, cx);
                                }
                            }))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _ev, _window, cx| {
                                    if this.selected_id != id {
                                        this.selected_id = id.clone();
                                        cx.emit(SelectEvent::Changed(id.clone()));
                                    }
                                    this.open = false;
                                    this.hovered_id = None;
                                    this.debug_force_hover = false;
                                    cx.emit(SelectEvent::Hovered(None));
                                    cx.notify();
                                }),
                            )
                            .child(
                                div()
                                    .text_color(text_color)
                                    .font_family(FONT)
                                    .text_size(px(12.0))
                                    .child(opt.label),
                            ),
                    );
                }
            }

            // Preview ao lado do menu. `snap_to_window` garante que menu+preview
            // cabem na janela (desloca se necessário).
            let preview_el = if has_preview {
                hovered_id.as_ref().and_then(|hid| {
                    self.option_preview
                        .as_ref()
                        .and_then(|f| f(hid, cx))
                })
            } else {
                None
            };

            let mut floating = div()
                .flex()
                .flex_row()
                .items_start()
                .gap_2()
                .child(menu);
            if let Some(prev) = preview_el {
                floating = floating.child(div().mt(px(2.0)).flex_shrink_0().child(prev));
            }

            root = root.child(
                deferred(
                    anchored()
                        .anchor(Anchor::TopLeft)
                        .snap_to_window_with_margin(px(12.))
                        .child(floating),
                )
                .with_priority(1),
            );
        }

        let _ = window;
        root
    }
}
