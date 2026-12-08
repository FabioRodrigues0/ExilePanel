//! Lista de ligas para o select das Settings — sempre da GGG, nunca fixa.
//!
//! - PoE1: API pública de ligas (`GET api.pathofexile.com/leagues?type=main&realm=pc`).
//!   Traz todas as variantes (Softcore, Hardcore, SSF, HC SSF, Ruthless), com
//!   `endAt` e `category.current`.
//! - PoE2: essa API ignora o realm `poe2` (devolve as ligas de PoE1). A única
//!   lista pública é a da trade2 (`/api/trade2/data/leagues`), que só tem as
//!   ligas com trade (Softcore e Hardcore). As variantes SSF entram pelas
//!   personagens da conta (`GET /character/poe2`, campo `league`), que a API
//!   marca com `expired` quando a liga acabou.
//!
//! Ligas terminadas (`endAt` no passado, personagens `expired`) ficam de fora.

use serde::Deserialize;
use std::time::{SystemTime, UNIX_EPOCH};

const PUBLIC_LEAGUES_URL: &str = "https://api.pathofexile.com/leagues?type=main&realm=pc";
const TRADE2_LEAGUES_URL: &str = "https://www.pathofexile.com/api/trade2/data/leagues";
const USER_AGENT: &str = "ExilePanel/0.1";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct League {
    pub id: String,
    /// Liga temporária em curso (vai primeiro na lista).
    pub current: bool,
}

#[derive(Deserialize)]
struct PublicLeague {
    id: String,
    #[serde(default, rename = "endAt")]
    end_at: Option<String>,
    #[serde(default)]
    category: Option<PublicCategory>,
}

#[derive(Deserialize)]
struct PublicCategory {
    #[serde(default)]
    current: bool,
}

#[derive(Deserialize)]
struct TradeLeagues {
    result: Vec<TradeLeague>,
}

#[derive(Deserialize)]
struct TradeLeague {
    id: String,
    #[serde(default)]
    realm: Option<String>,
}

/// Segundos Unix de um instante ISO-8601 UTC da API (`2026-12-07T22:00:00Z`).
fn parse_utc(s: &str) -> Option<u64> {
    let b = s.as_bytes();
    if b.len() < 19 || b[4] != b'-' || b[7] != b'-' || b[10] != b'T' {
        return None;
    }
    let n = |r: std::ops::Range<usize>| s.get(r)?.parse::<i64>().ok();
    let (y, m, d) = (n(0..4)?, n(5..7)?, n(8..10)?);
    let (hh, mm, ss) = (n(11..13)?, n(14..16)?, n(17..19)?);
    // Dias desde 1970-01-01 (algoritmo days_from_civil).
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    u64::try_from(days * 86_400 + hh * 3600 + mm * 60 + ss).ok()
}

fn now_unix() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Ligas da API pública ainda ativas em `now`, as temporárias em curso primeiro.
pub fn parse_public_leagues(body: &str, now: u64) -> Result<Vec<League>, String> {
    let list: Vec<PublicLeague> =
        serde_json::from_str(body).map_err(|e| format!("leagues response parse failed: {e}"))?;
    let mut out: Vec<League> = list
        .into_iter()
        .filter(|l| l.end_at.as_deref().and_then(parse_utc).is_none_or(|end| end > now))
        .map(|l| League { current: l.category.is_some_and(|c| c.current), id: l.id })
        .collect();
    out.sort_by_key(|l| !l.current);
    Ok(out)
}

/// Ligas da trade2 para `realm` (pela ordem da API: temporárias primeiro).
pub fn parse_trade_leagues(body: &str, realm: &str) -> Result<Vec<League>, String> {
    let parsed: TradeLeagues =
        serde_json::from_str(body).map_err(|e| format!("leagues response parse failed: {e}"))?;
    Ok(parsed
        .result
        .into_iter()
        .filter(|l| l.realm.as_deref().is_none_or(|r| r == realm))
        .map(|l| League { id: l.id, current: false })
        .collect())
}

/// Junta as ligas das personagens da conta que ainda não expiraram
/// (`(liga, expired)`), sem repetir as que já estão na lista.
pub fn merge_character_leagues<'a>(
    list: &mut Vec<League>,
    chars: impl IntoIterator<Item = (&'a str, bool)>,
) {
    for (league, expired) in chars {
        let league = league.trim();
        if expired || league.is_empty() || list.iter().any(|l| l.id == league) {
            continue;
        }
        list.push(League { id: league.to_string(), current: false });
    }
}

