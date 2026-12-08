//! Keyboard-editable single-line TEXT input (gpui `Render` view).
//!
//! Sibling of [`crate::NumberInput`] but for free text (search boxes, names).
//! Click to focus, type to edit, `Enter` commits, `Escape` blurs, `Backspace`
//! deletes. Announces edits through an [`EventEmitter`].
//!
//! Wiring (parent side):
//! ```ignore
//! let field = ui::TextEdit::new(cx);
//! field.update(cx, |f, _| { f.set_theme(theme); f.set_placeholder("Pesquisar…"); });
//! cx.subscribe(&field, |this, _input, ev: &ui::TextEditEvent, cx| {
//!     if let ui::TextEditEvent::Changed(s) = ev { /* read s */ }
//! }).detach();
//! ```

use gpui::{
    div, prelude::*, px, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement,
    KeyDownEvent, MouseButton, SharedString, Window,
};

use crate::theme::{Theme, FONT};

/// Events emitted as the buffer changes.
#[derive(Clone, Debug, PartialEq)]
pub enum TextEditEvent {
    /// The buffer changed; payload is the full current text.
    Changed(String),
    /// `Enter` was pressed (field also blurs); payload is the current text.
    Committed(String),
}

/// A small, keyboard-editable single-line text input view.
pub struct TextEdit {
    focus_handle: FocusHandle,
    buffer: String,
    theme: Theme,
    placeholder: SharedString,
}

impl TextEdit {
    /// Create an empty text input, wrapped in an [`Entity`].
    pub fn new(cx: &mut gpui::App) -> Entity<Self> {
        cx.new(|cx| Self {
            focus_handle: cx.focus_handle(),
            buffer: String::new(),
            theme: Theme::dark(),
            placeholder: SharedString::default(),
        })
    }

    pub fn set_theme(&mut self, theme: Theme) {
        self.theme = theme;
    }

    pub fn set_placeholder(&mut self, placeholder: impl Into<SharedString>) {
        self.placeholder = placeholder.into();
    }

    /// Replace the buffer (does not emit).
    pub fn set_text(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.buffer = text.into();
        cx.notify();
    }

    pub fn text(&self) -> &str {
        &self.buffer
    }

    pub fn focus_handle(&self) -> &FocusHandle {
        &self.focus_handle
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let ks = &event.keystroke;
        // Ignore shortcuts / AltGr combos (não escrevem texto).
        if ks.modifiers.control || ks.modifiers.alt || ks.modifiers.platform {
            return;
        }
        let key = ks.key.as_str();
        let mut changed = false;
        match key {
            "backspace" => {
                if self.buffer.pop().is_some() {
                    changed = true;
                }
            }
            "enter" => {
                window.blur(cx);
                cx.emit(TextEditEvent::Committed(self.buffer.clone()));
                cx.notify();
                return;
            }
            "escape" => {
                window.blur(cx);
                cx.notify();
                return;
            }
            "space" => {
                self.buffer.push(' ');
                changed = true;
            }
            _ => {
                // Caráter imprimível produzido pela tecla (respeita shift/layout).
                if let Some(c) = ks.key_char.as_ref() {
                    if !c.is_empty() && !c.chars().any(|ch| ch.is_control()) {
                        self.buffer.push_str(c);
                        changed = true;
                    }
                }
            }
        }
        if changed {
            cx.emit(TextEditEvent::Changed(self.buffer.clone()));
            cx.notify();
        }
    }
}

impl EventEmitter<TextEditEvent> for TextEdit {}

impl Focusable for TextEdit {
    fn focus_handle(&self, _cx: &gpui::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for TextEdit {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let th = &self.theme;
        let focused = self.focus_handle.is_focused(window);
        let is_empty = self.buffer.is_empty();
        let border_color = if focused { th.focus } else { th.line_1 };

        let text_el = if is_empty && !focused {
            div()
                .text_color(th.ramp_3)
                .child(self.placeholder.clone())
                .into_any_element()
        } else {
            let mut row = div().flex().items_center();
            if !is_empty {
                row = row.child(div().text_color(th.fg_0).child(self.buffer.clone()));
            }
            if focused {
                row = row.child(div().ml(px(1.0)).w(px(1.0)).h(px(14.0)).bg(th.focus));
            }
            row.into_any_element()
        };

        div()
            .track_focus(&self.focus_handle)
            .key_context("TextEdit")
            .flex()
            .items_center()
            .px_2()
            .py_1()
            .rounded_xs()
            .border_1()
            .border_color(border_color)
            .bg(th.surface_input)
            .font_family(FONT)
            .text_size(px(13.0))
            .cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _ev, window, cx| {
                    this.focus_handle.focus(window, cx);
                    cx.notify();
                }),
            )
            .on_key_down(cx.listener(Self::on_key_down))
            .child(text_el)
    }
}
