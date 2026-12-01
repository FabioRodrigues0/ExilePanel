// Valor de currency-exchange da conta — soma todas as tabs de tipos
// dedicados que a GGG usa pra categorias trocáveis na Currency Exchange
// (currency, fragments, essences, div cards, delirium, oils, ultimatum,
// breach splinters, expedition, ritual, delve) contra preços agregados do
// poe.ninja, em vez de bater na trade API item a item (rate limit) ou ler
// TODAS as ~250 tabs de uma conta grande (rate limit da GGG pro
// account:stashes é 30 pedidos/300s — inviável pra "rápido", ver SPEC.md).
// User pediu especificamente: "todos os items que possam ser trade pelo
// Currency Exchange contam como currency" — não só o tipo "Currency" do
// poe.ninja, as ~17 categorias que passam pela mesma Currency Exchange.
use super::stash::{StashItem, StashTab};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

// ---- Cache dos preços poe.ninja (exchange + item overview) -----------------
// poe.ninja não tem rate limit (ao contrário do /stash da GGG), MAS cada
// `fetch_prices`+`fetch_item_prices` são ~20 GETs HTTP; o sell-finder
// (evaluate_tab_for_sale) e o get_currency_value re-batiam tudo a cada clique.
// Preços da economia mudam devagar → cache por (jogo, liga) com TTL curto
// chega e corta o grosso dos pedidos. Guardado em PriceCheckState.

/// Preços poe.ninja agregados, partilhados entre sell-finder e valor da conta.
pub struct NinjaPrices {
    pub exchange: HashMap<String, f64>,
    pub primary_currency: String,
    pub secondary_currency: String,
    pub item: HashMap<String, f64>,
    pub base_type: HashMap<(String, u32), f64>,
}

pub struct CacheEntry {
    key: (String, String), // (game, league)
    at: Instant,
    prices: Arc<NinjaPrices>,
}

pub type NinjaCache = Mutex<Option<CacheEntry>>;

/// Cache novo e vazio (chamado ao construir o PriceCheckState).
pub fn new_cache() -> NinjaCache {
    Mutex::new(None)
}

const NINJA_TTL: Duration = Duration::from_secs(600); // 10 min

/// Preços poe.ninja via cache: devolve o bundle guardado se fresco (<10 min) e
/// da mesma (jogo, liga), senão vai buscar e guarda. NUNCA segura o lock
/// através do await (só para ler/escrever a entrada).
pub async fn cached_ninja_prices(
    cache: &NinjaCache,
    client: &reqwest::Client,
    league: &str,
    game: &str,
) -> Result<Arc<NinjaPrices>, String> {
    let key = (game.to_string(), league.to_string());
    if let Ok(guard) = cache.lock() {
        if let Some(entry) = guard.as_ref() {
            if entry.key == key && entry.at.elapsed() < NINJA_TTL {
                return Ok(entry.prices.clone());
            }
        }
    }

    let (exchange, primary_currency, secondary_currency) =
        fetch_prices(client, league, game).await?;
    let (item, base_type) = fetch_item_prices(client, league, game)
        .await
        .unwrap_or_default();
    let prices = Arc::new(NinjaPrices {
        exchange,
        primary_currency,
        secondary_currency,
        item,
        base_type,
    });

    if let Ok(mut guard) = cache.lock() {
        *guard = Some(CacheEntry {
            key,
            at: Instant::now(),
            prices: prices.clone(),
        });
    }
    Ok(prices)
}

// Tipos de stash tab da GGG com categoria dedicada de currency-exchange —
// scarabs/oils-avulsos/tattoos/ducats sem tab própria ficam de fora (dá pra
// estar numa NormalStash qualquer, ler as ~120 tabs genéricas duma conta
// grande só pra apanhar esses é o mesmo problema de tempo que queríamos
// evitar). Blight (oils) e Delve (fossils/resonators) entram porque têm
// tab dedicada. Confirmado contra tab list real da conta do user 2026-09-10.
pub const EXCHANGE_STASH_TYPES: &[&str] = &[
    "CurrencyStash",
    "FragmentStash",
    "EssenceStash",
    "DivinationCardStash",
    "DeliriumStash",
    "BlightStash",
    "UltimatumStash",
    "BreachStash",
    "ExpeditionStash",
    "RitualStash",
    "DelveStash",
];

