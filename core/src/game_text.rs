//! Texto vindo do jogo (API GGG) pronto a mostrar.
//!
//! A GGG marca termos com `[Tag]` / `[Tag|Texto]` (ex. `[Physical] Damage`,
//! `[ElementalDamage|Elemental] Damage`, `[Strength|Str]`) e alguns nomes de
//! propriedade trazem marcadores `{0}`, `{1}` para os valores. Aqui fica uma
//! só conversão genérica, usada pelos modelos de item (propriedades,
//! requisitos, mods, itens encaixados, stash).

/// `[Tag]` → `Tag`, `[Tag|Texto]` → `Texto`. Texto sem markup fica igual.
pub fn plain(s: &str) -> String {
    crate::account::character_link::clean(s)
}

/// Substitui `{0}`, `{1}`… pelos valores, por ordem. Devolve `None` se o
/// nome não tem marcadores (fica «Nome: valores»).
pub fn fill_placeholders(name: &str, values: &[String]) -> Option<String> {
    if !name.contains("{0}") {
        return None;
    }
    let mut out = name.to_string();
    for (i, v) in values.iter().enumerate() {
        out = out.replace(&format!("{{{i}}}"), v);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_strips_tags_generically() {
        assert_eq!(plain("[Physical] Damage"), "Physical Damage");
        assert_eq!(plain("[ElementalDamage|Elemental] Damage"), "Elemental Damage");
        assert_eq!(plain("[Critical|Critical Hit] Chance"), "Critical Hit Chance");
        assert_eq!(plain("[Strength|Str]"), "Str");
        assert_eq!(plain("[Talisman]"), "Talisman");
        assert_eq!(plain("+18% to [Resistances|Cold Resistance] and [Chaos]"), "+18% to Cold Resistance and Chaos");
        assert_eq!(plain("Adds 9 to 15 Cold Damage"), "Adds 9 to 15 Cold Damage");
        assert_eq!(plain(""), "");
    }

    #[test]
    fn placeholders_filled_in_order() {
        let v = vec!["120".to_string(), "3".to_string()];
        assert_eq!(
            fill_placeholders("Recovers {0} Life over {1} Seconds", &v).as_deref(),
            Some("Recovers 120 Life over 3 Seconds")
        );
        assert_eq!(fill_placeholders("Armour", &v), None);
    }
}
