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
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "ser_num_opt")]
    min: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "ser_num_opt")]
    max: Option<f64>,
}

// A trade API rejeita floats em campos inteiros ("Socket min must be an integer",
// gem_level, ilvl…). Serializa um número redondo como inteiro (1.0 → 1); mantém
// decimais quando existem (crit 0.68). Só é chamado quando Some (skip em None).
fn ser_num_opt<S: serde::Serializer>(v: &Option<f64>, s: S) -> Result<S::Ok, S::Error> {
    match v {
        Some(n) if n.fract() == 0.0 => s.serialize_i64(*n as i64),
        Some(n) => s.serialize_f64(*n),
        None => s.serialize_none(),
    }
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
    // Categoria do item (ex. "weapon.wand", "accessory.amulet") — mantém a
    // pesquisa no mesmo tipo de item mesmo sem o `type` base exato.
    #[serde(skip_serializing_if = "Option::is_none")]
    category: Option<CategoryFilter>,
}

#[derive(Serialize)]
struct CategoryFilter {
    option: String,
}

#[derive(Serialize)]
struct TypeFilters {
    filters: TypeFilterFields,
}

/// Mapeia a classe de item do clipboard (ex. "Wands", "Body Armours",
/// "Amulets") para a opção de categoria da trade API do jogo. `None` se
/// desconhecida (não filtra por categoria, em vez de arriscar um 400). Opções
/// confirmadas contra `/api/trade{,2}/data/filters`.
pub fn category_for_class(game: &str, item_class: &str) -> Option<&'static str> {
    let c = item_class.trim().to_lowercase();
    let has = |w: &str| c.contains(w);
    // Viscera (PoE1, Wickerman): categoria própria "viscera" (164 bases). O
    // `type` é o nome da parte ("Goatman's Horn").
    if has("viscera") {
        return Some("viscera");
    }
    // Acessórios + jóias + frascos (iguais nos 2 jogos).
    let common = if has("amulet") {
        Some("accessory.amulet")
    } else if has("ring") {
        Some("accessory.ring")
    } else if has("belt") {
        Some("accessory.belt")
    } else if has("quiver") {
        Some("armour.quiver")
    } else if has("jewel") {
        Some("jewel")
    } else if has("life flask") {
        Some("flask.life")
    } else if has("mana flask") {
        Some("flask.mana")
    } else if has("charm") {
        Some("flask.charm")
    } else if has("shield") {
        Some("armour.shield")
    } else if has("helmet") || has("helm") {
        Some("armour.helmet")
    } else if has("glove") {
        Some("armour.gloves")
    } else if has("boot") {
        Some("armour.boots")
    } else if has("body arm") {
        Some("armour.chest")
    } else {
        None
    };
    if common.is_some() {
        return common;
    }
    // Armas (nomes de classe diferem um pouco entre jogos).
    let two = has("two hand") || has("two-hand") || has("twohand");
    if has("wand") {
        Some("weapon.wand")
    } else if has("sceptre") {
        Some("weapon.sceptre")
    } else if has("quarterstaff") {
        Some("weapon.warstaff")
    } else if has("warstaff") {
        Some("weapon.warstaff")
    } else if has("staff") || has("staves") {
        Some("weapon.staff")
    } else if has("bow") {
        Some("weapon.bow")
    } else if has("crossbow") {
        Some("weapon.crossbow")
    } else if has("claw") {
        Some("weapon.claw")
    } else if has("dagger") {
        Some("weapon.dagger")
    } else if has("spear") {
        Some("weapon.spear")
    } else if has("flail") {
        Some("weapon.flail")
    } else if has("sword") {
        Some(if two { "weapon.twosword" } else { "weapon.onesword" })
    } else if has("axe") {
        Some(if two { "weapon.twoaxe" } else { "weapon.oneaxe" })
    } else if has("mace") {
        Some(if two { "weapon.twomace" } else { "weapon.onemace" })
    } else if game == "poe2" && (has("focus") || has("foci")) {
        Some("armour.focus")
    } else if game == "poe2" && has("buckler") {
        Some("armour.buckler")
    } else {
        None
    }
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

