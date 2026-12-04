// Preço TEMPORÁRIO de rares a partir do StashSage (fundação, sem UI).
//
// Decisões (brief de 2026-12-04):
//  - O peso de cada mod é NOSSO. O StashSage só publica a importância relativa
//    de cada feature por liga + categoria (+ segmento). Essa importância soma
//    ~1 por modelo e NÃO é moeda: entra aqui como semente dos nossos pesos
//    (`OurWeights`), nunca é convertida em exalted.
//  - A API hosted dá o preço de UM item inteiro por pedido (exalted). Limite:
//    30 pedidos / 60 s, partilhado por `/predict` e `/predict-gui`; não há lote.
//  - Estratégia: agrupar rares por (base, template de UM mod), pedir primeiro
//    as combinações mais comuns, um representante por combinação, e usar o
//    preço devolvido como preço temporário dos items que partilham a combinação.
//  - Nunca somar preços de items completos (cada um já inclui a base e os
//    outros mods). A diferença entre dois items do mesmo tipo é o que um dia
//    pode virar peso extra — fica para a fatia seguinte.
//  - `valuation::value_for_sale` NÃO é alterado: o preço temporário vive nas
//    suas próprias tabelas/funções, pronto para quando houver stash do PoE2.
//  - Uso privado, não comercial; sem recolha em massa de comparáveis.
//
// A chave da API nunca vive no repositório: lê-se de `STASHSAGE_API_KEY`, de
// um ficheiro indicado por `STASHSAGE_API_KEY_FILE`, ou do ficheiro de config
// do utilizador (`$XDG_CONFIG_HOME/exilepanel/stashsage_api_key`, por omissão
// `~/.config/...`). Sem chave → `read_api_key()` devolve None e quem chama não
// vai à rede (`PlanRun::NoApiKey`).

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use super::stash::StashItem;
use super::valuation::{identity_for_rare, lookup_price_check, mod_templates};

pub const BASE_URL: &str = "https://stashsage-serve.fly.dev";
pub const API_KEY_ENV: &str = "STASHSAGE_API_KEY";
pub const API_KEY_FILE_ENV: &str = "STASHSAGE_API_KEY_FILE";
pub const REQUEST_SOURCE: &str = "exilepanel";
/// Teto de pedidos de previsão por janela (partilhado por `/predict` e
/// `/predict-gui` no servidor).
pub const MAX_REQUESTS_PER_WINDOW: usize = 30;
pub const WINDOW: Duration = Duration::from_secs(60);

// ---- Importância publicada → os nossos pesos -------------------------------

/// Importância relativa publicada pelo StashSage para uma feature de um
/// modelo. Soma ~1 por modelo. NÃO é moeda: não há (nem deve haver) conversão
/// para exalted/chaos. Só serve de sinal para inicializar `OurWeights`.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd, Serialize, Deserialize)]
pub struct Importance(f64);

impl Importance {
    pub fn relative(self) -> f64 {
        self.0
    }
}

/// Um modelo publicado: liga + categoria (+ segmento de defesa, p.ex. boots
/// `ar_only`). O segmento é `None` quando o modelo não é partido.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ModelKey {
    pub league: String,
    pub category: String,
    pub segment: Option<String>,
}

impl ModelKey {
    pub fn new(league: &str, category: &str, segment: Option<&str>) -> Self {
        Self {
            league: league.to_string(),
            category: category.to_string(),
            segment: segment.map(|s| s.to_string()),
        }
    }
    fn as_string(&self) -> String {
        format!("{}|{}|{}", self.league, self.category, self.segment.as_deref().unwrap_or(""))
    }
}

#[derive(Debug, Clone)]
pub struct ModelImportance {
    pub key: ModelKey,
    pub model_type: Option<String>,
    pub r2: Option<f64>,
    pub features: Vec<(String, Importance)>,
}

#[derive(Deserialize)]
struct RawModel {
    category: String,
    #[serde(default)]
    segment: Option<String>,
    #[serde(default)]
    model_type: Option<String>,
    #[serde(default)]
    r2: Option<f64>,
    #[serde(default)]
    features: Vec<RawFeature>,
}

#[derive(Deserialize)]
struct RawFeature {
    name: String,
    importance: f64,
}

/// Lê o índice público de importâncias (array de `{category, segment,
/// model_type, r2, features[{name, importance}]}`) de uma liga.
pub fn parse_importance_index(league: &str, json: &str) -> Result<Vec<ModelImportance>, String> {
    let raw: Vec<RawModel> = serde_json::from_str(json).map_err(|e| format!("importance index: {e}"))?;
    Ok(raw
        .into_iter()
        .map(|m| ModelImportance {
            key: ModelKey {
                league: league.to_string(),
                category: m.category,
                segment: m.segment.filter(|s| !s.is_empty()),
            },
            model_type: m.model_type,
            r2: m.r2,
            features: m
                .features
                .into_iter()
                .filter(|f| f.importance.is_finite())
                .map(|f| (f.name.trim().to_lowercase(), Importance(f.importance)))
                .collect(),
        })
        .collect())
}

pub fn load_importance_file(league: &str, path: &Path) -> Result<Vec<ModelImportance>, String> {
    let s = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    parse_importance_index(league, &s)
}

/// Os NOSSOS pesos por mod/feature, por modelo. Unidade: peso relativo nosso
/// (sem moeda). Começam iguais à importância publicada e podem ser mudados à
/// mão ou, mais tarde, afinados com a diferença entre previsões de items do
/// mesmo tipo. Estrutura separada da importância de propósito: a importância
/// publicada fica intacta como referência.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct OurWeights {
    /// "liga|categoria|segmento" → feature → peso.
    models: BTreeMap<String, BTreeMap<String, f64>>,
}

impl OurWeights {
    pub fn from_importance(models: &[ModelImportance]) -> Self {
        let mut out = Self::default();
        for m in models {
            let entry = out.models.entry(m.key.as_string()).or_default();
            for (name, imp) in &m.features {
                entry.insert(name.clone(), imp.relative());
            }
        }
        out
    }

    pub fn get(&self, key: &ModelKey, feature: &str) -> Option<f64> {
        self.models.get(&key.as_string())?.get(&feature.trim().to_lowercase()).copied()
    }

    pub fn set(&mut self, key: &ModelKey, feature: &str, weight: f64) {
        self.models
            .entry(key.as_string())
            .or_default()
            .insert(feature.trim().to_lowercase(), weight);
    }

    pub fn model_count(&self) -> usize {
        self.models.len()
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|_| "{}".into())
    }

    pub fn from_json(s: &str) -> Result<Self, String> {
        serde_json::from_str(s).map_err(|e| e.to_string())
    }
}

// ---- Chave da API ------------------------------------------------------------

fn default_key_file() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(base.join("exilepanel").join("stashsage_api_key"))
}

fn key_from_sources(env_value: Option<String>, files: &[PathBuf]) -> Option<String> {
    if let Some(k) = env_value.map(|v| v.trim().to_string()).filter(|v| !v.is_empty()) {
        return Some(k);
    }
    files.iter().find_map(|p| {
        std::fs::read_to_string(p)
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    })
}

