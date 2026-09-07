// Client da trade2 API — formato de query/response confirmado via curl real
// (2026-09-07, ver SPEC.md M3) e via reference/poe2-currency-overlay-src
// (create-item-filters.ts / pathofexile-trade.ts) pra saber como montar
// query.type / query.name.
//
// Sem auth: search/fetch confirmado 200 OK sem Cookie/Authorization nenhum
// (curl real 2026-09-08, ver SPEC.md). Login só entra mais tarde pro filtro
// "Weighted Sum" avançado (M7+), não pro price check básico.
use super::parser::ParsedItem;
use super::stats_db;
use serde::{Deserialize, Serialize};

// League PoE2 atual hardcoded — leagues rodam, isto precisa de virar
// configurável (fetch GET /api/trade2/data/leagues + picker) antes de release.
pub const DEFAULT_LEAGUE: &str = "Forbidden Rites";
pub const DEFAULT_GAME: &str = "poe2";

const USER_AGENT: &str = "ExilePanel/0.1 (contact: fabio.rod@outlook.pt)";
const MAX_LISTINGS: usize = 10;

// PoE1 e PoE2 têm hosts/paths de trade diferentes (trade vs trade2, e trade2
// mete "poe2" extra no path do search) mas o MESMO formato de query/response
// — só troca o endpoint. `game` vem de Settings (PriceCheckState::game),
// qualquer valor que não seja exatamente "poe1" cai pra PoE2 (default).
fn is_poe1(game: &str) -> bool {
    game == "poe1"
}

fn leagues_url(game: &str) -> &'static str {
    if is_poe1(game) {
        "https://www.pathofexile.com/api/trade/data/leagues"
    } else {
        "https://www.pathofexile.com/api/trade2/data/leagues"
    }
}

fn search_url(game: &str, league: &str) -> String {
    let league = urlencoding::encode(league);
    if is_poe1(game) {
        format!("https://www.pathofexile.com/api/trade/search/{league}")
    } else {
        format!("https://www.pathofexile.com/api/trade2/search/poe2/{league}")
    }
}

fn fetch_url(game: &str, ids: &str, query_id: &str) -> String {
    let base = if is_poe1(game) { "trade" } else { "trade2" };
    format!("https://www.pathofexile.com/api/{base}/fetch/{ids}?query={query_id}")
}

#[derive(Serialize)]
struct StatusFilter {
    option: &'static str,
}

// trade API não aceita "igual", só range (min/max) — os 3 modos que a UI
// oferece (checkbox + botões Min/Max, ver quick-check.js) mapeiam pra isto:
// "max" (valor do item = teto, itens iguais ou piores) -> só `max`; "min"
// (valor do item = piso, itens iguais ou melhores) -> só `min`; nenhum dos
// dois selecionado ("exact") -> min E max iguais, só esse valor exato.
#[derive(Serialize, Default)]
struct RangeValue {
    #[serde(skip_serializing_if = "Option::is_none")]
    min: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    max: Option<f64>,
}

fn range_for_mode(mode: &str, value: f64) -> RangeValue {
    match mode {
        "min" => RangeValue {
            min: Some(value),
            max: None,
        },
        "max" => RangeValue {
            min: None,
            max: Some(value),
        },
        _ => RangeValue {
            min: Some(value),
            max: Some(value),
        }, // "exact" / desconhecido
    }
}

#[derive(Serialize)]
struct StatFilter {
    id: String,
    value: RangeValue,
}

#[derive(Serialize)]
struct StatGroup {
    #[serde(rename = "type")]
    group_type: &'static str,
    filters: Vec<StatFilter>,
}

// Item level vive em `filters.type_filters.filters.ilvl` na trade2 API —
// categoria diferente de `stats` (confirmado contra
// reference/poe2-currency-overlay-src/renderer/item/query.js:280-283).
#[derive(Serialize)]
struct TypeFilterFields {
    #[serde(skip_serializing_if = "Option::is_none")]
    ilvl: Option<RangeValue>,
}

#[derive(Serialize)]
struct TypeFilters {
    filters: TypeFilterFields,
}