// Sockets/links vivem em `filters.socket_filters.filters.{sockets,links}` na
// trade API (categoria própria, confirmado contra o site oficial). Cada um é um
// range min/max como os outros filtros. Items cujo valor depende dos sockets/
// links (ex. um 6-link) não dão preço real sem isto — pedido do user.
#[derive(Serialize, Default)]
struct SocketFilterFields {
    #[serde(skip_serializing_if = "Option::is_none")]
    sockets: Option<RangeValue>,
    #[serde(skip_serializing_if = "Option::is_none")]
    links: Option<RangeValue>,
}

#[derive(Serialize)]
struct SocketFilters {
    filters: SocketFilterFields,
}

// Gems vivem em `filters.misc_filters`: nível/qualidade da gem + corrupção.
// Confirmado contra a UI do site (gem_level/quality são RangeValue, corrupted é
// uma opção true/false). `type` = NOME da gem (ex. "Barrage"), sem stats.
#[derive(Serialize, Default)]
struct MiscFilterFields {
    #[serde(skip_serializing_if = "Option::is_none")]
    gem_level: Option<RangeValue>,
    #[serde(skip_serializing_if = "Option::is_none")]
    quality: Option<RangeValue>,
    #[serde(skip_serializing_if = "Option::is_none")]
    corrupted: Option<OptionValue>,
    #[serde(skip_serializing_if = "Option::is_none")]
    gem_imbued: Option<OptionValue>,
}

#[derive(Serialize)]
struct MiscFilters {
    filters: MiscFilterFields,
}

// Filtro "opção" (true/false) da trade API, ex. `corrupted`.
#[derive(Serialize)]
struct OptionValue {
    option: &'static str,
}

// Weapon Filters do jogo: Damage, Attacks per Second, Critical Chance, Physical
// DPS, Elemental DPS, Damage per Second — `filters.weapon_filters.filters.{…}`,
// cada um RangeValue. Confirmado live (poe1 Covens, 200). Essenciais p/ avaliar
// uma arma (não dá p/ pesquisar por DPS/crit/aps só pelos mods).
#[derive(Serialize, Default)]
struct WeaponFilterFields {
    #[serde(skip_serializing_if = "Option::is_none")]
    damage: Option<RangeValue>,
    #[serde(skip_serializing_if = "Option::is_none")]
    aps: Option<RangeValue>,
    #[serde(skip_serializing_if = "Option::is_none")]
    crit: Option<RangeValue>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pdps: Option<RangeValue>,
    #[serde(skip_serializing_if = "Option::is_none")]
    edps: Option<RangeValue>,
    #[serde(skip_serializing_if = "Option::is_none")]
    dps: Option<RangeValue>,
}

#[derive(Serialize)]
struct WeaponFilters {
    filters: WeaponFilterFields,
}

/// Input p/ os Weapon Filters (cada campo = (min, max) opcional). `None` = não
/// filtra por esse campo.
#[derive(Debug, Clone, Default)]
pub struct WeaponFilterInput {
    pub damage: Option<(Option<f64>, Option<f64>)>,
    pub aps: Option<(Option<f64>, Option<f64>)>,
    pub crit: Option<(Option<f64>, Option<f64>)>,
    pub pdps: Option<(Option<f64>, Option<f64>)>,
    pub edps: Option<(Option<f64>, Option<f64>)>,
    pub dps: Option<(Option<f64>, Option<f64>)>,
}

#[derive(Serialize, Default)]
struct QueryFilters {
    #[serde(skip_serializing_if = "Option::is_none")]
    type_filters: Option<TypeFilters>,
    // Defesas (ar/ev/es): PoE2/trade2 usa `equipment_filters`, PoE1 usa
    // `armour_filters` (grupo `equipment_filters` não existe em PoE1 → 400
    // "Unknown filter group"). Só um dos dois é preenchido, conforme o jogo.
    #[serde(skip_serializing_if = "Option::is_none")]
    equipment_filters: Option<EquipmentFilters>,
    #[serde(skip_serializing_if = "Option::is_none")]
    armour_filters: Option<EquipmentFilters>,
    #[serde(skip_serializing_if = "Option::is_none")]
    socket_filters: Option<SocketFilters>,
    #[serde(skip_serializing_if = "Option::is_none")]
    misc_filters: Option<MiscFilters>,
    #[serde(skip_serializing_if = "Option::is_none")]
    weapon_filters: Option<WeaponFilters>,
}

