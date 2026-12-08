//! Requisitos de item não cumpridos (nível / Str / Dex / Int) e o badge que
//! os assinala nas listas.
//!
//! Genérico: compara os requisitos que o item traz (nome + valor em texto,
//! como vêm do import) com os atributos atuais da personagem. Nomes
//! reconhecidos pelo prefixo («Str»/«Strength», …), sem casos por item.

use gpui::prelude::*;
use gpui::{div, px, AnyElement, SharedString};

use crate::i18n::t;
use crate::theme::{Theme, FONT};

/// Atributos atuais da personagem (do cálculo).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Attributes {
    pub level: i64,
    pub str_: f64,
    pub dex: f64,
    pub int: f64,
}

/// Um requisito em falta: rótulo curto e o valor pedido.
#[derive(Clone, Debug, PartialEq)]
pub struct UnmetReq {
    pub label: &'static str,
    pub need: i64,
    pub have: i64,
}

fn leading_int(s: &str) -> Option<i64> {
    let digits: String = s.trim().chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse().ok()
}

/// Requisitos (`(nome, valor)`) que os `have` não cumprem.
pub fn unmet_requirements<'a>(
    reqs: impl IntoIterator<Item = (&'a str, &'a str)>,
    have: &Attributes,
) -> Vec<UnmetReq> {
    let mut out = Vec::new();
    for (name, value) in reqs {
        let Some(need) = leading_int(value) else { continue };
        let n = name.trim().to_ascii_lowercase();
        let (label, cur) = if n.starts_with("level") {
            ("Level", have.level)
        } else if n.starts_with("str") {
            ("Str", have.str_.floor() as i64)
        } else if n.starts_with("dex") {
            ("Dex", have.dex.floor() as i64)
        } else if n.starts_with("int") {
            ("Int", have.int.floor() as i64)
        } else {
            continue;
        };
        if cur < need {
            out.push(UnmetReq { label, need, have: cur });
        }
    }
    out
}

/// Badge pequeno vermelho com o que falta («Str 120 · Level 65»), para
/// linhas de lista. `None` se nada falta.
pub fn req_badge(theme: &Theme, unmet: &[UnmetReq]) -> Option<AnyElement> {
    if unmet.is_empty() {
        return None;
    }
    Some(
        div()
            .flex_none()
            .px_1()
            .rounded_xs()
            .border_1()
            .border_color(theme.delta_neg_dim)
            .text_color(theme.delta_neg)
            .font_family(FONT)
            .text_size(px(10.5))
            .child(SharedString::from(
                unmet
                    .iter()
                    .map(|u| format!("{} {}", t(u.label), u.need))
                    .collect::<Vec<_>>()
                    .join(" · "),
            ))
            .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_unmet() {
        let have = Attributes { level: 60, str_: 98.0, dex: 150.0, int: 40.0 };
        let reqs = [("Level", "65"), ("Str", "120"), ("Dexterity", "100"), ("Int", "40 (gem)")];
        let u = unmet_requirements(reqs, &have);
        assert_eq!(
            u,
            vec![
                UnmetReq { label: "Level", need: 65, have: 60 },
                UnmetReq { label: "Str", need: 120, have: 98 },
            ]
        );
        assert!(unmet_requirements([("Str", "98")], &have).is_empty());
        assert!(unmet_requirements([("Weird", "999")], &have).is_empty());
    }
}