// Armour/Evasion Rating/Energy Shield são propriedades de defesa, não
// "explicit" stats — vivem em `filters.equipment_filters` na trade2 API, não
// em `stats` (ver stats_db::PROPERTY_PREFIX pra como o parser marca essas
// linhas com id "property.ar"/"property.ev"/"property.es").
#[derive(Serialize, Default)]
struct EquipmentFilterFields {
    #[serde(skip_serializing_if = "Option::is_none")]
    ar: Option<RangeValue>,
    #[serde(skip_serializing_if = "Option::is_none")]
    ev: Option<RangeValue>,
    #[serde(skip_serializing_if = "Option::is_none")]
    es: Option<RangeValue>,
}

#[derive(Serialize)]
struct EquipmentFilters {
    filters: EquipmentFilterFields,
}

#[derive(Serialize, Default)]
struct QueryFilters {
    #[serde(skip_serializing_if = "Option::is_none")]
    type_filters: Option<TypeFilters>,
    #[serde(skip_serializing_if = "Option::is_none")]
    equipment_filters: Option<EquipmentFilters>,
}

#[derive(Serialize)]
struct SearchQuery<'a> {
    status: StatusFilter,
    stats: Vec<StatGroup>,
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    item_type: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    filters: Option<QueryFilters>,
}

// Input do comando Tauri `search_by_stats` — vem direto do frontend
// (checkboxes marcados na quick-check window), já com id/value resolvidos
// pelo parser (stats_db) quando o item foi mostrado.
#[derive(Debug, Clone, Deserialize)]
pub struct StatFilterInput {
    pub id: String,
    pub value: f64,
    // "min" | "max" | "exact" — ver range_for_mode acima.
    pub mode: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct IlvlFilterInput {
    pub value: u32,
    pub mode: String,
}

#[derive(Serialize)]
struct SortBy {
    price: &'static str,
}

#[derive(Serialize)]
struct SearchBody<'a> {
    query: SearchQuery<'a>,
    sort: SortBy,
}

#[derive(Deserialize)]
struct SearchResponse {
    id: String,
    result: Vec<String>,
}

#[derive(Deserialize)]
struct FetchResponse {
    result: Vec<FetchResultItem>,
}

#[derive(Deserialize)]
struct FetchResultItem {
    listing: FetchListing,
    item: FetchItem,
}

#[derive(Deserialize)]
struct FetchListing {
    price: Option<FetchPrice>,
    account: FetchAccount,
    indexed: String,
}

#[derive(Deserialize)]
struct FetchPrice {
    amount: f64,
    currency: String,
}

#[derive(Deserialize)]
struct FetchAccount {
    name: String,
}