// Input p/ pesquisar uma gem: nível/qualidade (min) + corrupção (sim/não/qq).
// `corrupted = None` não filtra por corrupção.
#[derive(Debug, Clone, Deserialize, Default)]
pub struct GemFilterInput {
    pub gem_level: Option<u32>,
    pub quality: Option<f64>,
    pub corrupted: Option<bool>,
    pub imbued: Option<bool>,
}

// Input do frontend p/ filtrar por nº de sockets / nº de links (quick-check).
// `mode` = "min"|"max"|"exact" como os outros. None = não filtra por isso.
#[derive(Debug, Clone, Deserialize, Default)]
pub struct SocketFilterInput {
    pub sockets: Option<u32>,
    pub links: Option<u32>,
    #[serde(default = "default_socket_mode")]
    pub mode: String,
}

fn default_socket_mode() -> String {
    "min".into()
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

// Filtro de stat já com min/max EXPLÍCITOS (em vez de valor+modo). Usado pela UI
// nativa (app-gpui), onde cada mod pode ser pesquisado por um range do TIER
// (min = fundo do tier, max = topo) em vez de só o valor exato do roll.
#[derive(Debug, Clone)]
pub struct StatRangeInput {
    pub id: String,
    pub min: Option<f64>,
    pub max: Option<f64>,
}

impl StatFilterInput {
    fn into_range(&self) -> StatRangeInput {
        let r = range_for_mode(&self.mode, self.value);
        StatRangeInput {
            id: self.id.clone(),
            min: r.min,
            max: r.max,
        }
    }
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

// `result` fica como `Value` solto: a forma dos items da GGG (mods, properties,
// extended, price…) varia muito; deserializar para structs fixas REBENTA a
// resposta TODA se UM item fugir à forma. Extrai-se cada listing à mão em
// `listing_from_value` (tolerante: item esquisito é saltado, não mata o resto).
#[derive(Deserialize)]
struct FetchResponse {
    #[serde(default)]
    result: Vec<serde_json::Value>,
}

/// Extrai um `PriceListing` de um item cru da resposta de fetch. `None` quando
/// falta o essencial (sem preço) — esse item é saltado, os outros seguem.
fn listing_from_value(r: &serde_json::Value) -> Option<PriceListing> {
    let listing = &r["listing"];
    let price = &listing["price"];
    let amount = price["amount"].as_f64()?;
    let currency = price["currency"].as_str()?.to_string();
    let seller = listing["account"]["name"].as_str().unwrap_or("?").to_string();
    let listed_at = listing["indexed"].as_str().unwrap_or("").to_string();

    let item = &r["item"];
    let item_name = item["name"].as_str().unwrap_or("").to_string();
    let item_type_line = item["typeLine"]
        .as_str()
        .or_else(|| item["baseType"].as_str())
        .unwrap_or("")
        .to_string();
    let ilvl = item["ilvl"].as_u64().map(|v| v as u32);

    // Os mods do fetch vêm como OBJETOS `{description, hash, mods}` (não strings
    // simples como no clipboard) — daí o crash antigo com `Vec<String>`. Lê de
    // string OU do campo `description`.
    let mod_list = |k: &str| -> Vec<String> {
        item[k]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|v| {
                        v.as_str()
                            .or_else(|| v["description"].as_str())
                            .map(str::to_string)
                    })
                    .collect()
            })
            .unwrap_or_default()
    };
    let explicit_mods = mod_list("explicitMods");
    let implicit_mods = mod_list("implicitMods");

    // properties[].values[0][0] = valor exibido (ex. "178", "39-72", "+20%").
    let properties = item["properties"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|p| {
                    let name = p["name"].as_str()?.to_string();
                    let v = &p["values"][0][0];
                    let val = v
                        .as_str()
                        .map(str::to_string)
                        .or_else(|| v.as_f64().map(|n| n.to_string()))?;
                    Some((name, val))
                })
                .collect()
        })
        .unwrap_or_default();

    Some(PriceListing {
        amount,
        currency,
        seller,
        item_name,
        item_type_line,
        ilvl,
        listed_at,
        explicit_mods,
        implicit_mods,
        properties,
    })
}