// Tabs de ITEMS genéricos (não currency-exchange) a incluir no valor da conta
// — pedido do user: contar também gems, maps e uniques (que caem em
// Premium/Normal/Quad/Map/Unique/Gem/Flask stashes). São preçadas pelo
// item-overview do poe.ninja (`priced_value`: gems/maps por type_line,
// uniques por nome, rares pelo base type ilvl-aware) em vez da Currency
// Exchange. Folders e tabs de layout ficam de fora. Ler estas tabs gasta mais
// rate limit da GGG (~30 req/300s) — a pausa de 250ms entre `/stash` + o
// best-effort já tratam contas pequenas; contas enormes podem demorar.
pub const ITEM_STASH_TYPES: &[&str] = &[
    "PremiumStash",
    "NormalStash",
    "QuadStash",
    "MapStash",
    "UniqueStash",
    "GemStash",
    "FlaskStash",
];

// poe.ninja usa um "id" curto por item (ex.: "Chaos Orb" -> "chaos",
// "Armourer's Scrap" -> "scrap") que às vezes é só o slug do nome
// ("The Dragon" -> "the-dragon") e às vezes um alias arbitrário — o
// dataset embutido (`ninja_exchange_ids_{game}.json`, gerado de
// reference/sidekick-src/data/{game}/ninja-exchange-items.json, TODAS as
// categorias de currency-exchange, não só "Currency") só guarda os que têm
// alias real; qualquer item não encontrado aí cai pro próprio slug — cobre
// tanto o caso comum (id == slug) quanto items novos que o snapshot não
// tinha ainda (dataset de terceiros, pode ficar desatualizado).
#[derive(Deserialize, Clone)]
struct ExchangeIdEntry {
    #[serde(rename = "type")]
    category: String,
    #[serde(rename = "detailsId")]
    details_id: String,
    id: String,
}

pub struct GameDataset {
    // slug -> id real (só as entradas onde os dois divergem)
    aliases: HashMap<String, String>,
    // valores de "type" a pedir na overview API (um pedido por categoria)
    types: Vec<String>,
}

static POE1_DATASET: OnceLock<GameDataset> = OnceLock::new();
static POE2_DATASET: OnceLock<GameDataset> = OnceLock::new();

fn load_dataset(raw_json: &str) -> GameDataset {
    let entries: Vec<ExchangeIdEntry> =
        serde_json::from_str(raw_json).expect("dataset ninja_exchange_ids embutido é inválido");
    let mut aliases = HashMap::new();
    let mut types = HashSet::new();
    for e in entries {
        types.insert(e.category);
        if e.id != e.details_id {
            aliases.insert(e.details_id, e.id);
        }
    }
    GameDataset {
        aliases,
        types: types.into_iter().collect(),
    }
}

pub fn dataset(game: &str) -> &'static GameDataset {
    if game == "poe2" {
        POE2_DATASET
            .get_or_init(|| load_dataset(include_str!("../../assets/ninja_exchange_ids_poe2.json")))
    } else {
        POE1_DATASET
            .get_or_init(|| load_dataset(include_str!("../../assets/ninja_exchange_ids_poe1.json")))
    }
}