#[derive(Deserialize)]
struct FetchItem {
    name: String,
    #[serde(rename = "typeLine")]
    type_line: String,
    ilvl: Option<u32>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PriceListing {
    pub amount: f64,
    pub currency: String,
    pub seller: String,
    pub item_name: String,
    pub item_type_line: String,
    pub ilvl: Option<u32>,
    // ISO 8601 (ex.: "2026-09-05T14:30:00Z") — formata "há X dias" no frontend,
    // evita meter chrono só pra isto.
    pub listed_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LeagueInfo {
    pub id: String,
    pub text: String,
}

#[derive(Deserialize)]
struct LeaguesResponse {
    result: Vec<LeagueInfo>,
}

pub async fn list_leagues(client: &reqwest::Client, game: &str) -> Result<Vec<LeagueInfo>, String> {
    let resp = client
        .get(leagues_url(game))
        .header("User-Agent", USER_AGENT)
        .send()
        .await
        .map_err(|e| format!("leagues request failed: {e}"))?;

    if !resp.status().is_success() {
        return Err(format!(
            "leagues request failed with status {}",
            resp.status()
        ));
    }

    let parsed: LeaguesResponse = resp
        .json()
        .await
        .map_err(|e| format!("leagues response parse failed: {e}"))?;

    Ok(parsed.result)
}

pub async fn search_item_price(
    client: &reqwest::Client,
    league: &str,
    game: &str,
    parsed: &ParsedItem,
) -> Result<Vec<PriceListing>, String> {
    let item_type = parsed
        .base_type
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or(&parsed.name);
    search(client, league, game, Some(item_type), &[], None).await
}

// Refino via checkboxes de stat + item level na quick-check window — mesmo
// item_type de antes, mas com filtros reais em vez do array vazio (ver
// stats_db.rs pra como texto-do-mod vira `StatFilterInput`).
pub async fn search_item_price_with_stats(
    client: &reqwest::Client,
    league: &str,
    game: &str,
    item_type: Option<&str>,
    stats: &[StatFilterInput],
    ilvl: Option<&IlvlFilterInput>,
) -> Result<Vec<PriceListing>, String> {
    search(client, league, game, item_type, stats, ilvl).await
}

async fn search(
    client: &reqwest::Client,
    league: &str,
    game: &str,
    item_type: Option<&str>,
    stats: &[StatFilterInput],
    ilvl: Option<&IlvlFilterInput>,
) -> Result<Vec<PriceListing>, String> {
    // Armour/Evasion Rating/Energy Shield (id "property.*", ver
    // stats_db::PROPERTY_PREFIX) não são stats explicit — separam pra
    // equipment_filters, resto vai pro array `stats` normal.
    let mut filters = Vec::new();
    let mut equipment = EquipmentFilterFields::default();
    for s in stats {
        let range = range_for_mode(&s.mode, s.value);
        match s.id.strip_prefix(stats_db::PROPERTY_PREFIX) {
            Some("ar") => equipment.ar = Some(range),
            Some("ev") => equipment.ev = Some(range),
            Some("es") => equipment.es = Some(range),
            _ => filters.push(StatFilter {
                id: s.id.clone(),
                value: range,
            }),
        }
    }
    let has_equipment = equipment.ar.is_some() || equipment.ev.is_some() || equipment.es.is_some();

    let type_filters = ilvl.map(|i| TypeFilters {
        filters: TypeFilterFields {
            ilvl: Some(range_for_mode(&i.mode, i.value as f64)),
        },
    });

    let query_filters = if type_filters.is_some() || has_equipment {
        Some(QueryFilters {
            type_filters,
            equipment_filters: has_equipment.then_some(EquipmentFilters { filters: equipment }),
        })
    } else {
        None
    };

    let body = SearchBody {
        query: SearchQuery {
            // "online" = só sellers online agora, pool minúsculo (confirmado:
            // 2 results caros vs 211 baratos do site pro mesmo item/stat).
            // "securable" = default real da trade2 API, Instant Buyout
            // (ver reference/.../ee2/.../create-item-filters.ts:53).
            status: StatusFilter {
                option: "securable",
            },
            stats: vec![StatGroup {
                group_type: "and",
                filters,
            }],
            item_type,
            name: None,
            filters: query_filters,
        },
        sort: SortBy { price: "asc" },
    };

    let search_resp = client
        .post(search_url(game, league))
        .header("User-Agent", USER_AGENT)
        .json(&body)
        .send()
        .await
        .map_err(|e| format!("trade search request failed: {e}"))?;

    if !search_resp.status().is_success() {
        let status = search_resp.status();
        let error_body = search_resp.text().await.unwrap_or_default();
        return Err(format!("trade search failed ({status}): {error_body}"));
    }

    let search: SearchResponse = search_resp
        .json()
        .await
        .map_err(|e| format!("trade search response parse failed: {e}"))?;

    if search.result.is_empty() {
        return Ok(vec![]);
    }

    let ids: Vec<&str> = search
        .result
        .iter()
        .take(MAX_LISTINGS)
        .map(|s| s.as_str())
        .collect();

    let fetch_resp = client
        .get(fetch_url(game, &ids.join(","), &search.id))
        .header("User-Agent", USER_AGENT)
        .send()
        .await
        .map_err(|e| format!("trade fetch request failed: {e}"))?;

    if !fetch_resp.status().is_success() {
        let status = fetch_resp.status();
        let error_body = fetch_resp.text().await.unwrap_or_default();
        return Err(format!("trade fetch failed ({status}): {error_body}"));
    }

    let fetched: FetchResponse = fetch_resp
        .json()
        .await
        .map_err(|e| format!("trade fetch response parse failed: {e}"))?;

    let listings = fetched
        .result
        .into_iter()
        .filter_map(|r| {
            let price = r.listing.price?;
            Some(PriceListing {
                amount: price.amount,
                currency: price.currency,
                seller: r.listing.account.name,
                item_name: r.item.name,
                item_type_line: r.item.type_line,
                ilvl: r.item.ilvl,
                listed_at: r.listing.indexed,
            })
        })
        .collect();

    Ok(listings)
}