/// Resultado duma pesquisa: as listagens + o URL da MESMA pesquisa no site
/// oficial (pathofexile.com/trade) — p/ o botão "Abrir no site" (estilo
/// Sidekick), útil para ver/depurar porque uma pesquisa devolve pouco/nada.
#[derive(Debug, Clone, Serialize, Default)]
pub struct TradeSearch {
    pub listings: Vec<PriceListing>,
    pub web_url: Option<String>,
}

/// URL da pesquisa no site oficial a partir do id devolvido pelo POST.
/// poe1: `/trade/search/{league}/{id}` · poe2: `/trade2/search/poe2/{league}/{id}`.
pub fn trade_web_url(game: &str, league: &str, id: &str) -> String {
    let league = urlencoding::encode(league);
    if game == "poe1" {
        format!("https://www.pathofexile.com/trade/search/{league}/{id}")
    } else {
        format!("https://www.pathofexile.com/trade2/search/poe2/{league}/{id}")
    }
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
    // Mods + propriedades do item do seller, pra tooltip ao passar o rato no preço.
    pub explicit_mods: Vec<String>,
    pub implicit_mods: Vec<String>,
    // (nome da propriedade, primeiro valor exibido) — ex. ("Armour", "178").
    pub properties: Vec<(String, String)>,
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
    search(client, league, game, Some(item_type), &[], None, None, None, None, None, false)
        .await
        .map(|t| t.listings)
}

/// Pesquisa de gem: `type` = nome da gem + misc_filters (nível/qualidade/
/// corrupção). Sem stats (as linhas de gem não são stats de trade).
pub async fn search_gem_price(
    client: &reqwest::Client,
    league: &str,
    game: &str,
    gem_name: &str,
    gem: &GemFilterInput,
) -> Result<TradeSearch, String> {
    search(client, league, game, Some(gem_name), &[], None, None, Some(gem), None, None, false).await
}

/// Pesquisa por `type`, cortando palavras iniciais até achar uma base válida —
/// p/ items cujo NOME traz um prefixo de tier que não faz parte do `type` do
/// trade (ex. Viscera "Lesser Spider Queen's Head" → `type` = "Spider Queen's
/// Head"; "Lesser" é tier, não base). Confirmado contra /api/trade/data/items.
pub async fn search_by_type_fuzzy(
    client: &reqwest::Client,
    league: &str,
    game: &str,
    full_name: &str,
) -> Result<TradeSearch, String> {
    let mut t = full_name.trim().to_string();
    loop {
        match search(client, league, game, Some(&t), &[], None, None, None, None, None, false).await {
            Ok(v) => return Ok(v),
            Err(e) if e.contains("Unknown item base type") || e.contains("Unknown item name") => {
                // Tira a 1ª palavra (prefixo de tier) e tenta de novo.
                match t.split_once(' ') {
                    Some((_, rest)) if !rest.trim().is_empty() => t = rest.trim().to_string(),
                    _ => return Err(e),
                }
            }
            Err(e) => return Err(e),
        }
    }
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
    sockets: Option<&SocketFilterInput>,
) -> Result<Vec<PriceListing>, String> {
    let ranges: Vec<StatRangeInput> = stats.iter().map(|s| s.into_range()).collect();
    search(client, league, game, item_type, &ranges, ilvl, sockets, None, None, None, false)
        .await
        .map(|t| t.listings)
}

/// Pesquisa com stats já em min/max explícito (UI nativa) + gem/sockets/weapon.
#[allow(clippy::too_many_arguments)]
pub async fn search_item_price_with_ranges(
    client: &reqwest::Client,
    league: &str,
    game: &str,
    item_type: Option<&str>,
    stats: &[StatRangeInput],
    ilvl: Option<&IlvlFilterInput>,
    sockets: Option<&SocketFilterInput>,
    gem: Option<&GemFilterInput>,
    weapon: Option<&WeaponFilterInput>,
    category: Option<&str>,
    // true = pesquisa `item_type` como NOME (não como base `type`) — p/ bases
    // geradas que não são um `type` válido mas são pesquisáveis por nome (ex.
    // Viscera "Goatman's Horn"), mantendo os filtros de stat.
    name_search: bool,
) -> Result<TradeSearch, String> {
    search(
        client, league, game, item_type, stats, ilvl, sockets, gem, weapon, category, name_search,
    )
    .await
}