async fn get_text(client: &reqwest::Client, url: &str) -> Result<String, String> {
    let resp = client
        .get(url)
        .header("User-Agent", USER_AGENT)
        .send()
        .await
        .map_err(|e| format!("leagues request failed: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("leagues request failed with status {}", resp.status()));
    }
    resp.text().await.map_err(|e| format!("leagues request failed: {e}"))
}

/// Ligas ativas de `game` ("poe1"/"poe2"). Sem rede ⇒ erro (sem lista fixa).
pub async fn fetch_leagues(client: &reqwest::Client, game: &str) -> Result<Vec<League>, String> {
    if game == "poe1" {
        parse_public_leagues(&get_text(client, PUBLIC_LEAGUES_URL).await?, now_unix())
    } else {
        parse_trade_leagues(&get_text(client, TRADE2_LEAGUES_URL).await?, "poe2")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Excerto real da API pública (2026-12-08), mais uma liga já terminada.
    const PUBLIC: &str = r#"[
      {"id":"Standard","realm":"pc","startAt":"2013-01-23T21:00:00Z","endAt":null,"category":{"id":"Standard"},"rules":[]},
      {"id":"Hardcore","realm":"pc","endAt":null,"category":{"id":"Standard"},"rules":[{"id":"Hardcore"}]},
      {"id":"Solo Self-Found","realm":"pc","endAt":null,"category":{"id":"Standard"},"rules":[{"id":"NoParties"}]},
      {"id":"Hardcore SSF","realm":"pc","endAt":null,"category":{"id":"Standard"},"rules":[{"id":"Hardcore"},{"id":"NoParties"}]},
      {"id":"Old League","realm":"pc","endAt":"2026-12-07T22:00:00Z","category":{"id":"Old"}},
      {"id":"Covens","realm":"pc","endAt":null,"category":{"id":"Coven","current":true}},
      {"id":"Hardcore Covens","realm":"pc","endAt":null,"category":{"id":"Coven","current":true}},
      {"id":"SSF Covens","realm":"pc","endAt":null,"category":{"id":"Coven","current":true}},
      {"id":"HC SSF Covens","realm":"pc","endAt":"2027-03-01T00:00:00Z","category":{"id":"Coven","current":true}}
    ]"#;

    fn ids(l: &[League]) -> Vec<&str> {
        l.iter().map(|l| l.id.as_str()).collect()
    }

    #[test]
    fn parse_utc_matches_known_instants() {
        assert_eq!(parse_utc("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_utc("2026-12-07T22:00:00Z"), Some(1_796_680_800));
        assert_eq!(parse_utc("2000-03-01T00:00:00Z"), Some(951_868_800));
        assert_eq!(parse_utc("garbage"), None);
    }

    #[test]
    fn public_leagues_keep_all_variants_drop_ended_current_first() {
        let now = parse_utc("2026-12-08T12:00:00Z").unwrap();
        let l = parse_public_leagues(PUBLIC, now).unwrap();
        assert_eq!(
            ids(&l),
            [
                "Covens",
                "Hardcore Covens",
                "SSF Covens",
                "HC SSF Covens",
                "Standard",
                "Hardcore",
                "Solo Self-Found",
                "Hardcore SSF",
            ]
        );
        assert!(l[0].current && !l[4].current);
    }

    #[test]
    fn league_ending_later_is_kept_until_it_ends() {
        let before = parse_utc("2026-12-07T21:59:59Z").unwrap();
        assert!(ids(&parse_public_leagues(PUBLIC, before).unwrap()).contains(&"Old League"));
        let at_end = parse_utc("2026-12-07T22:00:00Z").unwrap();
        assert!(!ids(&parse_public_leagues(PUBLIC, at_end).unwrap()).contains(&"Old League"));
    }

    #[test]
    fn trade_leagues_filter_realm() {
        let body = r#"{"result":[{"id":"Standard","realm":"poe2","text":"Standard"},
            {"id":"Hardcore","realm":"poe2","text":"Hardcore"},
            {"id":"Covens","realm":"xbox","text":"Covens"}]}"#;
        assert_eq!(ids(&parse_trade_leagues(body, "poe2").unwrap()), ["Standard", "Hardcore"]);
    }

    #[test]
    fn character_leagues_add_ssf_skip_expired_and_duplicates() {
        let mut l = vec![
            League { id: "Standard".into(), current: false },
            League { id: "Hardcore".into(), current: false },
        ];
        merge_character_leagues(
            &mut l,
            [
                ("Solo Self-Found", false),
                ("Standard", false),
                ("SSF Old League", true),
                ("Hardcore SSF", false),
                ("", false),
            ],
        );
        assert_eq!(ids(&l), ["Standard", "Hardcore", "Solo Self-Found", "Hardcore SSF"]);
    }

    /// Contra a API real: `cargo test -p core leagues -- --ignored`.
    #[tokio::test]
    #[ignore]
    async fn live_lists_have_variants() {
        let client = reqwest::Client::new();
        let poe1 = fetch_leagues(&client, "poe1").await.unwrap();
        for v in ["Standard", "Hardcore", "Solo Self-Found", "Hardcore SSF"] {
            assert!(poe1.iter().any(|l| l.id == v), "PoE1 sem {v}: {:?}", ids(&poe1));
        }
        let poe2 = fetch_leagues(&client, "poe2").await.unwrap();
        assert!(poe2.iter().any(|l| l.id == "Standard"), "{:?}", ids(&poe2));
    }
}