// "Chaos Orb" -> "chaos-orb", "Armourer's Scrap" -> "armourers-scrap",
// "The Metalsmith's Gift" -> "the-metalsmiths-gift" — mesmo slug que o
// poe.ninja usa (minúsculas, aspas removidas, resto vira hífen, colapsado).
fn slugify(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut last_was_sep = true; // evita hífen inicial
    for c in name.chars() {
        if c == '\'' {
            continue;
        }
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
            last_was_sep = false;
        } else if !last_was_sep {
            out.push('-');
            last_was_sep = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    out
}

fn ninja_id_for(item_type_line: &str, ds: &GameDataset) -> String {
    let slug = slugify(item_type_line);
    ds.aliases.get(&slug).cloned().unwrap_or(slug)
}

#[derive(Deserialize)]
struct ExchangeOverview {
    lines: Vec<ExchangeLine>,
    core: ExchangeCore,
}

#[derive(Deserialize)]
struct ExchangeLine {
    id: String,
    #[serde(rename = "primaryValue")]
    primary_value: f64,
}

#[derive(Deserialize)]
struct ExchangeCore {
    primary: String,
    secondary: String,
}

// GET https://poe.ninja/{poe1|poe2}/api/economy/exchange/current/overview?type={type}&league={league}
// — API atual do poe.ninja (a antiga /api/data/currencyoverview devolve
// 404, confirmado 2026-09-10), formato confirmado contra
// reference/sidekick-src/src/Sidekick.Apis.PoeNinja/Clients/NinjaClient.cs.
// `primaryValue` já vem em termos da moeda "primary" da liga (chaos em
// PoE1, divine em PoE2 — `core.primary` diz qual) — sem cálculo extra.
pub async fn fetch_prices(
    client: &reqwest::Client,
    league: &str,
    game: &str,
) -> Result<(HashMap<String, f64>, String, String), String> {
    let ds = dataset(game);
    let game_path = if game == "poe2" { "poe2" } else { "poe1" };
    let mut prices = HashMap::new();
    let mut primary = String::new();
    let mut secondary = String::new();

    for category in &ds.types {
        let url = format!(
            "https://poe.ninja/{game_path}/api/economy/exchange/current/overview?type={}&league={}",
            urlencoding::encode(category),
            urlencoding::encode(league)
        );
        let resp = client
            .get(&url)
            .send()
            .await
            .map_err(|e| format!("poe.ninja request failed ({category}): {e}"))?;

        if !resp.status().is_success() {
            // Uma categoria sem dados pra esta liga (ex.: liga nova sem
            // histórico ainda) não deve matar o resto — só fica sem preço.
            continue;
        }

        let parsed: ExchangeOverview = match resp.json().await {
            Ok(p) => p,
            Err(_) => continue,
        };
        primary = parsed.core.primary;
        secondary = parsed.core.secondary;
        for line in parsed.lines {
            prices.insert(line.id, line.primary_value);
        }
    }

    Ok((prices, primary, secondary))
}

// Códigos de moeda da trade API (price.currency) → nome de exibição, p/ passar
// pelo ninja_id_for e achar a taxa em chaos no exchange overview. Cobre os orbs
// usados a sério como moeda de preço (a esmagadora maioria dos price-checks é
// chaos ou divine); um código fora da lista cai em None e o frontend pede valor
// manual. Só poe1 por agora (é onde o /stash existe).
const TRADE_CURRENCY_NAMES: &[(&str, &str)] = &[
    ("chaos", "Chaos Orb"),
    ("divine", "Divine Orb"),
    ("exalted", "Exalted Orb"),
    ("exa", "Exalted Orb"),
    ("mirror", "Mirror of Kalandra"),
    ("mir", "Mirror of Kalandra"),
    ("alch", "Orb of Alchemy"),
    ("alt", "Orb of Alteration"),
    ("chrome", "Chromatic Orb"),
    ("fuse", "Orb of Fusing"),
    ("chance", "Orb of Chance"),
    ("gcp", "Gemcutter's Prism"),
    ("regal", "Regal Orb"),
    ("vaal", "Vaal Orb"),
    ("annul", "Orb of Annulment"),
    ("blessed", "Blessed Orb"),
    ("scour", "Orb of Scouring"),
    ("regret", "Orb of Regret"),
    ("ancient", "Ancient Orb"),
];

/// Converte (quantidade, código de moeda da trade) → valor em chaos usando as
/// taxas do exchange overview. `primary_currency` = moeda base da economia (id
/// ninja; chaos em poe1 → taxa 1). None se a moeda não é conhecida ou sem taxa.
pub fn chaos_value(
    exchange: &HashMap<String, f64>,
    ds: &GameDataset,
    amount: f64,
    trade_currency: &str,
    primary_currency: &str,
) -> Option<f64> {
    let tc = trade_currency.trim().to_ascii_lowercase();
    let name = TRADE_CURRENCY_NAMES
        .iter()
        .find(|(c, _)| *c == tc)
        .map(|(_, n)| *n)?;
    let id = ninja_id_for(name, ds);
    if id == primary_currency {
        return Some(amount); // já é a moeda base (chaos)
    }
    exchange.get(&id).map(|rate| amount * rate)
}

// Tenta `type_line` primeiro (é o que a maioria das categorias usa — nome
// da currency/fragment/card em si) e cai pro `base_type` se não bater —
// pedido do user: "o item base isso existe no poe.ninja pode ser uma boa
// pra já", cobre casos em que o nome específico do item não está na
// economia mas o base type está (ex.: alguns scarabs/fragments variantes).
pub fn primary_value_of(
    item: &StashItem,
    prices: &HashMap<String, f64>,
    ds: &GameDataset,
) -> Option<f64> {
    let unit_price = prices.get(&ninja_id_for(&item.type_line, ds)).or_else(|| {
        item.base_type
            .as_deref()
            .filter(|b| *b != item.type_line)
            .and_then(|b| prices.get(&ninja_id_for(b, ds)))
    })?;
    let qty = item.stack_size.unwrap_or(1) as f64;
    Some(unit_price * qty)
}

// Uniques/cluster jewels/gems/maps não passam pela Currency Exchange — têm
// o próprio endpoint no poe.ninja (`economy/stash/current/item/overview`,
// achado em reference/sidekick-src/.../PoeNinja/Stash/NinjaStashProvider.cs,
// endpoint diferente do `economy/exchange/...` usado acima). Confirmado
// 200 real 2026-09-10 (`poe.ninja/poe1/api/economy/stash/current/item/
// overview?type=UniqueWeapon&league=Standard`). Cada nome pode aparecer
// várias vezes (6-link, variantes de influência, etc — a mesma unique com
// preços bem diferentes); sem saber os links/variante exatos do item
// (StashItem não guarda sockets ainda), fica-se pelo valor MAIS BAIXO entre
// as variantes — floor conservador em vez de arriscar sobrestimar um item
// base como se fosse o 6-link mais caro. Pedido do user: uniques/cluster
// jewels/flasks "têm um valor base lá no poe.ninja", "pode ser uma boa pra
// já" — aproximação, não a variante exata.
// "BaseType" (17935 entradas numa liga real, confirmado 2026-09-10) cobre
// bases influenciadas/high-ilvl usadas pra crafting — é o que dá o "preço
// base" pedido pelo user pra somar em cima do valor de um rare/magic
// (ex.: "Tornado Wand" ilvl85 Shaper/Elder tem preço real, uma Tornado Wand
// qualquer sem influência normalmente nem aparece no dataset — o match só
// acontece quando o base type É relevante economicamente). "Flask" cobre
// bases de flask normais (não só UniqueFlask).
const ITEM_OVERVIEW_TYPES: &[&str] = &[
    "UniqueWeapon",
    "UniqueArmour",
    "UniqueAccessory",
    "UniqueFlask",
    "UniqueJewel",
    "UniqueMap",
    "UniqueRelic",
    "ClusterJewel",
    "SkillGem",
    "Map",
    "BaseType",
    "Flask",
];

#[derive(Deserialize)]
struct StashOverview {
    lines: Vec<StashOverviewLine>,
}

#[derive(Deserialize)]
struct StashOverviewLine {
    name: Option<String>,
    #[serde(rename = "detailsId")]
    details_id: Option<String>,
    // Presente (não-null) quando a linha é uma variante influenciada
    // (Shaper/Elder/Crusader/etc) — só usamos linhas SEM variant pro floor
    // de base type, ver `BaseTypeDataset` abaixo.
    variant: Option<String>,
    #[serde(rename = "chaosValue")]
    chaos_value: f64,
}

// poe.ninja NÃO manda o item level de cada linha de "BaseType" na resposta
// da API (`ApiStashLine` real, confirmado contra
// reference/sidekick-src/.../PoeNinja/Stash/Models/ApiStashLine.cs — só tem
// detailsId/baseType/name/variant/chaosValue/etc, sem itemLevel nenhum) —
// só manda `detailsId` tipo "abyssal-axe-82"/"abyssal-axe-82-elder", onde o
// ilvl e a influência vêm codificados no próprio slug. O Sidekick resolve
// isto com um dataset PRÓPRIO deles (`data/{game}/ninja-stash-items.json`,
// curado por eles, já teve o slug parseado) que mapeia detailsId -> ilvl —
// usamos o mesmo dataset (entradas `type="BaseType"`, sem campo `variant`,
// i.e. sem influência) embutido em `ninja_basetype_ilvl_{game}.json`, gerado
// de `reference/sidekick-src/data/{game}/ninja-stash-items.json`.
// **Porquê só as SEM influência:** StashItem ainda não guarda influências do
// item real (`influences` da GGG, não parseado) — sem saber se o item tem
// Shaper/Elder/etc, misturar preços influenciados no floor podia inflar ou
// sub-avaliar o valor de um base type comum. Fica como limitação conhecida
// até `StashItem` guardar influences.
static POE1_BASETYPE_ILVL: OnceLock<HashMap<String, u32>> = OnceLock::new();
static POE2_BASETYPE_ILVL: OnceLock<HashMap<String, u32>> = OnceLock::new();

fn basetype_ilvl_dataset(game: &str) -> &'static HashMap<String, u32> {
    fn load(raw_json: &str) -> HashMap<String, u32> {
        serde_json::from_str(raw_json).expect("dataset ninja_basetype_ilvl embutido é inválido")
    }
    if game == "poe2" {
        POE2_BASETYPE_ILVL
            .get_or_init(|| load(include_str!("../../assets/ninja_basetype_ilvl_poe2.json")))
    } else {
        POE1_BASETYPE_ILVL
            .get_or_init(|| load(include_str!("../../assets/ninja_basetype_ilvl_poe1.json")))
    }
}