// A liga e o jogo vêm das Settings e podem estar trocados: ex. game="poe2" mas
// a liga é "Covens", que só existe no PoE1. Nesse caso o POST vai para o
// endpoint do jogo errado (trade2/poe2/<liga>) e a trade API devolve um 400
// OPACO `{"error":{"code":2,"message":"Invalid query"}}` — sem dizer que o
// problema é a liga. Detetamos exatamente esse erro, descobrimos a que jogo a
// liga pertence (consultando as duas listas de ligas) e repetimos no endpoint
// certo, em vez de rebentar com uma mensagem inútil.
#[allow(clippy::too_many_arguments)]
async fn search(
    client: &reqwest::Client,
    league: &str,
    game: &str,
    item_type: Option<&str>,
    stats: &[StatRangeInput],
    ilvl: Option<&IlvlFilterInput>,
    sockets: Option<&SocketFilterInput>,
    gem: Option<&GemFilterInput>,
    weapon: Option<&WeaponFilterInput>,
    category: Option<&str>,
    name_search: bool,
) -> Result<TradeSearch, String> {
    match search_with_stat_fallback(
        client, league, game, item_type, stats, ilvl, sockets, gem, weapon, category, name_search,
    )
    .await
    {
        Ok(v) => Ok(v),
        // Só o 400 genérico "Invalid query" (liga↔jogo trocados). NÃO apanha
        // "Unknown filter group: ..." nem outros code 2, que têm mensagem
        // própria e precisam de outra correção.
        Err(e) if is_invalid_query_error(&e) => {
            match detect_game_for_league(client, league).await {
                Some(correct) if correct != game => search_with_stat_fallback(
                    client, league, correct, item_type, stats, ilvl, sockets, gem, weapon,
                    category, name_search,
                )
                .await
                .map_err(|e2| {
                    format!(
                        "league '{league}' doesn't belong to game '{game}'; retried in '{correct}': {e2}"
                    )
                }),
                _ => Err(e),
            }
        }
        Err(e) => Err(e),
    }
}

// `true` só para o 400 opaco "Invalid query". A API usa code 2 também para
// "Unknown filter group: <x>" (mensagem distinta) — essa NÃO conta, porque a
// correção aí é outra (nome de grupo), não a troca de jogo.
fn is_invalid_query_error(e: &str) -> bool {
    e.contains("Invalid query") && !e.contains("Unknown filter group")
}

// Descobre a que jogo (poe1/poe2) pertence a liga, consultando as duas listas de
// ligas. `None` se nenhuma lista responder ou a liga não aparecer em nenhuma.
async fn detect_game_for_league(client: &reqwest::Client, league: &str) -> Option<&'static str> {
    for game in ["poe2", "poe1"] {
        if let Ok(leagues) = list_leagues(client, game).await {
            if leagues.iter().any(|l| l.id.eq_ignore_ascii_case(league)) {
                return Some(game);
            }
        }
    }
    None
}

// Pesquisa com fallback: se a query COM stats falhar (ex. flasks/gems cujos
// mods não são stats de trade válidos → 400 da API), repesquisa só por tipo.
#[allow(clippy::too_many_arguments)]
async fn search_with_stat_fallback(
    client: &reqwest::Client,
    league: &str,
    game: &str,
    item_type: Option<&str>,
    stats: &[StatRangeInput],
    ilvl: Option<&IlvlFilterInput>,
    sockets: Option<&SocketFilterInput>,
    gem: Option<&GemFilterInput>,
    weapon: Option<&WeaponFilterInput>,
    category: Option<&str>,
    name_search: bool,
) -> Result<TradeSearch, String> {
    match search_once(
        client, league, game, item_type, stats, ilvl, sockets, gem, weapon, category, name_search,
    )
    .await
    {
        Ok(v) => Ok(v),
        Err(e) if !stats.is_empty() => {
            // Tenta de novo sem os filtros de stat (só tipo + ilvl + sockets + weapon).
            search_once(
                client, league, game, item_type, &[], ilvl, sockets, gem, weapon, category,
                name_search,
            )
            .await
            .map_err(|e2| format!("{e} | retry without stats: {e2}"))
        }
        Err(e) => Err(e),
    }
}

