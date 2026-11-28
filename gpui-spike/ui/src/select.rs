//! Small interactive select / dropdown (gpui `Render` view).
//!
//! Sibling of the visual-only [`crate::components::dropdown`]: this one opens a
//! list, tracks selection, and emits [`SelectEvent`] on change.
//!
//! The open menu is absolutely positioned + `deferred` so it overlays content
//! below without expanding the Select's layout height.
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

use gpui::{
    anchored, deferred, div, prelude::*, px, Anchor, Context, Entity, EventEmitter, FocusHandle,
    Focusable, Hsla, IntoElement, MouseButton, SharedString, Window,
};

use crate::theme::{Theme, FONT};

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

/// Events emitted when the user picks an option.
#[derive(Clone, Debug, PartialEq)]
pub enum SelectEvent {
    /// The selected id changed (user click).
    Changed(String),
}

/// Interactive dropdown: closed trigger («label ▼») + floating option list.
pub struct Select {
    focus_handle: FocusHandle,
    theme: Theme,
    options: Vec<SelectOption>,
    selected_id: String,
    open: bool,
    placeholder: SharedString,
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
            placeholder: SharedString::from("Escolher…"),
        })
    }

    pub fn set_theme(&mut self, theme: Theme) {
        self.theme = theme;
    }

    pub fn set_placeholder(&mut self, placeholder: impl Into<SharedString>) {
        self.placeholder = placeholder.into();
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
        self.open = false;
        cx.notify();
    }

    pub fn selected(&self) -> &str {
        &self.selected_id
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.open = false;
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
}

impl EventEmitter<SelectEvent> for Select {}

impl Focusable for Select {
    fn focus_handle(&self, _cx: &gpui::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for Select {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let th = self.theme.clone();
        let open = self.open;
        let selected_id = self.selected_id.clone();
        let label = self.selected_label();
        let label_color = self
            .selected_option()
            .map(|o| o.text_color(&th))
            .unwrap_or(th.ramp_3);
        let options = self.options.clone();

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
            .bg(th.bg_1)
            .font_family(FONT)
            .text_size(px(12.0))
            .cursor_pointer()
            .hover(|s| s.border_color(th.line_2))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _ev, window, cx| {
                    this.open = !this.open;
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
                .border_color(th.line_1)
                .bg(th.bg_0)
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
                        .child("Sem opções"),
                );
            } else {
                for opt in options {
                    let id = opt.id.clone();
                    let is_sel = id == selected_id;
                    let row_th = th.clone();
                    let text_color = opt.text_color(&row_th);
                    menu = menu.child(
                        div()
                            .id(SharedString::from(format!("select-opt-{id}")))
                            .px_2()
                            .py_1()
                            .cursor_pointer()
                            .bg(if is_sel { row_th.bg_2 } else { row_th.bg_0 })
                            .hover(|s| s.bg(row_th.bg_hover))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _ev, _window, cx| {
                                    if this.selected_id != id {
                                        this.selected_id = id.clone();
                                        cx.emit(SelectEvent::Changed(id.clone()));
                                    }
                                    this.open = false;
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

            root = root.child(
                deferred(
                    anchored()
                        .anchor(Anchor::TopLeft)
                        .snap_to_window_with_margin(px(8.))
                        .child(menu),
                )
                .with_priority(1),
            );
        }

        root
    }
}