// A GGG só reconhece bases "topo de ilvl" nestes 5 buckets pra crafting
// (Redeemer/Warlord etc precisam ilvl exato 82-86 pro item base) — mesma
// tabela que o Sidekick usa (`NinjaStashProvider.FilterBaseTypes`). Um item
// ilvl < 82 não tem preço de base type NENHUM (nem no poe.ninja, nem no
// jogo) — devolver None aqui é o comportamento correto, não uma lacuna.
fn basetype_ilvl_bucket(ilvl: u32) -> Option<u32> {
    match ilvl {
        86.. => Some(86),
        85 => Some(85),
        84 => Some(84),
        83 => Some(83),
        82 => Some(82),
        _ => None,
    }
}

// Preço sempre em chaos (item overview não tem conceito de "primary" por
// liga como o exchange) — pra PoE1 bate certo com o resto (primary=chaos);
// stash só lê PoE1 por agora (ver SPEC.md M7), sem conversão necessária.
//
// `base_type_prices` é a tabela ilvl-aware só pra categoria "BaseType"
// (chave `(nome em minúsculas, ilvl)`, ver `basetype_ilvl_bucket`/
// `basetype_ilvl_dataset` acima) — as outras categorias continuam na tabela
// achatada `prices` (nome->valor), sem noção de ilvl, como já era.
pub async fn fetch_item_prices(
    client: &reqwest::Client,
    league: &str,
    game: &str,
) -> Result<(HashMap<String, f64>, HashMap<(String, u32), f64>), String> {
    let game_path = if game == "poe2" { "poe2" } else { "poe1" };
    let mut prices: HashMap<String, f64> = HashMap::new();
    let mut base_type_prices: HashMap<(String, u32), f64> = HashMap::new();
    let ilvl_dataset = basetype_ilvl_dataset(game);

    for category in ITEM_OVERVIEW_TYPES {
        let url = format!(
            "https://poe.ninja/{game_path}/api/economy/stash/current/item/overview?type={category}&league={}",
            urlencoding::encode(league)
        );
        let Ok(resp) = client.get(&url).send().await else {
            continue;
        };
        if !resp.status().is_success() {
            continue;
        }
        let Ok(parsed) = resp.json::<StashOverview>().await else {
            continue;
        };
        for line in parsed.lines {
            let Some(name) = line.name else { continue };

            if *category == "BaseType" {
                // Influenciada (`variant` presente) ou detailsId não está no
                // dataset curado (base type sem relevância de crafting,
                // nunca listado) — sem dado seguro, ignora a linha.
                if line.variant.is_some() {
                    continue;
                }
                let Some(details_id) = &line.details_id else {
                    continue;
                };
                let Some(&ilvl) = ilvl_dataset.get(details_id) else {
                    continue;
                };
                let key = (name.to_lowercase(), ilvl);
                base_type_prices
                    .entry(key)
                    .and_modify(|v| {
                        if line.chaos_value < *v {
                            *v = line.chaos_value;
                        }
                    })
                    .or_insert(line.chaos_value);
                continue;
            }

            let key = name.to_lowercase();
            prices
                .entry(key)
                .and_modify(|v| {
                    if line.chaos_value < *v {
                        *v = line.chaos_value;
                    }
                })
                .or_insert(line.chaos_value);
        }
    }

    Ok((prices, base_type_prices))
}

