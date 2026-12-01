//! i18n da app GPUI (en + pt-PT).
//!
//! Chave = o texto em inglês (o código lê-se: `t("Damage")`). Os textos vêm
//! de `locales/<língua>.json` (embutidos no binário): `en.json` permite afinar
//! o inglês sem mexer no código; `pt-PT.json` é a tradução. Chave em falta na
//! língua ativa → inglês → a própria chave (nunca falha).
//!
//! Frases com valores: `tf("Build '{}' deleted.", &[&name])` — cada `{}` é
//! substituído pelos argumentos, por ordem (a tradução pode reordenar com
//! `{0}`, `{1}`…).
//!
//! A língua é global (settings `language`): `set_language("pt-PT")` na
//! arranque e quando o dropdown das Settings muda; o render seguinte já sai
//! traduzido.

use std::collections::HashMap;
use std::fmt::Display;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::OnceLock;

const EN_JSON: &str = include_str!("../locales/en.json");
const PT_PT_JSON: &str = include_str!("../locales/pt-PT.json");

/// Línguas suportadas: (código das settings, nome no dropdown).
pub const LANGUAGES: &[(&str, &str)] = &[("en", "English"), ("pt-PT", "Português (Portugal)")];

static LANG: AtomicU8 = AtomicU8::new(0);

type Table = HashMap<&'static str, &'static str>;

fn parse(src: &'static str) -> Table {
    let v: serde_json::Map<String, serde_json::Value> = serde_json::from_str(src).unwrap_or_default();
    v.into_iter()
        .filter_map(|(k, v)| {
            let v = v.as_str()?.to_string();
            Some((&*Box::leak(k.into_boxed_str()), &*Box::leak(v.into_boxed_str())))
        })
        .collect()
}

fn tables() -> &'static [Table; 2] {
    static T: OnceLock<[Table; 2]> = OnceLock::new();
    T.get_or_init(|| [parse(EN_JSON), parse(PT_PT_JSON)])
}

/// Normaliza o código guardado nas settings ("pt" antigo → "pt-PT").
pub fn normalize(code: &str) -> &'static str {
    match code.trim() {
        c if c.eq_ignore_ascii_case("pt") || c.eq_ignore_ascii_case("pt-PT") || c.eq_ignore_ascii_case("pt_PT") => "pt-PT",
        _ => "en",
    }
}

pub fn set_language(code: &str) {
    LANG.store(if normalize(code) == "pt-PT" { 1 } else { 0 }, Ordering::Relaxed);
}

pub fn language() -> &'static str {
    if LANG.load(Ordering::Relaxed) == 1 { "pt-PT" } else { "en" }
}

/// Texto traduzido de `key` (texto inglês).
pub fn t(key: &'static str) -> &'static str {
    let [en, pt] = tables();
    if LANG.load(Ordering::Relaxed) == 1 {
        if let Some(v) = pt.get(key) {
            return v;
        }
    }
    en.get(key).copied().unwrap_or(key)
}

/// `t` + substituição de `{}` (por ordem) ou `{0}`, `{1}`… pelos argumentos.
pub fn tf(key: &'static str, args: &[&dyn Display]) -> String {
    let tpl = t(key);
    let mut out = String::with_capacity(tpl.len() + 16);
    let mut next = 0usize;
    let mut rest = tpl;
    while let Some(i) = rest.find('{') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        match after.find('}') {
            Some(j) if after[..j].chars().all(|c| c.is_ascii_digit()) => {
                let idx = if j == 0 {
                    next += 1;
                    next - 1
                } else {
                    after[..j].parse().unwrap_or(usize::MAX)
                };
                match args.get(idx) {
                    Some(a) => out.push_str(&a.to_string()),
                    None => out.push_str(&rest[i..i + 2 + j]),
                }
                rest = &after[j + 1..];
            }
            _ => {
                out.push('{');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fallback_and_format() {
        set_language("en");
        assert_eq!(t("__missing__"), "__missing__");
        assert_eq!(tf("{} of {}", &[&1, &"x"]), "1 of x");
        assert_eq!(tf("{1}-{0}", &[&"a", &"b"]), "b-a");
        assert_eq!(normalize("pt"), "pt-PT");
    }

    #[test]
    fn locales_parse() {
        let [en, pt] = tables();
        assert!(en.len() > 100 && pt.len() == en.len());
        assert!(pt.values().all(|v| !v.is_empty()));
        set_language("pt-PT");
        assert_eq!(t("Calculating…"), "A calcular…");
        assert_eq!(tf("Build '{}' deleted.", &[&"X"]), "Build 'X' apagada.");
        set_language("en");
        assert_eq!(t("Calculating…"), "Calculating…");
    }
}
