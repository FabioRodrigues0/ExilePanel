//! Keyboard-editable numeric text input (gpui `Render` view).
//!
//! Unlike the display-only `components::text_input`, this is a focusable,
//! stateful entity: click to focus, type to edit, `Enter`/`Escape` to blur.
//! It accepts digits, a single `.` and a leading `-`, clamps to optional
//! bounds on read, and announces edits through an [`EventEmitter`].
//!
//! Wiring (parent side):
//! ```ignore
//! let field = ui::NumberInput::new(cx, 0.0);
//! field.update(cx, |f, _| { f.set_bounds(Some(0.0), None); f.set_placeholder("min"); });
//! cx.subscribe(&field, |_this, input, ev: &ui::NumberInputEvent, cx| {
//!     if let ui::NumberInputEvent::Changed(v) = ev { /* read *v */ }
//! }).detach();
//! // read any time: field.read(cx).value()
//! ```

use gpui::{
    div, prelude::*, px, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement,
    KeyDownEvent, MouseButton, SharedString, Window,
};

use crate::theme::{Theme, FONT};

/// Events emitted as the buffer changes.
#[derive(Clone, Debug, PartialEq)]
pub enum NumberInputEvent {
    /// The buffer changed; payload is the freshly parsed (and clamped) value.
    Changed(Option<f64>),
    /// `Enter` was pressed (field also blurs); payload is the current value.
    Committed(Option<f64>),
}

/// A small, keyboard-editable numeric input view.
pub struct NumberInput {
    focus_handle: FocusHandle,
    buffer: String,
    min: Option<f64>,
    max: Option<f64>,
    theme: Theme,
    placeholder: SharedString,
}

impl NumberInput {
    /// Create a new numeric input seeded with `initial`, wrapped in an [`Entity`].
    ///
    /// Defaults: no bounds, `Theme::dark()`, empty placeholder. Configure with
    /// [`set_bounds`](Self::set_bounds), [`set_theme`](Self::set_theme) and
    /// [`set_placeholder`](Self::set_placeholder) via `entity.update(cx, ..)`.
    pub fn new(cx: &mut gpui::App, initial: f64) -> Entity<Self> {
        cx.new(|cx| Self {
            focus_handle: cx.focus_handle(),
            buffer: format_initial(initial),
            min: None,
            max: None,
            theme: Theme::dark(),
            placeholder: SharedString::default(),
        })
    }

    /// Set (or clear) the min/max clamp applied when the value is read.
    pub fn set_bounds(&mut self, min: Option<f64>, max: Option<f64>) {
        self.min = min;
        self.max = max;
    }

    /// Swap the theme used to render the field.
    pub fn set_theme(&mut self, theme: Theme) {
        self.theme = theme;
    }

    /// Set the placeholder shown when the buffer is empty.
    pub fn set_placeholder(&mut self, placeholder: impl Into<SharedString>) {
        self.placeholder = placeholder.into();
    }

    /// Replace the buffer contents from a numeric value (does not emit).
    pub fn set_value(&mut self, value: f64, cx: &mut Context<Self>) {
        self.buffer = format_initial(value);
        cx.notify();
    }

    /// Current raw buffer text.
    /// Esvazia o campo (mostra o placeholder).
    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.buffer.clear();
        cx.notify();
    }

    pub fn text(&self) -> &str {
        &self.buffer
    }

    /// Parse the buffer into a clamped value, or `None` if empty/unparseable.
    pub fn value(&self) -> Option<f64> {
        parse_buffer(&self.buffer, self.min, self.max)
    }

    /// The field's focus handle (so a parent can focus it programmatically).
    pub fn focus_handle(&self) -> &FocusHandle {
        &self.focus_handle
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let ks = &event.keystroke;
        // Ignore anything combined with control/alt/super (shortcuts, AltGr, etc.).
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
                cx.emit(NumberInputEvent::Committed(self.value()));
                cx.notify();
                return;
            }
            "escape" => {
                window.blur(cx);
                cx.notify();
                return;
            }
            "." => {
                if !self.buffer.contains('.') {
                    self.buffer.push('.');
                    changed = true;
                }
            }
            "-" => {
                if self.buffer.is_empty() {
                    self.buffer.push('-');
                    changed = true;
                }
            }
            d if d.len() == 1 && d.as_bytes()[0].is_ascii_digit() => {
                self.buffer.push_str(d);
                changed = true;
            }
            _ => return,
        }

        if changed {
            cx.emit(NumberInputEvent::Changed(self.value()));
            cx.notify();
        }
    }
}

impl EventEmitter<NumberInputEvent> for NumberInput {}

impl Focusable for NumberInput {
    fn focus_handle(&self, _cx: &gpui::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for NumberInput {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let th = &self.theme;
        let focused = self.focus_handle.is_focused(window);
        let is_empty = self.buffer.is_empty();

        let border_color = if focused { th.focus } else { th.line_1 };

        // Text / placeholder, with a caret block when focused.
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
                row = row.child(
                    div()
                        .ml(px(1.0))
                        .w(px(1.0))
                        .h(px(14.0))
                        .bg(th.focus),
                );
            }
            row.into_any_element()
        };

        div()
            .track_focus(&self.focus_handle)
            .key_context("NumberInput")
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

/// Format an initial `f64` for the buffer: integers lose the `.0` suffix.
fn format_initial(v: f64) -> String {
    if v == 0.0 {
        String::new()
    } else if v.fract() == 0.0 {
        format!("{v:.0}")
    } else {
        // Trim a trailing zero-ish representation without locale surprises.
        let s = format!("{v}");
        s
    }
}

/// Parse a buffer into a clamped value. Shared, side-effect-free, and tested.
///
/// Returns `None` for an empty buffer or incomplete input (`"-"`, `"."`, `"-."`).
fn parse_buffer(buf: &str, min: Option<f64>, max: Option<f64>) -> Option<f64> {
    let t = buf.trim();
    if t.is_empty() {
        return None;
    }
    let mut v: f64 = t.parse().ok()?;
    if let Some(lo) = min {
        if v < lo {
            v = lo;
        }
    }
    if let Some(hi) = max {
        if v > hi {
            v = hi;
        }
    }
    Some(v)
}

#[cfg(test)]
mod tests {
    use super::parse_buffer;

    #[test]
    fn empty_is_none() {
        assert_eq!(parse_buffer("", None, None), None);
        assert_eq!(parse_buffer("   ", None, None), None);
    }

    #[test]
    fn incomplete_tokens_are_none() {
        assert_eq!(parse_buffer("-", None, None), None);
        assert_eq!(parse_buffer(".", None, None), None);
        assert_eq!(parse_buffer("-.", None, None), None);
        assert_eq!(parse_buffer("abc", None, None), None);
    }

    #[test]
    fn parses_plain_numbers() {
        assert_eq!(parse_buffer("42", None, None), Some(42.0));
        assert_eq!(parse_buffer("3.5", None, None), Some(3.5));
        assert_eq!(parse_buffer("-7", None, None), Some(-7.0));
        assert_eq!(parse_buffer("0", None, None), Some(0.0));
    }

    #[test]
    fn clamps_to_bounds() {
        assert_eq!(parse_buffer("5", Some(0.0), Some(10.0)), Some(5.0));
        assert_eq!(parse_buffer("-3", Some(0.0), Some(10.0)), Some(0.0));
        assert_eq!(parse_buffer("99", Some(0.0), Some(10.0)), Some(10.0));
        assert_eq!(parse_buffer("99", None, Some(10.0)), Some(10.0));
        assert_eq!(parse_buffer("-99", Some(-1.0), None), Some(-1.0));
    }
}