// Fallback pro item-overview quando a Currency Exchange não tem o item —
// chave é `name` quando existe (uniques/relics têm nome próprio) senão
// `type_line` (gems/maps/cluster jewels não têm nome, são identificados
// pelo próprio type). Rares ficam de fora naturalmente (o nome escolhido
// pelo user nunca bate com nenhuma unique real).
pub fn priced_value(
    item: &StashItem,
    exchange_prices: &HashMap<String, f64>,
    item_prices: &HashMap<String, f64>,
    base_type_prices: &HashMap<(String, u32), f64>,
    ds: &GameDataset,
) -> Option<f64> {
    if let Some(v) = primary_value_of(item, exchange_prices, ds) {
        return Some(v);
    }
    let qty = item.stack_size.unwrap_or(1) as f64;

    // Uniques/relics: nome próprio (o único caso em que `name` não é vazio
    // e representa o item real, não um rótulo escolhido pelo user).
    if !item.name.is_empty() {
        if let Some(p) = item_prices.get(&item.name.to_lowercase()) {
            return Some(p * qty);
        }
    }
    // Gems/maps/cluster jewels/flasks (sem nome próprio — `type_line` já É
    // o nome, ex. "Awakened Fireball Support", "Small Cluster Jewel").
    if let Some(p) = item_prices.get(&item.type_line.to_lowercase()) {
        return Some(p * qty);
    }
    // Rares/magic: preço do BASE TYPE como piso (pedido do user) — mas
    // ilvl-aware: a GGG (e o poe.ninja atrás dela) só reconhece preço de
    // base type nos buckets 82-86 (topo de ilvl pra crafting), e o mesmo
    // nome vale valores BEM diferentes consoante o bucket (ver
    // `basetype_ilvl_bucket`/dataset `ninja_basetype_ilvl_{game}` acima) —
    // um item ilvl < 82 corretamente não tem preço nenhum aqui, mesmo que o
    // base type apareça no dataset noutro bucket. Corrige bug real: versão
    // anterior ignorava ilvl e pegava o MENOR preço entre TODOS os buckets/
    // influências, dando valor errado (normalmente inflado) a bases de
    // ilvl baixo que nunca teriam esse preço no jogo real.
    //
    // **Bug real 2 (mesmo dia):** havia aqui um `if base == item.type_line
    // { return None; }` — fazia sentido QUANDO base_type ainda estava
    // dentro da tabela achatada `item_prices` (o passo `type_line` acima já
    // tinha tentado a mesma chave, então era redundante). Depois do fix de
    // ilvl, base_type mudou pra `base_type_prices` (mapa DIFERENTE, nunca
    // consultado pelo passo `type_line`) — mas a guard ficou, e como
    // `base_type` == `type_line` pra quase todo rare/magic normal (a GGG só
    // diverge os dois em casos raros), isto matava o lookup ANTES de
    // chegar ao mapa novo. Efeito: nenhum rare/magic normal tinha preço de
    // base type nunca, só os casos raros onde os dois campos divergem.
    // Confirmado ao vivo: "Tornado Wand" ilvl82 rare sem preço na app,
    // curl direto no poe.ninja mostra `tornado-wand-82` com chaosValue=1.4
    // (1160 listings) — dado existe, só não era consultado.
    let base = item.base_type.as_deref()?;
    let bucket = basetype_ilvl_bucket(item.ilvl)?;
    let p = base_type_prices.get(&(base.to_lowercase(), bucket))?;
    Some(p * qty)
}