// Monta o corpo da query (sem rede) a partir dos filtros resolvidos. Separado de
// `search_once` para ser testável: um teste serializa o resultado e verifica que
// o JSON não leva campos inválidos (grupos vazios, grupo errado p/ o jogo, etc).
#[allow(clippy::too_many_arguments)]
fn build_search_body<'a>(
    game: &str,
    item_type: Option<&'a str>,
    stats: &[StatRangeInput],
    ilvl: Option<&IlvlFilterInput>,
    sockets: Option<&SocketFilterInput>,
    gem: Option<&GemFilterInput>,
    weapon: Option<&WeaponFilterInput>,
    category: Option<&str>,
    name_search: bool,
) -> SearchBody<'a> {
    // Armour/Evasion Rating/Energy Shield (id "property.*", ver
    // stats_db::PROPERTY_PREFIX) não são stats explicit — separam pra
    // equipment_filters, resto vai pro array `stats` normal.
    let mut filters = Vec::new();
    let mut equipment = EquipmentFilterFields::default();
    for s in stats {
        let range = RangeValue {
            min: s.min,
            max: s.max,
        };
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

    let type_filters = (ilvl.is_some() || category.is_some()).then(|| TypeFilters {
        filters: TypeFilterFields {
            ilvl: ilvl.map(|i| range_for_mode(&i.mode, i.value as f64)),
            category: category.map(|c| CategoryFilter { option: c.to_string() }),
        },
    });

    // Sockets/links — só monta o filtro se o user pediu pelo menos um.
    let socket_filters = sockets.and_then(|s| {
        let sk = s.sockets.map(|v| range_for_mode(&s.mode, v as f64));
        let lk = s.links.map(|v| range_for_mode(&s.mode, v as f64));
        (sk.is_some() || lk.is_some()).then(|| SocketFilters {
            filters: SocketFilterFields { sockets: sk, links: lk },
        })
    });

    let equipment_filters = has_equipment.then_some(EquipmentFilters { filters: equipment });
    // PoE1 → armour_filters, PoE2 → equipment_filters (nomes de grupo diferentes).
    let (equipment_filters, armour_filters) = if game == "poe1" {
        (None, equipment_filters)
    } else {
        (equipment_filters, None)
    };

    // Gem: misc_filters (nível/qualidade min + corrupção sim/não).
    let misc_filters = gem.and_then(|g| {
        let gem_level = g.gem_level.map(|v| range_for_mode("min", v as f64));
        let quality = g.quality.filter(|q| *q > 0.0).map(|q| range_for_mode("min", q));
        let corrupted = g.corrupted.map(|c| OptionValue {
            option: if c { "true" } else { "false" },
        });
        let gem_imbued = g.imbued.map(|c| OptionValue {
            option: if c { "true" } else { "false" },
        });
        (gem_level.is_some() || quality.is_some() || corrupted.is_some() || gem_imbued.is_some())
            .then(|| MiscFilters {
                filters: MiscFilterFields {
                    gem_level,
                    quality,
                    corrupted,
                    gem_imbued,
                },
            })
    });

    // Weapon Filters (Damage/APS/Crit/pDPS/eDPS/DPS) — cada campo min/max.
    let weapon_filters = weapon.and_then(|w| {
        let f = |r: Option<(Option<f64>, Option<f64>)>| r.map(|(min, max)| RangeValue { min, max });
        let ff = WeaponFilterFields {
            damage: f(w.damage),
            aps: f(w.aps),
            crit: f(w.crit),
            pdps: f(w.pdps),
            edps: f(w.edps),
            dps: f(w.dps),
        };
        let any = ff.damage.is_some()
            || ff.aps.is_some()
            || ff.crit.is_some()
            || ff.pdps.is_some()
            || ff.edps.is_some()
            || ff.dps.is_some();
        any.then_some(WeaponFilters { filters: ff })
    });

    let query_filters = if type_filters.is_some()
        || equipment_filters.is_some()
        || armour_filters.is_some()
        || socket_filters.is_some()
        || misc_filters.is_some()
        || weapon_filters.is_some()
    {
        Some(QueryFilters {
            type_filters,
            equipment_filters,
            armour_filters,
            socket_filters,
            misc_filters,
            weapon_filters,
        })
    } else {
        None
    };

    // Items cuja base não é um `type` válido (ex. Viscera) → pesquisa por `name`.
    let (query_type, query_name) = if name_search {
        (None, item_type)
    } else {
        (item_type, None)
    };

    SearchBody {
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
            item_type: query_type,
            name: query_name,
            filters: query_filters,
        },
        sort: SortBy { price: "asc" },
    }
}

