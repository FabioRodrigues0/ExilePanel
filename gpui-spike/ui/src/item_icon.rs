//! Ícone/arte de item — `img(path)` local ou placeholder.
//!
//! O download/cache fica no app (`icons::resolve` / `cached`); aqui só se desenha.

use std::path::Path;

use gpui::{div, img, prelude::*, px, AnyElement, ObjectFit};

use crate::theme::Theme;

/// Arte do item (ficheiro em cache) ou quadrado placeholder.
pub fn item_icon(theme: &Theme, path: Option<&Path>, w: f32, h: f32) -> AnyElement {
    if let Some(p) = path {
        return img(p.to_path_buf())
            .w(px(w))
            .h(px(h))
            .object_fit(ObjectFit::Contain)
            .rounded_sm()
            .into_any_element();
    }
    div()
        .w(px(w))
        .h(px(h))
        .flex_shrink_0()
        .bg(theme.bg_2)
        .border_1()
        .border_color(theme.line_0)
        .rounded_sm()
        .into_any_element()
}

/// Resolve URL cru → path em cache (se o chamador tiver `resolve`/`cached`).
/// Conveniência p/ apps que já têm o path.
pub fn item_icon_url(
    theme: &Theme,
    cached_path: Option<impl AsRef<Path>>,
    w: f32,
    h: f32,
) -> AnyElement {
    item_icon(theme, cached_path.as_ref().map(|p| p.as_ref()), w, h)
}