#[derive(Serialize)]
pub struct TabValue {
    pub tab_id: String,
    pub tab_name: String,
    pub value: f64,
    // Items desta tab que não bateram preço nenhum (ex.: um "Heavy Belt"
    // largado numa CurrencyStash) — a UI (stashes/ui.js) usa isto pra
    // decidir se a tab ainda precisa de aparecer na lista de navegação
    // normal, e pra mostrar só estes items em vez de pedir a tab outra
    // vez à API (já temos os dados, evita gastar rate limit à toa).
    pub unpriced_items: Vec<UnpricedItem>,
}

#[derive(Serialize)]
pub struct UnpricedItem {
    pub name: String,
    pub icon: Option<String>,
    pub quantity: u32,
}

// Um item agregado na conta toda (mesmo nome pode aparecer em várias tabs —
// soma tudo numa linha só, como o Sidekick faz no Wealth) — dá pra ver
// exatamente que items entraram na conta e com que preço unitário, em vez
// de só confiar num total opaco (pedido do user, pra auditar diferenças
// contra outras apps).
#[derive(Debug, Clone, Serialize)]
pub struct PricedItem {
    pub name: String,
    pub icon: Option<String>,
    pub quantity: u32,
    pub unit_value: f64,
    pub total_value: f64,
}

#[derive(Serialize)]
pub struct CurrencyValueResult {
    // Valor total na moeda "primary" da liga (chaos em PoE1, divine em
    // PoE2 — ver `primary_currency`) e convertido pra "secondary" (divine
    // em PoE1, chaos em PoE2), pra mostrar os dois sem o frontend ter de
    // saber qual é qual por jogo.
    pub total_primary: f64,
    pub total_secondary: f64,
    pub primary_currency: String,
    pub secondary_currency: String,
    pub tabs: Vec<TabValue>,
    pub items: Vec<PricedItem>,
}