#[allow(clippy::too_many_arguments)]
async fn search_once(
    client: &reqwest::Client,
    league: &str,
    game: &str,
    item_type: Option<&str>,
    stats: &[StatRangeInput],
    ilvl: Option<&IlvlFilterInput>,
    sockets: Option<&SocketFilterInput>,
    gem: Option<&GemFilterInput>,
    weapon: Option<&WeaponFilterInput>,
    category: Option<&str>,
    name_search: bool,
) -> Result<TradeSearch, String> {
    let body = build_search_body(
        game, item_type, stats, ilvl, sockets, gem, weapon, category, name_search,
    );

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

    let web_url = Some(trade_web_url(game, league, &search.id));

    if search.result.is_empty() {
        return Ok(TradeSearch { listings: vec![], web_url });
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

    // Lê o corpo como texto primeiro → se não for JSON (ex. HTML de rate-limit
    // devolvido com 200), o erro leva um snippet em vez do opaco "error decoding
    // response body" do reqwest.
    let body = fetch_resp
        .text()
        .await
        .map_err(|e| format!("trade fetch body read failed: {e}"))?;
    let fetched: FetchResponse = serde_json::from_str(&body).map_err(|e| {
        let snippet: String = body.chars().take(300).collect();
        format!("trade fetch response parse failed: {e} | body: {snippet}")
    })?;

    let listings = fetched.result.iter().filter_map(listing_from_value).collect();
    Ok(TradeSearch { listings, web_url })
}

#[cfg(test)]
mod tests {
    use super::*;

    // Reproduz o caso do bug: umas botas RARE (Serpentscale Boots) com defesas
    // Armour/Evasion + vários mods, todos em modo "min".
    fn boots_stats() -> Vec<StatRangeInput> {
        vec![
            // Defesas → property.* (viram equipment_filters/armour_filters).
            StatRangeInput { id: format!("{}ar", stats_db::PROPERTY_PREFIX), min: Some(139.0), max: None },
            StatRangeInput { id: format!("{}ev", stats_db::PROPERTY_PREFIX), min: Some(139.0), max: None },
            // Mods explicit (ids reais da trade data/stats PoE1).
            StatRangeInput { id: "explicit.stat_3299347043".into(), min: Some(86.0), max: None }, // +# to maximum Life
            StatRangeInput { id: "explicit.stat_1062208444".into(), min: Some(58.0), max: None }, // #% increased Armour and Evasion
            StatRangeInput { id: "explicit.stat_2250533757".into(), min: Some(20.0), max: None }, // #% increased Movement Speed
            StatRangeInput { id: "explicit.stat_4220027924".into(), min: Some(34.0), max: None }, // +#% to Cold Resistance
            StatRangeInput { id: "explicit.stat_1671376347".into(), min: Some(18.0), max: None }, // +#% to Lightning Resistance
            StatRangeInput { id: "explicit.stat_4080418644".into(), min: Some(15.0), max: None }, // +# to Strength
        ]
    }

    // O corpo da query NÃO pode levar o campo que fazia a API devolver 400:
    //  - PoE1 usa `armour_filters` (grupo `equipment_filters` não existe em PoE1).
    //  - sem grupos de filtro vazios `"filters":{}`.
    //  - stats bem formados (RangeValue com `min`, sem serializar `null`).
    #[test]
    fn poe1_boots_query_is_well_formed() {
        let stats = boots_stats();
        let body = build_search_body("poe1", Some("Serpentscale Boots"), &stats, None, None, None, None, None, false);
        let json = serde_json::to_string(&body).unwrap();

        // PoE1 → armour_filters, nunca equipment_filters.
        assert!(json.contains("\"armour_filters\""), "esperava armour_filters: {json}");
        assert!(!json.contains("\"equipment_filters\""), "PoE1 não pode ter equipment_filters: {json}");
        // Defesas lá dentro.
        assert!(json.contains("\"ar\":{\"min\":139}"), "{json}");
        assert!(json.contains("\"ev\":{\"min\":139}"), "{json}");
        // type correto.
        assert!(json.contains("\"type\":\"Serpentscale Boots\""), "{json}");
        // Stat explicit com min inteiro (sem floats "86.0" nem null).
        assert!(json.contains("\"id\":\"explicit.stat_3299347043\""), "{json}");
        assert!(json.contains("\"min\":86"), "{json}");
        assert!(!json.contains("86.0"), "min deve serializar como inteiro: {json}");
        // Nunca um grupo de filtro vazio.
        assert!(!json.contains("\"filters\":{}"), "grupo de filtro vazio: {json}");
        // Nenhum null em min/max (skip_serializing_if).
        assert!(!json.contains("null"), "RangeValue não deve serializar null: {json}");
    }

    // O mesmo item em PoE2 usa o grupo `equipment_filters` (defesas e armas
    // vivem todas aí em PoE2), não `armour_filters`.
    #[test]
    fn poe2_boots_uses_equipment_filters() {
        let stats = boots_stats();
        let body = build_search_body("poe2", Some("Serpentscale Boots"), &stats, None, None, None, None, None, false);
        let json = serde_json::to_string(&body).unwrap();
        assert!(json.contains("\"equipment_filters\""), "esperava equipment_filters: {json}");
        assert!(!json.contains("\"armour_filters\""), "PoE2 não pode ter armour_filters: {json}");
    }

    // Sem filtro nenhum (só type) → não há objeto `filters` vazio na query.
    #[test]
    fn no_filters_means_no_filters_object() {
        let body = build_search_body("poe1", Some("Serpentscale Boots"), &[], None, None, None, None, None, false);
        let json = serde_json::to_string(&body).unwrap();
        assert!(!json.contains("\"filters\":{}"), "{json}");
        // O grupo de stats "and" vazio é sempre enviado (o site oficial faz igual).
        assert!(json.contains("\"stats\":[{\"type\":\"and\",\"filters\":[]}]"), "{json}");
    }

    // O detetor de erro só dispara a troca de jogo no 400 opaco "Invalid query",
    // nunca no "Unknown filter group" (code 2 mas com outra causa).
    #[test]
    fn invalid_query_detector_is_precise() {
        assert!(is_invalid_query_error(
            "trade search failed (400 Bad Request): {\"error\":{\"code\":2,\"message\":\"Invalid query\"}}"
        ));
        assert!(!is_invalid_query_error(
            "trade search failed (400 Bad Request): {\"error\":{\"code\":2,\"message\":\"Unknown filter group: armour_filters\"}}"
        ));
        assert!(!is_invalid_query_error("trade search failed (404 Not Found): nope"));
    }

    // Teste LIVE (bate na rede) — só corre com EXILEPANEL_TRADE_LIVE definido.
    // Reproduz o bug exato: game="poe2" mas league="Covens" (liga PoE1). Antes do
    // fix dava 400 "Invalid query"; agora a search() deteta a troca e repete no
    // endpoint certo (poe1), devolvendo Ok.
    #[test]
    #[ignore = "bate na rede; EXILEPANEL_TRADE_LIVE=1 para correr"]
    fn live_game_league_mismatch_is_auto_corrected() {
        if std::env::var("EXILEPANEL_TRADE_LIVE").is_err() {
            return;
        }
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let client = reqwest::Client::new();
            let parsed = ParsedItem {
                base_type: Some("Serpentscale Boots".into()),
                ..Default::default()
            };
            // game="poe2" errado de propósito; a liga "Covens" é PoE1.
            let res = search_item_price(&client, "Covens", "poe2", &parsed).await;
            assert!(res.is_ok(), "esperava auto-correção para poe1, veio: {res:?}");
        });
    }
}
