//! Número que pisca verde/vermelho quando o valor muda (ex.: tiles do
//! Overview depois de equipar um item ou alocar um nó).
//!
//! Guarda o último valor por chave (thread-local, só UI): ao mudar, começa
//! uma animação nova (id com a «geração») que vai da cor de ganho/perda até
//! à cor normal. [`flash_scope`] limpa a memória quando muda o contexto
//! (outra personagem/jogo), para não piscar tudo ao trocar de build.

use std::cell::RefCell;
use std::collections::HashMap;
use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{div, ease_out_quint, px, Animation, AnimationExt, AnyElement, Hsla, SharedString};

use crate::theme::{Theme, FONT};

/// Duração do flash.
const FLASH_MS: u64 = 1200;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Mem {
    value: f64,
    /// Nº de mudanças vistas (0 = nunca mudou → sem flash).
    generation: u64,
    up: bool,
    /// Quando mudou pela última vez (o flash só se mostra logo a seguir:
    /// voltar ao ecrã mais tarde não o repete).
    changed: Option<Instant>,
}

thread_local! {
    static MEM: RefCell<(String, HashMap<String, Mem>)> = RefCell::new((String::new(), HashMap::new()));
}

/// Contexto atual (ex. «poe2:Personagem»). Ao mudar, esquece os valores
/// guardados: o primeiro render do novo contexto não pisca.
pub fn flash_scope(scope: &str) {
    MEM.with(|m| {
        let mut m = m.borrow_mut();
        if m.0 != scope {
            m.0 = scope.to_string();
            m.1.clear();
        }
    });
}

/// Regista `value` para `key` e devolve (geração, subiu?) da última mudança;
/// geração 0 = sem flash a mostrar (nunca mudou, ou mudou há mais tempo que
/// a duração do flash).
fn observe(key: &str, value: f64) -> (u64, bool) {
    MEM.with(|m| {
        let mut m = m.borrow_mut();
        let e = m
            .1
            .entry(key.to_string())
            .or_insert(Mem { value, generation: 0, up: true, changed: None });
        if (e.value - value).abs() > 1e-9 * value.abs().max(1.0) {
            e.up = value > e.value;
            e.value = value;
            e.generation += 1;
            e.changed = Some(Instant::now());
        }
        let fresh = e.changed.is_some_and(|t| t.elapsed() < Duration::from_millis(FLASH_MS));
        (if fresh { e.generation } else { 0 }, e.up)
    })
}

fn lerp(a: Hsla, b: Hsla, t: f32) -> Hsla {
    // Interpolação em RGB para não dar a volta ao círculo de matiz.
    let (a, b) = (a.to_rgb(), b.to_rgb());
    let m = |x: f32, y: f32| x + (y - x) * t;
    gpui::Rgba { r: m(a.r, b.r), g: m(a.g, b.g), b: m(a.b, b.b), a: m(a.a, b.a) }.into()
}

/// Texto `text` de um número `value` (identificado por `key`), na cor
/// `color`, que pisca com a cor de ganho (subiu) ou perda (desceu) quando o
/// valor muda. `higher_is_better = false` inverte as cores (custos, …).
pub fn flash_value(
    theme: &Theme,
    key: &str,
    value: f64,
    text: impl Into<SharedString>,
    color: Hsla,
    size: f32,
    higher_is_better: bool,
) -> AnyElement {
    let (generation, up) = observe(key, value);
    let el = div().font_family(FONT).text_size(px(size)).text_color(color).child(text.into());
    if generation == 0 {
        return el.into_any_element();
    }
    let flash = if up == higher_is_better { theme.delta_pos } else { theme.delta_neg };
    el.with_animation(
        SharedString::from(format!("flash-{key}-{generation}")),
        Animation::new(Duration::from_millis(FLASH_MS)).with_easing(ease_out_quint()),
        move |el, t| el.text_color(lerp(flash, color, t)),
    )
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generation_counts_changes_and_direction() {
        flash_scope("test-a");
        assert_eq!(observe("Life", 100.0), (0, true));
        assert_eq!(observe("Life", 100.0), (0, true));
        assert_eq!(observe("Life", 120.0), (1, true));
        assert_eq!(observe("Life", 90.0), (2, false));
        // Outro contexto: esquece.
        flash_scope("test-b");
        assert_eq!(observe("Life", 50.0), (0, true));
    }
}