// `tabs` já vem filtrado pra EXCHANGE_STASH_TYPES (ver account/mod.rs).
// `ninja` = preços poe.ninja já em cache (ver cached_ninja_prices) — partilhado
// com o sell-finder pra não re-bater a economia a cada avaliação.
pub async fn value_exchange_tabs(
    client: &reqwest::Client,
    access_token: &str,
    league: &str,
    game: &str,
    tabs: &[StashTab],
    ninja: &NinjaPrices,
) -> Result<CurrencyValueResult, String> {
    let prices = &ninja.exchange;
    let primary_currency = ninja.primary_currency.clone();
    let secondary_currency = ninja.secondary_currency.clone();
    let secondary_rate = *prices.get(&secondary_currency).unwrap_or(&0.0);
    // Preços do item-overview (uniques/gems/maps/cluster/basetype) — p/ as tabs
    // de items genéricos (Premium/Normal/Map/Unique…) contarem no total, não só
    // as currency-exchange. `priced_value` tenta exchange primeiro, depois isto.
    let item_prices = &ninja.item;
    let base_type_prices = &ninja.base_type;
    let ds = dataset(game);

    let mut tab_values = Vec::with_capacity(tabs.len());
    // Agrega por nome — o mesmo item pode estar espalhado por várias tabs
    // (ex.: Chaos Orb na Currency 1 e na Currency 2), uma linha só na UI.
    let mut items_by_name: HashMap<String, PricedItem> = HashMap::new();

    for tab in tabs {
        let detail = super::stash::get_tab(client, access_token, league, &tab.id).await?;
        let mut tab_value = 0.0;
        let mut unpriced_by_name: HashMap<String, UnpricedItem> = HashMap::new();

        for item in detail.items.unwrap_or_default() {
            let qty = item.stack_size.unwrap_or(1);
            let Some(value) = priced_value(&item, prices, item_prices, base_type_prices, ds) else {
                unpriced_by_name
                    .entry(item.type_line.clone())
                    .and_modify(|existing| existing.quantity += qty)
                    .or_insert(UnpricedItem {
                        name: item.type_line,
                        icon: item.icon,
                        quantity: qty,
                    });
                continue;
            };
            tab_value += value;
            let unit_value = value / qty as f64;

            items_by_name
                .entry(item.type_line.clone())
                .and_modify(|existing| {
                    existing.quantity += qty;
                    existing.total_value += value;
                })
                .or_insert(PricedItem {
                    name: item.type_line,
                    icon: item.icon,
                    quantity: qty,
                    unit_value,
                    total_value: value,
                });
        }

        tab_values.push(TabValue {
            tab_id: tab.id.clone(),
            tab_name: tab.name.clone(),
            value: tab_value,
            unpriced_items: unpriced_by_name.into_values().collect(),
        });

        // Pausa curta entre pedidos ao `/stash` (a única parte sujeita ao
        // rate limit real da GGG, `x-rate-limit-account: 15:10:60,30:300:300`
        // confirmado via curl 2026-09-10) — poe.ninja não tem esse limite.
        // `std::thread::sleep` em vez de `tokio::time::sleep` pra não puxar
        // `tokio` como dependência direta só pra isto.
        std::thread::sleep(std::time::Duration::from_millis(250));
    }

    let total_primary: f64 = tab_values.iter().map(|t| t.value).sum();
    let mut items: Vec<PricedItem> = items_by_name.into_values().collect();
    items.sort_by(|a, b| b.total_value.partial_cmp(&a.total_value).unwrap());

    let total_secondary = if secondary_rate > 0.0 {
        total_primary / secondary_rate
    } else {
        0.0
    };

    let result = CurrencyValueResult {
        total_primary,
        total_secondary,
        primary_currency,
        secondary_currency,
        tabs: tab_values,
        items,
    };

    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugify_matches_known_poe_ninja_details_ids() {
        assert_eq!(slugify("Chaos Orb"), "chaos-orb");
        assert_eq!(slugify("Armourer's Scrap"), "armourers-scrap");
        assert_eq!(slugify("The Metalsmith's Gift"), "the-metalsmiths-gift");
        assert_eq!(slugify("Orb of Alteration"), "orb-of-alteration");
    }

    #[test]
    fn known_aliases_resolve_to_short_ninja_id() {
        let ds = dataset("poe1");
        assert_eq!(ninja_id_for("Chaos Orb", ds), "chaos");
        assert_eq!(ninja_id_for("Divine Orb", ds), "divine");
        assert_eq!(ninja_id_for("Orb of Alteration", ds), "alt");
    }

    // A maioria das divination cards não tem alias — "The Dragon" não está
    // no snapshot do dataset (jogo real testado 2026-09-10 tinha cards que
    // o snapshot de terceiros não cobria), mas o fallback pro próprio slug
    // resolve o mesmo (poe.ninja usa `id == detailsId` pra quase todas).
    #[test]
    fn unknown_item_falls_back_to_its_own_slug() {
        let ds = dataset("poe1");
        assert_eq!(ninja_id_for("The Calling", ds), "the-calling");
    }

    #[test]
    fn primary_value_of_multiplies_by_stack_size() {
        let mut prices = HashMap::new();
        prices.insert("alt".to_string(), 0.3);
        let ds = dataset("poe1");
        let item = StashItem {
            type_line: "Orb of Alteration".to_string(),
            stack_size: Some(20),
            ..Default::default()
        };
        assert_eq!(primary_value_of(&item, &prices, ds), Some(6.0));
    }

    #[test]
    fn primary_value_of_returns_none_when_price_unknown() {
        let prices = HashMap::new();
        let ds = dataset("poe1");
        let item = StashItem {
            type_line: "Some Rare Belt".to_string(),
            ..Default::default()
        };
        assert_eq!(primary_value_of(&item, &prices, ds), None);
    }

    // Shape real de um rare no jogo: `type_line` É o base type
    // ("Tornado Wand"), igual a `base_type` — só `name` é o rótulo
    // escolhido pelo user ("Chimeric Bane"). Bug real 2026-09-11: uma
    // guard antiga `if base == type_line { return None }` (redundante de
    // quando base_type vivia na tabela achatada `item_prices`, já não
    // vive) matava o lookup ANTES de chegar a `base_type_prices` sempre
    // que os dois campos coincidiam — ou seja, sempre, pra rare/magic
    // normal. Confirmado ao vivo: "Tornado Wand" ilvl82 sem preço na app
    // apesar do poe.ninja ter `tornado-wand-82` real (chaosValue 1.4).
    #[test]
    fn priced_value_falls_back_to_base_type_for_rares_at_matching_ilvl() {
        let exchange_prices = HashMap::new();
        let item_prices = HashMap::new();
        let mut base_type_prices = HashMap::new();
        base_type_prices.insert(("tornado wand".to_string(), 85), 1128.0);
        let ds = dataset("poe1");
        let item = StashItem {
            name: "Chimeric Bane".to_string(),
            type_line: "Tornado Wand".to_string(),
            base_type: Some("Tornado Wand".to_string()),
            frame_type: 2, // rare
            ilvl: 85,
            ..Default::default()
        };
        assert_eq!(
            priced_value(&item, &exchange_prices, &item_prices, &base_type_prices, ds),
            Some(1128.0)
        );
    }

    // Item abaixo de ilvl 82 não tem preço de base type NENHUM — a GGG só
    // reconhece os buckets 82-86 pra crafting, mesmo que esse nome apareça
    // no dataset noutro bucket (bug real: versão anterior ignorava ilvl e
    // dava o menor preço entre TODOS os buckets, errado).
    #[test]
    fn priced_value_no_base_type_price_below_ilvl_82() {
        let exchange_prices = HashMap::new();
        let item_prices = HashMap::new();
        let mut base_type_prices = HashMap::new();
        base_type_prices.insert(("tornado wand".to_string(), 85), 1128.0);
        let ds = dataset("poe1");
        let item = StashItem {
            name: "Chimeric Bane".to_string(),
            type_line: "Tornado Wand".to_string(),
            base_type: Some("Tornado Wand".to_string()),
            frame_type: 2, // rare
            ilvl: 60,
            ..Default::default()
        };
        assert_eq!(
            priced_value(&item, &exchange_prices, &item_prices, &base_type_prices, ds),
            None
        );
    }

    #[test]
    fn priced_value_matches_unique_by_name_before_trying_base_type() {
        let exchange_prices = HashMap::new();
        let mut item_prices = HashMap::new();
        item_prices.insert("headhunter".to_string(), 25000.0);
        item_prices.insert("leather belt".to_string(), 1.0);
        let base_type_prices = HashMap::new();
        let ds = dataset("poe1");
        let item = StashItem {
            name: "Headhunter".to_string(),
            type_line: "Leather Belt".to_string(),
            base_type: Some("Leather Belt".to_string()),
            frame_type: 3, // unique
            ..Default::default()
        };
        assert_eq!(
            priced_value(&item, &exchange_prices, &item_prices, &base_type_prices, ds),
            Some(25000.0)
        );
    }

    #[test]
    fn basetype_ilvl_bucket_matches_ggg_crafting_thresholds() {
        assert_eq!(basetype_ilvl_bucket(81), None);
        assert_eq!(basetype_ilvl_bucket(82), Some(82));
        assert_eq!(basetype_ilvl_bucket(84), Some(84));
        assert_eq!(basetype_ilvl_bucket(86), Some(86));
        assert_eq!(basetype_ilvl_bucket(100), Some(86));
    }
}