/// Lê a chave: `STASHSAGE_API_KEY`, depois o ficheiro de
/// `STASHSAGE_API_KEY_FILE`, depois o ficheiro de config do utilizador. Nunca
/// a escreve em lado nenhum nem a põe em logs.
pub fn read_api_key() -> Option<String> {
    let mut files = vec![];
    if let Some(p) = std::env::var_os(API_KEY_FILE_ENV).filter(|v| !v.is_empty()) {
        files.push(PathBuf::from(p));
    }
    if let Some(p) = default_key_file() {
        files.push(p);
    }
    key_from_sources(std::env::var(API_KEY_ENV).ok(), &files)
}

// ---- Cliente HTTP ------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub enum ApiError {
    /// HTTP 429. `retry_after` vem do cabeçalho `Retry-After` (60 s se faltar).
    RateLimited { retry_after: Duration },
    /// O servidor não tem modelo para esta categoria/segmento. Não há preço.
    NoModel { category: Option<String>, segment: Option<String> },
    Http { status: u16, message: String },
    Parse(String),
    Network(String),
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ApiError::RateLimited { retry_after } => write!(f, "rate limited, retry after {}s", retry_after.as_secs()),
            ApiError::NoModel { category, segment } => write!(
                f,
                "no_model (category {}, segment {})",
                category.as_deref().unwrap_or("?"),
                segment.as_deref().unwrap_or("-")
            ),
            ApiError::Http { status, message } => write!(f, "HTTP {status}: {message}"),
            ApiError::Parse(e) => write!(f, "parse: {e}"),
            ApiError::Network(e) => write!(f, "network: {e}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct RecognizedMod {
    pub pattern: String,
    pub value: Option<f64>,
    pub display: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Prediction {
    /// `xgb.predictions.xgb`, em exalted.
    pub price_exalted: f64,
    /// `target_item.mods` — os padrões que o servidor reconheceu.
    pub mods: Vec<RecognizedMod>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct LeagueInfo {
    pub id: String,
    pub name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Leagues {
    pub default: Option<String>,
    pub leagues: Vec<LeagueInfo>,
}

pub fn parse_retry_after(v: Option<&str>) -> Duration {
    v.and_then(|s| s.trim().parse::<f64>().ok())
        .filter(|s| s.is_finite() && *s >= 0.0)
        .map(|s| Duration::from_secs_f64(s.ceil()))
        .unwrap_or(WINDOW)
}

fn str_at<'a>(v: &'a serde_json::Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter().find_map(|k| v.get(*k).and_then(|x| x.as_str()))
}

fn short(body: &str) -> String {
    body.chars().take(200).collect()
}

/// Interpreta a resposta de `/predict` (sem rede — testável).
pub fn parse_predict_response(status: u16, retry_after: Option<&str>, body: &str) -> Result<Prediction, ApiError> {
    if status == 429 {
        return Err(ApiError::RateLimited { retry_after: parse_retry_after(retry_after) });
    }
    let json: Option<serde_json::Value> = serde_json::from_str(body).ok();
    if !(200..300).contains(&status) {
        if let Some(v) = &json {
            // `no_model` pode vir em `error`, `code` ou dentro de `detail`.
            let detail = v.get("detail").unwrap_or(&serde_json::Value::Null);
            let code = str_at(v, &["error", "code"])
                .or_else(|| str_at(detail, &["error", "code"]))
                .or_else(|| detail.as_str());
            if code == Some("no_model") {
                let category = str_at(v, &["category"]).or_else(|| str_at(detail, &["category"])).map(String::from);
                let segment = str_at(v, &["segment"]).or_else(|| str_at(detail, &["segment"])).map(String::from);
                return Err(ApiError::NoModel { category, segment });
            }
        }
        if body.contains("no_model") {
            return Err(ApiError::NoModel { category: None, segment: None });
        }
        return Err(ApiError::Http { status, message: short(body) });
    }
    let v = json.ok_or_else(|| ApiError::Parse("body is not JSON".into()))?;
    let price = v
        .pointer("/xgb/predictions/xgb")
        .and_then(|p| p.as_f64())
        .filter(|p| p.is_finite() && *p >= 0.0)
        .ok_or_else(|| ApiError::Parse("missing xgb.predictions.xgb".into()))?;
    let mods = v
        .pointer("/target_item/mods")
        .and_then(|m| m.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|m| {
                    Some(RecognizedMod {
                        pattern: m.get("pattern")?.as_str()?.to_string(),
                        value: m.get("value").and_then(|x| x.as_f64()),
                        display: m.get("display").and_then(|x| x.as_str()).map(String::from),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(Prediction { price_exalted: price, mods })
}

/// Interpreta `/leagues` de forma tolerante (array no topo ou em `leagues`;
/// cada liga como string ou objeto com `id`/`slug`/`key` e `name`).
pub fn parse_leagues_response(status: u16, retry_after: Option<&str>, body: &str) -> Result<Leagues, ApiError> {
    if status == 429 {
        return Err(ApiError::RateLimited { retry_after: parse_retry_after(retry_after) });
    }
    if !(200..300).contains(&status) {
        return Err(ApiError::Http { status, message: short(body) });
    }
    let v: serde_json::Value = serde_json::from_str(body).map_err(|e| ApiError::Parse(e.to_string()))?;
    let arr = v.as_array().or_else(|| v.get("leagues").and_then(|l| l.as_array()));
    let leagues = arr
        .map(|a| {
            a.iter()
                .filter_map(|l| match l {
                    serde_json::Value::String(s) => Some(LeagueInfo { id: s.clone(), name: None }),
                    serde_json::Value::Object(_) => Some(LeagueInfo {
                        id: str_at(l, &["id", "slug", "key"])?.to_string(),
                        name: str_at(l, &["name", "display_name", "label"]).map(String::from),
                    }),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default();
    let default = str_at(&v, &["default", "default_league"]).map(String::from).or_else(|| {
        v.get("default").and_then(|d| str_at(d, &["id", "slug", "key"])).map(String::from)
    });
    Ok(Leagues { default, leagues })
}

pub struct StashSageClient {
    http: reqwest::Client,
    base_url: String,
    api_key: String,
}

// A chave nunca aparece em Debug/logs.
impl std::fmt::Debug for StashSageClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StashSageClient").field("base_url", &self.base_url).field("api_key", &"<redacted>").finish()
    }
}

impl StashSageClient {
    pub fn new(http: reqwest::Client, api_key: String) -> Self {
        Self { http, base_url: BASE_URL.to_string(), api_key }
    }

    /// Cliente com a chave de `read_api_key()`. None → sem chave, sem rede.
    pub fn from_env(http: reqwest::Client) -> Option<Self> {
        read_api_key().map(|k| Self::new(http, k))
    }

    pub async fn leagues(&self) -> Result<Leagues, ApiError> {
        let resp = self
            .http
            .get(format!("{}/leagues", self.base_url))
            .header("X-API-Key", &self.api_key)
            .send()
            .await
            .map_err(|e| ApiError::Network(e.without_url().to_string()))?;
        let (status, retry, body) = read_resp(resp).await?;
        parse_leagues_response(status, retry.as_deref(), &body)
    }

    pub async fn predict(&self, item_text: &str, league: &str) -> Result<Prediction, ApiError> {
        let resp = self
            .http
            .post(format!("{}/predict", self.base_url))
            .header("X-API-Key", &self.api_key)
            .json(&serde_json::json!({ "item_text": item_text, "league": league, "source": REQUEST_SOURCE }))
            .send()
            .await
            .map_err(|e| ApiError::Network(e.without_url().to_string()))?;
        let (status, retry, body) = read_resp(resp).await?;
        parse_predict_response(status, retry.as_deref(), &body)
    }
}

async fn read_resp(resp: reqwest::Response) -> Result<(u16, Option<String>, String), ApiError> {
    let status = resp.status().as_u16();
    let retry = resp
        .headers()
        .get(reqwest::header::RETRY_AFTER)
        .and_then(|h| h.to_str().ok())
        .map(String::from);
    let body = resp.text().await.map_err(|e| ApiError::Network(e.without_url().to_string()))?;
    Ok((status, retry, body))
}

// ---- Limite de pedidos (30 / 60 s, janela deslizante) ----------------------

#[derive(Debug, Clone)]
pub struct RateLimiter {
    sent: VecDeque<Instant>,
    blocked_until: Option<Instant>,
    max: usize,
    window: Duration,
}

impl Default for RateLimiter {
    fn default() -> Self {
        Self::new(MAX_REQUESTS_PER_WINDOW, WINDOW)
    }
}

impl RateLimiter {
    pub fn new(max: usize, window: Duration) -> Self {
        Self { sent: VecDeque::new(), blocked_until: None, max: max.min(MAX_REQUESTS_PER_WINDOW), window }
    }

    fn prune(&mut self, now: Instant) {
        while self.sent.front().is_some_and(|t| now.saturating_duration_since(*t) >= self.window) {
            self.sent.pop_front();
        }
        if self.blocked_until.is_some_and(|b| now >= b) {
            self.blocked_until = None;
        }
    }

    /// Quantos pedidos ainda cabem agora.
    pub fn remaining(&mut self, now: Instant) -> usize {
        self.prune(now);
        if self.blocked_until.is_some() {
            return 0;
        }
        self.max.saturating_sub(self.sent.len())
    }

    pub fn try_acquire(&mut self, now: Instant) -> bool {
        if self.remaining(now) == 0 {
            return false;
        }
        self.sent.push_back(now);
        true
    }

    /// Respeita um 429: nada sai até `now + retry_after`.
    pub fn block_for(&mut self, now: Instant, retry_after: Duration) {
        let until = now + retry_after;
        self.blocked_until = Some(self.blocked_until.map_or(until, |b| b.max(until)));
    }
}

// ---- BD: cache de previsões + preços temporários ---------------------------

pub fn migrate(conn: &Connection) -> Result<(), String> {
    conn.execute_batch(
        r#"
        -- Cache de previsões por item (identidade de valuation.rs: base +
        -- templates de mods, sem rolls) + liga do StashSage. price_exalted
        -- NULL com status 'no_model' = o servidor não tem modelo; não há preço.
        CREATE TABLE IF NOT EXISTS stashsage_predictions (
            game TEXT NOT NULL,
            identity TEXT NOT NULL,
            league TEXT NOT NULL,
            status TEXT NOT NULL DEFAULT 'ok',
            price_exalted REAL,
            predicted_at INTEGER NOT NULL,
            PRIMARY KEY (game, identity, league)
        );
        -- Preço temporário por combinação (base, template de um mod).
        CREATE TABLE IF NOT EXISTS stashsage_temp_prices (
            game TEXT NOT NULL,
            league TEXT NOT NULL,
            base TEXT NOT NULL,
            mod_template TEXT NOT NULL,
            price_exalted REAL NOT NULL,
            frequency INTEGER NOT NULL,
            source_identity TEXT NOT NULL,
            priced_at INTEGER NOT NULL,
            PRIMARY KEY (game, league, base, mod_template)
        );
        "#,
    )
    .map_err(|e| e.to_string())
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CachedPrediction {
    Price(f64),
    NoModel,
}

pub fn lookup_prediction(conn: &Connection, game: &str, identity: &str, league: &str) -> Option<CachedPrediction> {
    conn.query_row(
        "SELECT status, price_exalted FROM stashsage_predictions WHERE game = ?1 AND identity = ?2 AND league = ?3",
        (game, identity, league),
        |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<f64>>(1)?)),
    )
    .optional()
    .ok()
    .flatten()
    .and_then(|(status, price)| match (status.as_str(), price) {
        ("no_model", _) => Some(CachedPrediction::NoModel),
        (_, Some(p)) => Some(CachedPrediction::Price(p)),
        _ => None,
    })
}

pub fn save_prediction(
    conn: &Connection,
    game: &str,
    identity: &str,
    league: &str,
    pred: CachedPrediction,
    now_unix: i64,
) -> Result<(), String> {
    let (status, price) = match pred {
        CachedPrediction::Price(p) => ("ok", Some(p)),
        CachedPrediction::NoModel => ("no_model", None),
    };
    conn.execute(
        r#"INSERT INTO stashsage_predictions (game, identity, league, status, price_exalted, predicted_at)
           VALUES (?1, ?2, ?3, ?4, ?5, ?6)
           ON CONFLICT(game, identity, league) DO UPDATE SET
             status = excluded.status, price_exalted = excluded.price_exalted,
             predicted_at = excluded.predicted_at"#,
        rusqlite::params![game, identity, league, status, price, now_unix],
    )
    .map(|_| ())
    .map_err(|e| e.to_string())
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Combo {
    /// Base em minúsculas, sem espaços nas pontas.
    pub base: String,
    /// Template do mod (números → `#`), em minúsculas — como `mod_templates`.
    pub mod_template: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TempPrice {
    pub combo: Combo,
    pub price_exalted: f64,
    pub frequency: usize,
    pub source_identity: String,
    pub priced_at: i64,
}

pub fn save_temp_price(conn: &Connection, game: &str, league: &str, tp: &TempPrice) -> Result<(), String> {
    conn.execute(
        r#"INSERT INTO stashsage_temp_prices
             (game, league, base, mod_template, price_exalted, frequency, source_identity, priced_at)
           VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
           ON CONFLICT(game, league, base, mod_template) DO UPDATE SET
             price_exalted = excluded.price_exalted, frequency = excluded.frequency,
             source_identity = excluded.source_identity, priced_at = excluded.priced_at"#,
        rusqlite::params![
            game,
            league,
            tp.combo.base,
            tp.combo.mod_template,
            tp.price_exalted,
            tp.frequency as i64,
            tp.source_identity,
            tp.priced_at
        ],
    )
    .map(|_| ())
    .map_err(|e| e.to_string())
}

fn temp_prices_for_base(conn: &Connection, game: &str, league: &str, base: &str) -> Vec<TempPrice> {
    let Ok(mut stmt) = conn.prepare(
        "SELECT mod_template, price_exalted, frequency, source_identity, priced_at
         FROM stashsage_temp_prices WHERE game = ?1 AND league = ?2 AND base = ?3",
    ) else {
        return vec![];
    };
    stmt.query_map((game, league, base), |r| {
        Ok(TempPrice {
            combo: Combo { base: base.to_string(), mod_template: r.get(0)? },
            price_exalted: r.get(1)?,
            frequency: r.get::<_, i64>(2)?.max(0) as usize,
            source_identity: r.get(3)?,
            priced_at: r.get(4)?,
        })
    })
    .map(|rows| rows.filter_map(Result::ok).collect())
    .unwrap_or_default()
}

pub fn is_combo_priced(conn: &Connection, game: &str, league: &str, combo: &Combo) -> bool {
    conn.query_row(
        "SELECT 1 FROM stashsage_temp_prices WHERE game = ?1 AND league = ?2 AND base = ?3 AND mod_template = ?4",
        (game, league, &combo.base, &combo.mod_template),
        |_| Ok(()),
    )
    .optional()
    .ok()
    .flatten()
    .is_some()
}

// ---- Planeador ---------------------------------------------------------------

/// Um rare a avaliar: base + textos de mods (com rolls) + o texto do item a
/// enviar ao `/predict`.
#[derive(Debug, Clone, PartialEq)]
pub struct RareInput {
    pub base: String,
    pub mod_texts: Vec<String>,
    pub item_text: String,
}

fn value_text(v: &serde_json::Value) -> Option<String> {
    match v {
        serde_json::Value::String(s) => Some(s.clone()),
        serde_json::Value::Object(o) => o.get("description").and_then(|d| d.as_str()).map(String::from),
        _ => None,
    }
    .filter(|s| !s.trim().is_empty())
}

/// Texto no formato do clipboard do jogo, para o `/predict`.
pub fn build_item_text(item_class: Option<&str>, name: &str, base: &str, ilvl: u32, implicits: &[String], explicits: &[String]) -> String {
    let mut out = String::new();
    if let Some(c) = item_class.filter(|c| !c.is_empty()) {
        out.push_str(&format!("Item Class: {c}\n"));
    }
    out.push_str("Rarity: Rare\n");
    if !name.trim().is_empty() && name.trim() != base.trim() {
        out.push_str(&format!("{}\n", name.trim()));
    }
    out.push_str(&format!("{}\n", base.trim()));
    if ilvl > 0 {
        out.push_str(&format!("--------\nItem Level: {ilvl}\n"));
    }
    for section in [implicits, explicits] {
        if !section.is_empty() {
            out.push_str("--------\n");
            for m in section {
                out.push_str(m.trim());
                out.push('\n');
            }
        }
    }
    out.trim_end().to_string()
}

impl RareInput {
    /// Só rares (frameType 2). Mods = `StashItem::plain_mod_texts` (sem
    /// markup), os mesmos que `wealth::sale_value` usa para achar o preço.
    pub fn from_stash(item: &StashItem) -> Option<Self> {
        if item.frame_type != 2 {
            return None;
        }
        let base = item.base_type.as_deref().filter(|s| !s.is_empty()).unwrap_or(&item.type_line).to_string();
        // Sem markup da GGG e com «Item Class:», como o clipboard do jogo (o
        // `/predict` recusa texto sem classe).
        let plain = |v: &serde_json::Value| value_text(v).map(|t| crate::tree_jewels::strip_poe_markup(&t));
        let implicits: Vec<String> = item.implicit_mods.iter().filter_map(plain).collect();
        let explicits: Vec<String> = item.explicit_mods.iter().filter_map(plain).collect();
        let class = item.item_class();
        Some(Self {
            item_text: build_item_text(class.as_deref(), &item.name, &base, item.ilvl, &implicits, &explicits),
            base,
            mod_texts: item.plain_mod_texts(),
        })
    }

    fn norm_base(&self) -> String {
        self.base.trim().to_lowercase()
    }

    fn templates(&self) -> Vec<String> {
        mod_templates(&self.mod_texts)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ComboStat {
    pub combo: Combo,
    /// Nº de items (distintos) com esta base + este mod.
    pub frequency: usize,
    /// Índices dos items (na ordem da entrada).
    pub items: Vec<usize>,
}

/// Conta as combinações (base, template de mod) e ordena: mais frequente
/// primeiro; empate → base e template por ordem alfabética (determinístico).
pub fn count_combos(items: &[RareInput]) -> Vec<ComboStat> {
    let mut map: HashMap<Combo, Vec<usize>> = HashMap::new();
    for (i, it) in items.iter().enumerate() {
        let base = it.norm_base();
        if base.is_empty() {
            continue;
        }
        // `mod_templates` já tira repetidos: um item conta 1x por combinação.
        for t in it.templates() {
            map.entry(Combo { base: base.clone(), mod_template: t }).or_default().push(i);
        }
    }
    let mut out: Vec<ComboStat> = map
        .into_iter()
        .map(|(combo, items)| ComboStat { frequency: items.len(), combo, items })
        .collect();
    out.sort_by(|a, b| b.frequency.cmp(&a.frequency).then_with(|| a.combo.cmp(&b.combo)));
    out
}

/// Representante de uma combinação: o item com MENOS mods distintos (o mais
/// próximo de "base + esse mod", menos ruído dos outros mods); empate → o
/// primeiro na entrada.
pub fn pick_representative(stat: &ComboStat, items: &[RareInput]) -> usize {
    *stat
        .items
        .iter()
        .min_by_key(|&&i| (items[i].templates().len(), i))
        .expect("ComboStat sem items")
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlannedRequest {
    pub identity: String,
    pub item_index: usize,
    pub item_text: String,
    /// Combinações que este pedido vai cotar (com a frequência de cada uma).
    /// Pode ser mais do que uma quando o mesmo item representa várias.
    pub combos: Vec<(Combo, usize)>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Plan {
    /// Pedidos à rede, por ordem (≤ orçamento ≤ 30).
    pub requests: Vec<PlannedRequest>,
    /// Combinações cujo representante já tem previsão em cache: cotam-se sem
    /// rede. (combo, frequência, identidade, preço exalted)
    pub from_cache: Vec<(Combo, usize, String, f64)>,
    /// Combinações que já tinham preço temporário.
    pub already_priced: usize,
    /// Combinações cujo representante deu `no_model` antes.
    pub no_model: usize,
    /// Combinações que ficaram para a janela seguinte (orçamento esgotado).
    pub deferred: usize,
}

/// Planeia os pedidos de uma janela. `budget` é limitado a 30.
/// `already_priced(combo)` e `cached(identity)` vêm da BD (ou de testes).
pub fn plan_requests(
    items: &[RareInput],
    game: &str,
    budget: usize,
    already_priced: &dyn Fn(&Combo) -> bool,
    cached: &dyn Fn(&str) -> Option<CachedPrediction>,
) -> Plan {
    let budget = budget.min(MAX_REQUESTS_PER_WINDOW);
    let mut plan = Plan::default();
    let mut by_identity: HashMap<String, usize> = HashMap::new();
    for stat in count_combos(items) {
        if already_priced(&stat.combo) {
            plan.already_priced += 1;
            continue;
        }
        let rep = pick_representative(&stat, items);
        let identity = identity_for_rare(game, &items[rep].base, &items[rep].mod_texts);
        match cached(&identity) {
            Some(CachedPrediction::Price(p)) => {
                plan.from_cache.push((stat.combo, stat.frequency, identity, p));
                continue;
            }
            Some(CachedPrediction::NoModel) => {
                plan.no_model += 1;
                continue;
            }
            None => {}
        }
        if let Some(&ri) = by_identity.get(&identity) {
            // O mesmo item já vai ser pedido: um pedido cota as duas.
            plan.requests[ri].combos.push((stat.combo, stat.frequency));
        } else if plan.requests.len() < budget {
            by_identity.insert(identity.clone(), plan.requests.len());
            plan.requests.push(PlannedRequest {
                identity,
                item_index: rep,
                item_text: items[rep].item_text.clone(),
                combos: vec![(stat.combo, stat.frequency)],
            });
        } else {
            plan.deferred += 1;
        }
    }
    plan
}

/// Plano com a BD (cache de previsões + preços temporários já gravados).
pub fn plan_from_db(conn: &Connection, game: &str, league: &str, items: &[RareInput], budget: usize) -> Plan {
    plan_requests(
        items,
        game,
        budget,
        &|c| is_combo_priced(conn, game, league, c),
        &|id| lookup_prediction(conn, game, id, league),
    )
}

/// Corre os pedidos do plano, respeitando o limitador. Pára no primeiro 429
/// (bloqueia o limitador pelo `Retry-After`) ou quando a janela esgota.
/// Devolve (índice do pedido, resultado) só dos que saíram.
pub async fn execute_plan(
    client: &StashSageClient,
    league: &str,
    limiter: &mut RateLimiter,
    plan: &Plan,
) -> Vec<(usize, Result<Prediction, ApiError>)> {
    let mut out = vec![];
    for (i, req) in plan.requests.iter().enumerate() {
        if !limiter.try_acquire(Instant::now()) {
            break;
        }
        let res = client.predict(&req.item_text, league).await;
        let stop = matches!(res, Err(ApiError::RateLimited { .. }));
        if let Err(ApiError::RateLimited { retry_after }) = &res {
            limiter.block_for(Instant::now(), *retry_after);
        }
        out.push((i, res));
        if stop {
            break;
        }
    }
    out
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct RecordSummary {
    pub priced_combos: usize,
    pub no_model: usize,
    pub errors: Vec<String>,
}

/// Grava o resultado: previsão na cache (por identidade + liga) e preço
/// temporário em cada combinação que o representante cobria. `no_model` fica
/// na cache SEM preço (para não repetir o pedido) e não marca combinação.
pub fn record_results(
    conn: &Connection,
    game: &str,
    league: &str,
    plan: &Plan,
    results: &[(usize, Result<Prediction, ApiError>)],
    now_unix: i64,
) -> Result<RecordSummary, String> {
    let mut sum = RecordSummary::default();
    for (combo, freq, identity, price) in &plan.from_cache {
        save_temp_price(
            conn,
            game,
            league,
            &TempPrice {
                combo: combo.clone(),
                price_exalted: *price,
                frequency: *freq,
                source_identity: identity.clone(),
                priced_at: now_unix,
            },
        )?;
        sum.priced_combos += 1;
    }
    for (ri, res) in results {
        let Some(req) = plan.requests.get(*ri) else { continue };
        match res {
            Ok(pred) => {
                save_prediction(conn, game, &req.identity, league, CachedPrediction::Price(pred.price_exalted), now_unix)?;
                for (combo, freq) in &req.combos {
                    save_temp_price(
                        conn,
                        game,
                        league,
                        &TempPrice {
                            combo: combo.clone(),
                            price_exalted: pred.price_exalted,
                            frequency: *freq,
                            source_identity: req.identity.clone(),
                            priced_at: now_unix,
                        },
                    )?;
                    sum.priced_combos += 1;
                }
            }
            Err(ApiError::NoModel { .. }) => {
                save_prediction(conn, game, &req.identity, league, CachedPrediction::NoModel, now_unix)?;
                sum.no_model += 1;
            }
            Err(e) => sum.errors.push(e.to_string()),
        }
    }
    Ok(sum)
}

#[derive(Debug)]
pub enum PlanRun {
    /// Sem chave: não se foi à rede.
    NoApiKey,
    Done { plan: Plan, summary: RecordSummary },
}

/// Uma janela completa: planear com a BD, pedir (≤ limitador) e gravar. Sem
/// chave devolve `NoApiKey` sem tocar na rede.
pub async fn run_window(
    conn: &Connection,
    client: Option<&StashSageClient>,
    limiter: &mut RateLimiter,
    game: &str,
    league: &str,
    items: &[RareInput],
) -> Result<PlanRun, String> {
    let Some(client) = client else {
        return Ok(PlanRun::NoApiKey);
    };
    let plan = plan_from_db(conn, game, league, items, limiter.remaining(Instant::now()));
    let results = execute_plan(client, league, limiter, &plan).await;
    let summary = record_results(conn, game, league, &plan, &results, now_unix())?;
    Ok(PlanRun::Done { plan, summary })
}

fn now_unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

// ---- Resolução ---------------------------------------------------------------

/// REGRA quando um item tem várias combinações já cotadas: NÃO se somam os
/// preços temporários (cada um é o preço de um item inteiro, que já inclui a
/// base e os outros mods). Fica UM só: o da combinação mais frequente; em
/// empate, o mais recente (`priced_at` maior); se ainda empatar, o template
/// por ordem alfabética, para ser determinístico.
pub fn choose_temp_price(candidates: Vec<TempPrice>) -> Option<TempPrice> {
    candidates.into_iter().max_by(|a, b| {
        a.frequency
            .cmp(&b.frequency)
            .then(a.priced_at.cmp(&b.priced_at))
            .then_with(|| b.combo.mod_template.cmp(&a.combo.mod_template))
    })
}

/// Preço temporário de um rare (exalted), escolhido por `choose_temp_price`.
pub fn temp_price_for_item(conn: &Connection, game: &str, league: &str, base: &str, mod_texts: &[String]) -> Option<TempPrice> {
    let base = base.trim().to_lowercase();
    let templates = mod_templates(mod_texts);
    let candidates = temp_prices_for_base(conn, game, league, &base)
        .into_iter()
        .filter(|tp| templates.binary_search(&tp.combo.mod_template).is_ok())
        .collect();
    choose_temp_price(candidates)
}

#[derive(Debug, Clone, PartialEq)]
pub enum RareValue {
    /// Price-check guardado (`valuation::price_checks`) — ganha sempre.
    Stored { chaos: f64 },
    /// Preço temporário do StashSage pela combinação escolhida.
    Temporary { exalted: f64, combo: Combo },
}

/// Valor de um rare cruzando as duas fontes: price-check guardado primeiro,
/// depois o preço temporário. Não substitui `value_for_sale` (por agora).
pub fn rare_value(conn: &Connection, game: &str, league: &str, base: &str, mod_texts: &[String]) -> Option<RareValue> {
    let identity = identity_for_rare(game, base, mod_texts);
    if let Some(chaos) = lookup_price_check(conn, game, &identity) {
        return Some(RareValue::Stored { chaos });
    }
    temp_price_for_item(conn, game, league, base, mod_texts)
        .map(|tp| RareValue::Temporary { exalted: tp.price_exalted, combo: tp.combo })
}

// ---- Liga GGG → liga StashSage ----------------------------------------------

/// "Runes of Aldur" → "runes-of-aldur" (forma dos ids do `/leagues`).
pub fn league_slug(ggg_league: &str) -> String {
    let mut out = String::new();
    for c in ggg_league.trim().chars() {
        if c.is_alphanumeric() {
            out.extend(c.to_lowercase());
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    out.trim_end_matches('-').to_string()
}

/// Liga do StashSage para a liga GGG activa, se o `/leagues` a tiver (por id
/// ou nome). Sem correspondência (Standard, ligas sem modelo) → None.
pub fn match_league(ggg_league: &str, known: &Leagues) -> Option<String> {
    let want = league_slug(ggg_league);
    if want.is_empty() {
        return None;
    }
    known
        .leagues
        .iter()
        .find(|l| league_slug(&l.id) == want || l.name.as_deref().is_some_and(|n| league_slug(n) == want))
        .map(|l| l.id.clone())
}

/// Só PoE2 tem modelos no StashSage; PoE1 nunca vai lá.
pub fn game_supported(game: &str) -> bool {
    game == "poe2"
}

// ---- Planeador em background -------------------------------------------------

/// Limitador do StashSage partilhado no processo (30 / 60 s).
pub fn shared_limiter() -> &'static tokio::sync::Mutex<RateLimiter> {
    static L: std::sync::OnceLock<tokio::sync::Mutex<RateLimiter>> = std::sync::OnceLock::new();
    L.get_or_init(|| tokio::sync::Mutex::new(RateLimiter::default()))
}

#[derive(Debug, Clone, PartialEq)]
pub enum BackgroundOutcome {
    /// PoE1 (ou outro jogo sem modelos): não se foi à rede.
    Unsupported,
    /// Sem chave: não se foi à rede.
    NoApiKey,
    /// A liga activa não tem modelo no StashSage.
    NoLeague,
    /// Terminou: quantas combinações ficaram com preço temporário.
    Done { priced_combos: usize },
}

/// Corre janelas do planeador (`run_window`) até não haver mais combinações
/// por cotar, esperando pelo limitador entre janelas. `on_window` é chamado
/// depois de cada janela com o nº de combinações cotadas nela (para a UI
/// voltar a avaliar a tab). Pára num erro que não seja de limite.
pub async fn price_rares_background(
    conn: &Connection,
    client: Option<&StashSageClient>,
    game: &str,
    stashsage_league: Option<&str>,
    items: &[RareInput],
    mut on_window: impl FnMut(usize),
) -> Result<BackgroundOutcome, String> {
    if !game_supported(game) {
        return Ok(BackgroundOutcome::Unsupported);
    }
    let Some(client) = client else {
        return Ok(BackgroundOutcome::NoApiKey);
    };
    let Some(league) = stashsage_league else {
        return Ok(BackgroundOutcome::NoLeague);
    };
    let mut total = 0usize;
    loop {
        // Espera até a janela ter lugar.
        loop {
            let free = shared_limiter().lock().await.remaining(Instant::now());
            if free > 0 {
                break;
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
        let run = {
            let mut lim = shared_limiter().lock().await;
            run_window(conn, Some(client), &mut lim, game, league, items).await?
        };
        let PlanRun::Done { plan, summary } = run else {
            return Ok(BackgroundOutcome::NoApiKey);
        };
        total += summary.priced_combos;
        on_window(summary.priced_combos);
        let rate_limited = summary.errors.iter().any(|e| e.starts_with("rate limited"));
        if !summary.errors.is_empty() && !rate_limited {
            return Err(summary.errors.join("; "));
        }
        if plan.requests.is_empty() && plan.deferred == 0 {
            return Ok(BackgroundOutcome::Done { priced_combos: total });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rare(base: &str, mods: &[&str]) -> RareInput {
        let mods: Vec<String> = mods.iter().map(|s| s.to_string()).collect();
        RareInput { item_text: build_item_text(None, "", base, 80, &[], &mods), base: base.into(), mod_texts: mods }
    }

    fn mem_db() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        crate::db::migrate(&c).unwrap();
        c
    }

    fn combo(base: &str, t: &str) -> Combo {
        Combo { base: base.into(), mod_template: t.into() }
    }

    fn none_priced(_: &Combo) -> bool {
        false
    }
    fn none_cached(_: &str) -> Option<CachedPrediction> {
        None
    }

    #[test]
    fn groups_by_base_and_mod_most_common_first() {
        let items = vec![
            rare("Lapis Amulet", &["+30 to maximum Life", "+20% to Fire Resistance"]),
            rare("Lapis Amulet", &["+45 to maximum Life"]),
            rare("Gold Ring", &["+50 to maximum Life", "+12% to Fire Resistance"]),
            rare("Lapis Amulet", &["+12 to maximum Life", "+31% to Fire Resistance", "+5 to Spirit"]),
            // Rolls diferentes do mesmo mod no mesmo item contam 1x.
            rare("Lapis Amulet", &["+5 to maximum Life", "+6 to maximum Life"]),
        ];
        let stats = count_combos(&items);
        assert_eq!(stats[0].combo, combo("lapis amulet", "+# to maximum life"));
        assert_eq!(stats[0].frequency, 4);
        assert_eq!(stats[0].items, vec![0, 1, 3, 4]);
        assert_eq!(stats[1].combo, combo("lapis amulet", "+#% to fire resistance"));
        assert_eq!(stats[1].frequency, 2);
        // Base diferente = combinação diferente.
        let ring_life = stats.iter().find(|s| s.combo == combo("gold ring", "+# to maximum life")).unwrap();
        assert_eq!(ring_life.frequency, 1);
        // Ordem não-crescente de frequência.
        assert!(stats.windows(2).all(|w| w[0].frequency >= w[1].frequency));
    }

    #[test]
    fn one_representative_per_combo_fewest_mods() {
        let items = vec![
            rare("Lapis Amulet", &["+30 to maximum Life", "+20% to Fire Resistance", "+5 to Spirit"]),
            rare("Lapis Amulet", &["+45 to maximum Life", "+10% to Cold Resistance"]),
            rare("Lapis Amulet", &["+40 to maximum Life", "+11% to Cold Resistance"]),
        ];
        let stats = count_combos(&items);
        let life = stats.iter().find(|s| s.combo.mod_template == "+# to maximum life").unwrap();
        // 1 e 2 têm 2 mods; empate → o primeiro.
        assert_eq!(pick_representative(life, &items), 1);

        let plan = plan_requests(&items, "poe2", 30, &none_priced, &none_cached);
        // Uma combinação nunca gera dois pedidos.
        let mut seen = std::collections::HashSet::new();
        for r in &plan.requests {
            for (c, _) in &r.combos {
                assert!(seen.insert(c.clone()), "combinação repetida: {c:?}");
            }
        }
        // Items 1 e 2 têm a mesma identidade (rolls ignorados): um pedido só.
        let ids: std::collections::HashSet<_> = plan.requests.iter().map(|r| r.identity.clone()).collect();
        assert_eq!(ids.len(), plan.requests.len());
    }

    #[test]
    fn plan_capped_at_30_per_window() {
        // 40 bases diferentes, cada uma com um mod → 40 combinações/identidades.
        let items: Vec<RareInput> = (0..40).map(|i| rare(&format!("Base {i}"), &["+10 to maximum Life"])).collect();
        let plan = plan_requests(&items, "poe2", 100, &none_priced, &none_cached);
        assert_eq!(plan.requests.len(), MAX_REQUESTS_PER_WINDOW);
        assert_eq!(plan.deferred, 10);

        let plan = plan_requests(&items, "poe2", 7, &none_priced, &none_cached);
        assert_eq!(plan.requests.len(), 7);

        let mut lim = RateLimiter::default();
        let t0 = Instant::now();
        let ok = (0..45).filter(|_| lim.try_acquire(t0)).count();
        assert_eq!(ok, 30);
        assert_eq!(lim.remaining(t0 + Duration::from_secs(59)), 0);
        assert_eq!(lim.remaining(t0 + Duration::from_secs(60)), 30);
    }

    #[test]
    fn rate_limiter_respects_retry_after() {
        let mut lim = RateLimiter::default();
        let t0 = Instant::now();
        lim.block_for(t0, parse_retry_after(Some("17")));
        assert!(!lim.try_acquire(t0 + Duration::from_secs(16)));
        assert!(lim.try_acquire(t0 + Duration::from_secs(17)));
        assert_eq!(parse_retry_after(None), WINDOW);
        assert_eq!(parse_retry_after(Some("lixo")), WINDOW);
        assert_eq!(
            parse_predict_response(429, Some("5"), ""),
            Err(ApiError::RateLimited { retry_after: Duration::from_secs(5) })
        );
    }

    #[test]
    fn several_temp_prices_are_not_summed() {
        let a = TempPrice {
            combo: combo("lapis amulet", "+# to maximum life"),
            price_exalted: 145.0,
            frequency: 9,
            source_identity: "a".into(),
            priced_at: 100,
        };
        let b = TempPrice {
            combo: combo("lapis amulet", "+# to spirit"),
            price_exalted: 300.0,
            frequency: 3,
            source_identity: "b".into(),
            priced_at: 200,
        };
        // Mais frequente ganha, mesmo sendo mais antigo e mais barato.
        let chosen = choose_temp_price(vec![a.clone(), b.clone()]).unwrap();
        assert_eq!(chosen.price_exalted, 145.0);
        // Empate na frequência → mais recente.
        let b2 = TempPrice { frequency: 9, ..b.clone() };
        assert_eq!(choose_temp_price(vec![a.clone(), b2]).unwrap().price_exalted, 300.0);

        // Pela BD: item com as duas combinações cotadas fica com UM preço.
        let conn = mem_db();
        save_temp_price(&conn, "poe2", "forbidden-rites", &a).unwrap();
        save_temp_price(&conn, "poe2", "forbidden-rites", &b).unwrap();
        let mods = vec!["+70 to maximum Life".to_string(), "+40 to Spirit".to_string(), "+9% to Cold Resistance".to_string()];
        let tp = temp_price_for_item(&conn, "poe2", "forbidden-rites", "Lapis Amulet", &mods).unwrap();
        assert_eq!(tp.price_exalted, 145.0);
        assert_ne!(tp.price_exalted, 445.0);
        // Outra liga → nada.
        assert!(temp_price_for_item(&conn, "poe2", "runes-of-aldur", "Lapis Amulet", &mods).is_none());
    }

    #[test]
    fn importance_is_not_currency() {
        let json = r##"[
          {"category":"amulet","segment":null,"model_type":"XGB","r2":0.5,"use_scaler":true,
           "features":[{"name":"# to maximum life","importance":0.6},{"name":"# to spirit","importance":0.4}]},
          {"category":"boots","segment":"ar_only","model_type":"XGB","r2":0.4,
           "features":[{"name":"#% increased movement speed","importance":1.0}]}
        ]"##;
        let models = parse_importance_index("forbidden-rites", json).unwrap();
        assert_eq!(models.len(), 2);
        let sum: f64 = models[0].features.iter().map(|(_, i)| i.relative()).sum();
        assert!((sum - 1.0).abs() < 1e-9, "importância é relativa (~1 por modelo)");
        assert_eq!(models[1].key.segment.as_deref(), Some("ar_only"));

        // Os nossos pesos começam iguais à importância, mas são nossos.
        let mut w = OurWeights::from_importance(&models);
        let key = ModelKey::new("forbidden-rites", "amulet", None);
        assert_eq!(w.get(&key, "# to maximum life"), Some(0.6));
        w.set(&key, "# to maximum life", 2.0);
        assert_eq!(w.get(&key, "# to maximum life"), Some(2.0));
        assert_eq!(models[0].features[0].1.relative(), 0.6, "a importância publicada fica intacta");
        let back = OurWeights::from_json(&w.to_json()).unwrap();
        assert_eq!(back.get(&key, "# to maximum life"), Some(2.0));

        // Ter importância/pesos carregados não dá preço a nenhum item.
        let conn = mem_db();
        let mods = vec!["+70 to maximum Life".to_string(), "+40 to Spirit".to_string()];
        assert!(rare_value(&conn, "poe2", "forbidden-rites", "Lapis Amulet", &mods).is_none());
    }

    #[test]
    fn stored_price_check_beats_temporary() {
        use crate::price_check::parser::{ModLine, ParsedItem};
        let conn = mem_db();
        let mods = vec!["+70 to maximum Life".to_string(), "+40 to Spirit".to_string()];
        save_temp_price(
            &conn,
            "poe2",
            "forbidden-rites",
            &TempPrice {
                combo: combo("lapis amulet", "+# to maximum life"),
                price_exalted: 145.0,
                frequency: 5,
                source_identity: "x".into(),
                priced_at: 1,
            },
        )
        .unwrap();
        assert!(matches!(
            rare_value(&conn, "poe2", "forbidden-rites", "Lapis Amulet", &mods),
            Some(RareValue::Temporary { exalted, .. }) if exalted == 145.0
        ));

        let parsed = ParsedItem {
            item_class: "Amulets".into(),
            rarity: "Rare".into(),
            name: "Doom Charm".into(),
            base_type: Some("Lapis Amulet".into()),
            mods: ["+65 to maximum Life", "+35 to Spirit"]
                .iter()
                .map(|t| ModLine { text: (*t).into(), stat_id: None, value: None, group: None, is_implicit: false })
                .collect(),
            ..Default::default()
        };
        crate::account::valuation::save_price_check(&conn, "poe2", &parsed, 12.0, "manual").unwrap();
        assert_eq!(
            rare_value(&conn, "poe2", "forbidden-rites", "Lapis Amulet", &mods),
            Some(RareValue::Stored { chaos: 12.0 })
        );
    }

    #[test]
    fn plan_skips_priced_and_uses_cache_and_records() {
        let conn = mem_db();
        let items = vec![
            rare("Lapis Amulet", &["+30 to maximum Life"]),
            rare("Lapis Amulet", &["+45 to maximum Life", "+5 to Spirit"]),
            rare("Gold Ring", &["+10% to Cold Resistance"]),
        ];
        let plan = plan_from_db(&conn, "poe2", "forbidden-rites", &items, 30);
        assert_eq!(plan.requests[0].combos[0].0, combo("lapis amulet", "+# to maximum life"));
        assert_eq!(plan.requests[0].item_index, 0);

        // Simula as respostas (sem rede): 1.º ok, ring no_model.
        let results: Vec<(usize, Result<Prediction, ApiError>)> = plan
            .requests
            .iter()
            .enumerate()
            .map(|(i, r)| {
                let res = if r.item_index == 2 {
                    Err(ApiError::NoModel { category: Some("ring".into()), segment: None })
                } else {
                    Ok(Prediction { price_exalted: 100.0 + i as f64, mods: vec![] })
                };
                (i, res)
            })
            .collect();
        let sum = record_results(&conn, "poe2", "forbidden-rites", &plan, &results, 1000).unwrap();
        assert_eq!(sum.no_model, 1);
        // no_model não marca preço.
        assert!(temp_price_for_item(&conn, "poe2", "forbidden-rites", "Gold Ring", &items[2].mod_texts).is_none());
        // O item 1 (sem pedido próprio) herda o preço temporário da vida.
        let tp = temp_price_for_item(&conn, "poe2", "forbidden-rites", "Lapis Amulet", &items[1].mod_texts).unwrap();
        assert_eq!(tp.combo.mod_template, "+# to maximum life");

        // 2.ª janela: nada para pedir (cotado ou no_model em cache).
        let plan2 = plan_from_db(&conn, "poe2", "forbidden-rites", &items, 30);
        assert!(plan2.requests.is_empty());
        assert_eq!(plan2.no_model, 1);
    }

    #[test]
    fn parses_predict_and_no_model() {
        let ok = r##"{"xgb":{"predictions":{"xgb":145.2}},"target_item":{"mods":[{"pattern":"# to maximum life","value":70,"display":"+70 to maximum Life"}]},"knn":[]}"##;
        let p = parse_predict_response(200, None, ok).unwrap();
        assert_eq!(p.price_exalted, 145.2);
        assert_eq!(p.mods[0].pattern, "# to maximum life");

        let nm = r#"{"error":"no_model","category":"boots","segment":null}"#;
        assert_eq!(
            parse_predict_response(404, None, nm),
            Err(ApiError::NoModel { category: Some("boots".into()), segment: None })
        );
        let nm2 = r#"{"detail":{"error":"no_model","category":"boots"}}"#;
        assert!(matches!(parse_predict_response(404, None, nm2), Err(ApiError::NoModel { .. })));
        assert!(matches!(parse_predict_response(200, None, "not json"), Err(ApiError::Parse(_))));
        assert!(matches!(parse_predict_response(200, None, r#"{"xgb":{}}"#), Err(ApiError::Parse(_))));
        assert!(matches!(parse_predict_response(500, None, "boom"), Err(ApiError::Http { status: 500, .. })));

        let l = parse_leagues_response(
            200,
            None,
            r#"{"default":"forbidden-rites","leagues":[{"id":"forbidden-rites","name":"Forbidden Rites"},{"id":"runes-of-aldur","name":"Runes of Aldur"}]}"#,
        )
        .unwrap();
        assert_eq!(l.default.as_deref(), Some("forbidden-rites"));
        assert_eq!(l.leagues.len(), 2);
    }

    #[test]
    fn api_key_sources_and_no_key_means_no_network() {
        assert_eq!(key_from_sources(Some("  abc \n".into()), &[]), Some("abc".into()));
        assert_eq!(key_from_sources(Some("".into()), &[PathBuf::from("/nao/existe")]), None);
        let client = StashSageClient::new(reqwest::Client::new(), "segredo".into());
        assert!(!format!("{client:?}").contains("segredo"));

        let conn = mem_db();
        let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();
        let items = vec![rare("Lapis Amulet", &["+30 to maximum Life"])];
        let mut lim = RateLimiter::default();
        let r = rt.block_on(run_window(&conn, None, &mut lim, "poe2", "forbidden-rites", &items)).unwrap();
        assert!(matches!(r, PlanRun::NoApiKey));
        assert_eq!(lim.remaining(Instant::now()), 30, "sem chave não gasta pedidos");
    }

    /// Lê os índices locais (briefs/, fora do git) se existirem.
    #[test]
    fn local_importance_indexes_parse_if_present() {
        for (league, f) in [
            ("forbidden-rites", "stashsage_forbidden_rites_feature_importances_index.json"),
            ("runes-of-aldur", "stashsage_runes_of_aldur_feature_importances_index.json"),
        ] {
            let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../briefs").join(f);
            if !p.exists() {
                continue;
            }
            let models = load_importance_file(league, &p).unwrap();
            assert!(!models.is_empty());
            for m in &models {
                let s: f64 = m.features.iter().map(|(_, i)| i.relative()).sum();
                assert!((s - 1.0).abs() < 0.05, "{:?} soma {s}", m.key);
            }
            assert!(models.iter().any(|m| m.key.category == "boots" && m.key.segment.is_some()));
        }
    }

    #[test]
    fn league_slug_matches_published_ids() {
        assert_eq!(league_slug("Runes of Aldur"), "runes-of-aldur");
        assert_eq!(league_slug("  Forbidden  Rites "), "forbidden-rites");
        let known = Leagues {
            default: None,
            leagues: vec![
                LeagueInfo { id: "forbidden-rites".into(), name: None },
                LeagueInfo { id: "runes-of-aldur".into(), name: Some("Runes of Aldur".into()) },
            ],
        };
        assert_eq!(match_league("Runes of Aldur", &known).as_deref(), Some("runes-of-aldur"));
        assert_eq!(match_league("Forbidden Rites", &known).as_deref(), Some("forbidden-rites"));
        assert_eq!(match_league("Standard", &known), None);
    }

    #[tokio::test]
    async fn poe1_never_uses_stashsage() {
        let conn = mem_db();
        // Mesmo com cliente (chave falsa) e liga: PoE1 não sai para a rede.
        let client = StashSageClient::new(reqwest::Client::new(), "fake".into());
        let items = vec![rare("Gold Ring", &["+50 to maximum Life"])];
        let out = price_rares_background(&conn, Some(&client), "poe1", Some("runes-of-aldur"), &items, |_| {})
            .await
            .unwrap();
        assert_eq!(out, BackgroundOutcome::Unsupported);
    }

    #[tokio::test]
    async fn poe2_without_key_or_league_stays_offline() {
        let conn = mem_db();
        let items = vec![rare("Gold Ring", &["+50 to maximum Life"])];
        let out = price_rares_background(&conn, None, "poe2", Some("runes-of-aldur"), &items, |_| {}).await.unwrap();
        assert_eq!(out, BackgroundOutcome::NoApiKey);
        let client = StashSageClient::new(reqwest::Client::new(), "fake".into());
        let out = price_rares_background(&conn, Some(&client), "poe2", None, &items, |_| {}).await.unwrap();
        assert_eq!(out, BackgroundOutcome::NoLeague);
    }
}
