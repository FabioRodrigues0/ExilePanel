//! Ícone de marca da janela GPUI (X11 `_NET_WM_ICON`).
//!
//! O PNG vem de `assets/branding/icon` e é embutido no binário. No Wayland
//! nativo o GPUI ignora este campo — o ícone aparece via ficheiro `.desktop`
//! com `StartupWMClass`/`app_id` iguais a `exilepanel-gpui`.
//!
//! 128px de propósito: um 256×256 excede `XMaxRequestSize` típico (65535
//! unidades de 4 bytes ≈ 262 KiB) e o `change_property32` do gpui não usa
//! BIG-REQUESTS, por isso `_NET_WM_ICON` ficava vazio.

use std::sync::Arc;

use image::RgbaImage;

const ICON_PNG: &[u8] = include_bytes!("../../assets/branding/icon/icon_128.png");

pub fn window_icon() -> Option<Arc<RgbaImage>> {
    let img = image::load_from_memory(ICON_PNG).ok()?.to_rgba8();
    Some(Arc::new(img))
}
