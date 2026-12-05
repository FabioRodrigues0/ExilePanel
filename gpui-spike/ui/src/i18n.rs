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

/// Template compilado: os pedaços literais entre `{}`/`{n}` (n = índice do
/// argumento no texto inglês, por ordem).
struct Tpl {
    parts: Vec<&'static str>,
    key: &'static str,
}

fn split_tpl(key: &'static str) -> Option<Tpl> {
    let mut parts = vec![];
    let mut rest = key;
    let mut n = 0;
    while let Some(i) = rest.find('{') {
        let after = &rest[i + 1..];
        let j = after.find('}')?;
        if !after[..j].chars().all(|c| c.is_ascii_digit()) {
            return None;
        }
        parts.push(&rest[..i]);
        rest = &after[j + 1..];
        n += 1;
    }
    parts.push(rest);
    // Só vale a pena com algum texto fixo (senão "{}" bate em tudo).
    (n > 0 && parts.iter().map(|p| p.trim().len()).sum::<usize>() >= 3).then_some(Tpl { parts, key })
}

/// Templates (chaves com `{}`) por língua, os mais específicos (mais texto
/// fixo) primeiro.
fn templates() -> &'static [Vec<Tpl>; 2] {
    static T: OnceLock<[Vec<Tpl>; 2]> = OnceLock::new();
    T.get_or_init(|| {
        let build = |t: &Table| {
            let mut v: Vec<Tpl> = t.keys().filter_map(|k| split_tpl(k)).collect();
            v.sort_by_key(|t| std::cmp::Reverse(t.parts.iter().map(|p| p.len()).sum::<usize>()));
            v
        };
        let [en, pt] = tables();
        [build(en), build(pt)]
    })
}

fn match_tpl<'a>(t: &Tpl, s: &'a str) -> Option<Vec<&'a str>> {
    let first = t.parts[0];
    let last = *t.parts.last()?;
    if !s.starts_with(first) || !s.ends_with(last) || s.len() < first.len() + last.len() {
        return None;
    }
    let body = &s[first.len()..s.len() - last.len()];
    let mid = &t.parts[1..t.parts.len() - 1];
    let mut caps = vec![];
    let mut rest = body;
    for p in mid {
        if p.is_empty() {
            return None; // "{}{}" ambíguo
        }
        let i = rest.find(p)?;
        caps.push(&rest[..i]);
        rest = &rest[i + p.len()..];
    }
    caps.push(rest);
    Some(caps)
}

fn tr_depth(s: &str, depth: u8) -> String {
    let lang = LANG.load(Ordering::Relaxed) as usize;
    let [en, pt] = tables();
    let table = if lang == 1 { pt } else { en };
    if let Some(v) = table.get(s) {
        return v.to_string();
    }
    if depth > 0 || s.is_empty() {
        return s.to_string();
    }
    for tpl in templates()[lang].iter() {
        if let Some(caps) = match_tpl(tpl, s) {
            // As partes variáveis são nomes do jogo (nós, items, tipos) e números:
            // ficam como estão (traduzi-las trocava "Passive: Life" por "Vida").
            let refs: Vec<&dyn Display> = caps.iter().map(|a| a as &dyn Display).collect();
            return tf(tpl.key, &refs);
        }
    }
    s.to_string()
}

/// Traduz texto DINÂMICO já montado em inglês (vindo do `core`: fontes de
/// breakdown, notas, erros): igual a uma chave → tradução; senão o primeiro
/// template (`"Base {} duration"`) que bate (as partes variáveis ficam como
/// estão); senão o próprio texto. O core fica sem dependência de i18n.
pub fn tr(s: &str) -> String {
    tr_depth(s, 0)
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

/// A língua é global: os testes que a mudam não podem correr em paralelo.
#[cfg(test)]
pub(crate) static TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;

    use super::TEST_LOCK as LOCK;

    #[test]
    fn fallback_and_format() {
        let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        set_language("en");
        assert_eq!(t("__missing__"), "__missing__");
        assert_eq!(tf("{} of {}", &[&1, &"x"]), "1 of x");
        assert_eq!(tf("{1}-{0}", &[&"a", &"b"]), "b-a");
        assert_eq!(normalize("pt"), "pt-PT");
    }

    #[test]
    fn locales_parse() {
        let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let [en, pt] = tables();
        assert!(en.len() > 100 && pt.len() == en.len());
        assert!(pt.values().all(|v| !v.is_empty()));
        set_language("pt-PT");
        assert_eq!(t("Calculating…"), "A calcular…");
        assert_eq!(tf("Build '{}' deleted.", &[&"X"]), "Build 'X' apagada.");
        set_language("en");
        assert_eq!(t("Calculating…"), "Calculating…");
    }

    #[test]
    fn dynamic_templates() {
        let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let k: &'static str = "Base {} duration";
        let tpl = split_tpl(k).unwrap();
        assert_eq!(match_tpl(&tpl, "Base Ignite duration"), Some(vec!["Ignite"]));
        assert!(match_tpl(&tpl, "Something else").is_none());
        set_language("en");
        assert_eq!(tr("unknown text 123"), "unknown text 123");
    }

    #[test]
    fn core_strings_pt() {
        let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        set_language("pt-PT");
        assert_eq!(tr("Base Ignite duration"), "Duração base de Ignite");
        assert_eq!(tr("Fire: enemy defence (resist 21%, ×0.790)"), "Fire: defesa do inimigo (resist 21%, ×0.790)");
        assert_eq!(tr("Passive: Life"), "Passiva: Life");
        assert_eq!(tr("Level"), "Nível");
        assert_eq!(tr("Needs Bow — not in the active weapon set."), "Precisa de Bow — não há no weapon set ativo.");
        set_language("en");
        assert_eq!(tr("Base Ignite duration"), "Base Ignite duration");
    }
}
