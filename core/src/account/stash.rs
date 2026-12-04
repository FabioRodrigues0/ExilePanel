// Client da stash API oficial (OAuth) — GET /stash/{league} (lista) e
// GET /stash/{league}/{id} (detalhe com items). Formato de request/response
// ainda por confirmar num teste real (ver SPEC.md "Autenticação oficial",
// nota "confirmar formato exato quando client_id sair aprovado") — shape dos
// campos aqui espelha reference/sidekick-src/.../Sidekick.Apis.Poe.Account/Stash
// (StashTab/StashTabResult/StashTabListResult), que é a mesma API oficial.
use super::ggg_limit::{stash_limiter, RawResponse};
use super::{API_BASE, OAUTH_USER_AGENT};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime};

// `rename(deserialize = ...)` só troca a chave de ENTRADA (JSON camelCase
// da GGG) — a SAÍDA pro frontend fica no nome do campo (snake_case), mesma
// convenção do resto da app (ver ParsedItem/ModLine em parser.rs, sem rename
// nenhum, e quick-check.js a ler `base_type`/`item_level` diretamente).
// Sockets do item (PoE1): cor + grupo de link.
// `sColour`: "R" (rubi/Str), "G" (esmeralda/Dex), "B" (safira/Int),
// "W" (branco/Wilderstrike), "A" (Abyss), "DV" (Delve/Resonator).
// `group`: sockets com o mesmo group estão linked.
#[derive(Debug, Serialize, Deserialize, Clone, Default)]
pub struct StashSocket {
    #[serde(rename = "sColour", default)]
    pub s_colour: String,
    #[serde(default)]
    pub group: u32,
}

#[derive(Debug, Serialize, Deserialize, Default, Clone)]
pub struct StashItem {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub name: String,
    #[serde(rename(deserialize = "typeLine"), default)]
    pub type_line: String,
    #[serde(rename(deserialize = "baseType"), default)]
    pub base_type: Option<String>,
    #[serde(default)]
    pub identified: bool,
    #[serde(default)]
    pub ilvl: u32,
    // frameType: 0 normal, 1 magic, 2 rare, 3 unique, 4 gem, 5 currency,
    // 6 divination card, 8 prophecy, 9 relic — a UI mapeia isto pra cor.
    #[serde(rename(deserialize = "frameType"), default)]
    pub frame_type: u8,
    #[serde(default)]
    pub corrupted: bool,
    #[serde(rename(deserialize = "stackSize"), default)]
    pub stack_size: Option<u32>,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub note: Option<String>,
    // Nunca vem da GGG — preenchido à parte por `pricing::primary_value_of`
    // quando `get_priced_stash_tab` (account/mod.rs) pede preço best-effort
    // pra items de tabs normais (não currency-exchange), pedido do user.
    #[serde(default, skip_deserializing)]
    pub value: Option<f64>,
    // Fonte do preço do `value` (sell-finder M8): "stored" (price-check
    // guardado), "ninja" (poe.ninja), "weights" (estimativa por pesos de mod).
    // Nunca vem da GGG.
    #[serde(default, skip_deserializing)]
    pub value_source: Option<String>,
    // Mods vêm como array de OBJETOS `{"description": "..."}` OU de strings
    // (varia por campo/versão) — desserializados como Value cru p/ `mod_texts`
    // extrair o texto sem rebentar (ver `error decoding response body` antigo).
    // Usados pelo sell-finder (pesos por mod) e p/ a identidade do item.
    #[serde(rename(deserialize = "explicitMods"), default)]
    pub explicit_mods: Vec<serde_json::Value>,
    #[serde(rename(deserialize = "implicitMods"), default)]
    pub implicit_mods: Vec<serde_json::Value>,
    #[serde(rename(deserialize = "runeMods"), default)]
    pub rune_mods: Vec<serde_json::Value>,
    #[serde(rename(deserialize = "enchantMods"), default)]
    pub enchant_mods: Vec<serde_json::Value>,
    // Sockets (PoE1): array de `{"sColour": "R", "group": 0}` — a mesma
    // estrutura que `socketsHtml` em poe-item.js usa para desenhar sockets
    // e links. Só existe em PoE1 (PoE2 não tem sockets linked).
    #[serde(default)]
    pub sockets: Vec<StashSocket>,
    // Propriedades do item (`{"name": "Ring", "values": []}`, …). Em PoE2 a
    // primeira sem valores é a classe do item (ver `item_class`).
    #[serde(default)]
    pub properties: Vec<serde_json::Value>,
    // implicitMods/explicitMods vêm como array de OBJETOS (`{"description":
    // "..."}`) ou strings — desserializados como Value cru p/ `mod_texts`
    // extrair o texto sem rebentar. Usados pelo sell-finder e pelo painel de
    // upgrades (tooltip do item na tab Personagens).
}

impl StashItem {
    // Texto de todos os mods explícitos+implícitos+runa+enchant, seja o JSON
    // objeto (`{"description": "..."}`) ou string crua. Uma `description`
    // multi-linha ("A\nB") parte-se em linhas. Vazio p/ items sem mods.
    pub fn mod_texts(&self) -> Vec<String> {
        let mut out = vec![];
        for arr in [
            &self.explicit_mods,
            &self.implicit_mods,
            &self.rune_mods,
            &self.enchant_mods,
        ] {
            for v in arr {
                let text = match v {
                    serde_json::Value::String(s) => s.clone(),
                    serde_json::Value::Object(o) => o
                        .get("description")
                        .and_then(|d| d.as_str())
                        .unwrap_or_default()
                        .to_string(),
                    _ => String::new(),
                };
                for line in text.split('\n').map(str::trim).filter(|l| !l.is_empty()) {
                    out.push(line.to_string());
                }
            }
        }
        out
    }

    /// `mod_texts` sem o markup da GGG (`[EnergyShield|Energy Shield]` →
    /// `Energy Shield`), como o texto do clipboard do jogo.
    pub fn plain_mod_texts(&self) -> Vec<String> {
        self.mod_texts()
            .iter()
            .map(|t| crate::tree_jewels::strip_poe_markup(t))
            .collect()
    }

    /// Classe do item no formato do clipboard ("Rings", "Helmets", "Body
    /// Armours"), a partir da 1ª propriedade sem valores (PoE2: "Ring",
    /// "[Talisman]", "Helmet"). None se não houver.
    pub fn item_class(&self) -> Option<String> {
        let p = self.properties.first()?;
        let has_values = p.get("values").and_then(|v| v.as_array()).is_some_and(|a| !a.is_empty());
        if has_values {
            return None;
        }
        let name = crate::tree_jewels::strip_poe_markup(p.get("name")?.as_str()?);
        let name = name.trim();
        (!name.is_empty()).then(|| pluralize_class(name))
    }

    /// Sockets agrupados por link (cor por socket), nº total de sockets e nº
    /// de links do maior grupo — a partir do array `sockets` (PoE1). Mesma
    /// forma que `ParsedItem` usa, p/ dar ao trade search / delta. PoE2 não
    /// tem sockets linked → tudo vazio/0.
    pub fn socket_info(&self) -> (Vec<Vec<String>>, u32, u32) {
        if self.sockets.is_empty() {
            return (vec![], 0, 0);
        }
        // Grupos preservam a ordem de aparição (group id cresce 0,1,2…).
        let mut groups: Vec<(u32, Vec<String>)> = vec![];
        for s in &self.sockets {
            match groups.iter_mut().find(|(g, _)| *g == s.group) {
                Some((_, cols)) => cols.push(s.s_colour.clone()),
                None => groups.push((s.group, vec![s.s_colour.clone()])),
            }
        }
        let socket_count = self.sockets.len() as u32;
        let link_count = groups.iter().map(|(_, c)| c.len()).max().unwrap_or(0) as u32;
        let socket_groups = groups.into_iter().map(|(_, c)| c).collect();
        (socket_groups, socket_count, link_count)
    }
}

/// "Ring" → "Rings", "Body Armour" → "Body Armours", "Quarterstaff" →
/// "Quarterstaves", "Focus" → "Foci"; "Boots"/"Gloves" ficam.
pub fn pluralize_class(singular: &str) -> String {
    let s = singular.trim();
    if let Some(pre) = s.strip_suffix("Staff") {
        return format!("{pre}Staves");
    }
    if let Some(pre) = s.strip_suffix("staff") {
        return format!("{pre}staves");
    }
    if s.ends_with("Focus") {
        return format!("{}Foci", &s[..s.len() - 5]);
    }
    if s.ends_with('s') {
        return s.to_string();
    }
    format!("{s}s")
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct StashTab {
    pub id: String,
    #[serde(default)]
    pub parent: Option<String>,
    pub name: String,
    #[serde(rename(deserialize = "type"), default)]
    pub type_line: String,
    #[serde(default)]
    pub children: Option<Vec<StashTab>>,
    #[serde(default)]
    pub items: Option<Vec<StashItem>>,
    // Cor real da tab (hex sem `#`, ex. "888888") — confirmado 2026-09-11
    // com curl direto contra `/stash/{league}` real (todos os 22 tabs da
    // conta do user tinham `metadata.colour`, incluindo tipos especiais tipo
    // QuadStash/CurrencyStash, não só Folder). Usado como swatch visual pra
    // identificar a tab na lista (pedido do user: "a identificação da stash
    // tab... deve vir também um icon dessa tab") — a GGG não manda ícone
    // nenhum por tab, só esta cor, que é literalmente a cor que a tab tem
    // no jogo.
    #[serde(default)]
    pub metadata: Option<StashTabMetadata>,
}

#[derive(Debug, Serialize, Deserialize, Default, Clone)]
pub struct StashTabMetadata {
    #[serde(default)]
    pub colour: Option<String>,
}

#[derive(Deserialize)]
struct StashListResponse {
    stashes: Vec<StashTab>,
}

#[derive(Deserialize)]
struct StashDetailResponse {
    stash: StashTab,
}

// "Folder" é só um agrupador visual, não uma tab de verdade — achata pra só
// devolver tabs reais (mesma lógica do Sidekick, StashService.FlattenStashTabs).
fn flatten(tabs: Vec<StashTab>, out: &mut Vec<StashTab>) {
    for mut tab in tabs {
        let children = tab.children.take();
        if tab.type_line != "Folder" {
            out.push(tab);
        }
        if let Some(children) = children {
            flatten(children, out);
        }
    }
}

fn auth_headers(req: reqwest::RequestBuilder, access_token: &str) -> reqwest::RequestBuilder {
    req.header("User-Agent", OAUTH_USER_AGENT)
        .header("Authorization", format!("Bearer {access_token}"))
}

/// GET autenticado à API de stash pelo limitador partilhado
/// (`ggg_limit::stash_limiter`): espera o que os cabeçalhos X-Rate-Limit-*
/// mandam e, num 429, espera o Retry-After e tenta de novo.
async fn limited_get(
    client: &reqwest::Client,
    access_token: &str,
    url: &str,
) -> Result<RawResponse, String> {
    stash_limiter()
        .run(|| async {
            let resp = auth_headers(client.get(url), access_token)
                .send()
                .await
                .map_err(|e| e.without_url().to_string())?;
            let status = resp.status().as_u16();
            let headers = resp
                .headers()
                .iter()
                .filter_map(|(k, v)| Some((k.as_str().to_string(), v.to_str().ok()?.to_string())))
                .collect();
            let body = resp.text().await.unwrap_or_default();
            Ok(RawResponse { status, headers, body })
        })
        .await
}

pub async fn list_tabs(
    client: &reqwest::Client,
    access_token: &str,
    league: &str,
) -> Result<Vec<StashTab>, String> {
    // Sem segmento de realm — confirmado contra reference/sidekick-src/.../
    // Clients/AccountApiClient.cs + StashService.cs, que chamam
    // `stash/{league}` sem "poe2" nenhum a meio. Já tentámos path (`/poe2/`,
    // deu 404 "Resource not found" — rota não existe) e query (`?realm=poe2`,
    // devolveu o MESMO erro "League not found" de antes, sem efeito nenhum
    // observável) — não é problema de realm, é o nome da liga em si que a
    // GGG não reconhece. Ver `access_token`/`league` no chamador
    // (`account/mod.rs::list_stash_tabs`) antes de mexer aqui outra vez.
    let url = format!("{API_BASE}/stash/{}", urlencoding::encode(league));
    let resp = limited_get(client, access_token, &url)
        .await
        .map_err(|e| format!("stash list failed: {e}"))?;
    if !(200..300).contains(&resp.status) {
        return Err(format!("stash list failed ({}): {}", resp.status, resp.body));
    }
    let parsed: StashListResponse = serde_json::from_str(&resp.body)
        .map_err(|e| format!("invalid stash list response: {e}"))?;

    let mut out = Vec::new();
    flatten(parsed.stashes, &mut out);
    Ok(out)
}

pub async fn get_tab(
    client: &reqwest::Client,
    access_token: &str,
    league: &str,
    id: &str,
) -> Result<StashTab, String> {
    let url = format!(
        "{API_BASE}/stash/{}/{}",
        urlencoding::encode(league),
        urlencoding::encode(id)
    );
    let resp = limited_get(client, access_token, &url)
        .await
        .map_err(|e| format!("stash detail failed: {e}"))?;
    if !(200..300).contains(&resp.status) {
        return Err(format!("stash detail failed ({}): {}", resp.status, resp.body));
    }
    let parsed: StashDetailResponse = serde_json::from_str(&resp.body)
        .map_err(|e| format!("invalid stash detail response: {e}"))?;
    Ok(parsed.stash)
}

// ---- Cache das tabs (partilhada por Stashes, valor da conta e upgrades) ----

/// Idade máxima para reaproveitar uma tab já pedida sem voltar à GGG.
pub const TAB_CACHE_TTL: Duration = Duration::from_secs(10 * 60);

#[derive(Default)]
pub struct TabCache {
    /// (jogo, liga, id da tab) → (quando chegou, tab).
    tabs: HashMap<(String, String, String), (SystemTime, StashTab)>,
}

impl TabCache {
    fn key(game: &str, league: &str, id: &str) -> (String, String, String) {
        (game.to_string(), league.to_string(), id.to_string())
    }

    /// Tab em cache com menos de `max_age`, e a sua idade.
    pub fn get(&self, game: &str, league: &str, id: &str, max_age: Duration, now: SystemTime) -> Option<(StashTab, Duration)> {
        let (at, tab) = self.tabs.get(&Self::key(game, league, id))?;
        let age = now.duration_since(*at).unwrap_or_default();
        (age < max_age).then(|| (tab.clone(), age))
    }

    pub fn put(&mut self, game: &str, league: &str, tab: StashTab, now: SystemTime) {
        self.tabs.insert(Self::key(game, league, &tab.id), (now, tab));
    }
}

pub fn tab_cache() -> &'static Mutex<TabCache> {
    static C: OnceLock<Mutex<TabCache>> = OnceLock::new();
    C.get_or_init(Default::default)
}

/// Tab vinda da cache ou da GGG, com a idade do conteúdo.
pub struct FetchedTab {
    pub tab: StashTab,
    pub age: Duration,
    pub from_cache: bool,
}

/// Cache primeiro (menos de `max_age`), senão pede pelo limitador e guarda.
/// `fetch` faz o pedido real (injectável nos testes).
pub async fn cached_tab_with<F, Fut>(
    cache: &Mutex<TabCache>,
    game: &str,
    league: &str,
    id: &str,
    max_age: Duration,
    fetch: F,
) -> Result<FetchedTab, String>
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = Result<StashTab, String>>,
{
    let hit = cache
        .lock()
        .ok()
        .and_then(|c| c.get(game, league, id, max_age, SystemTime::now()));
    if let Some((tab, age)) = hit {
        return Ok(FetchedTab { tab, age, from_cache: true });
    }
    let tab = fetch().await?;
    if let Ok(mut c) = cache.lock() {
        c.put(game, league, tab.clone(), SystemTime::now());
    }
    Ok(FetchedTab { tab, age: Duration::ZERO, from_cache: false })
}

/// `get_tab` com a cache do processo (por jogo + liga + id).
pub async fn get_tab_cached(
    client: &reqwest::Client,
    access_token: &str,
    game: &str,
    league: &str,
    id: &str,
    max_age: Duration,
) -> Result<FetchedTab, String> {
    cached_tab_with(tab_cache(), game, league, id, max_age, || {
        get_tab(client, access_token, league, id)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tab(id: &str, type_line: &str, children: Option<Vec<StashTab>>) -> StashTab {
        StashTab {
            id: id.to_string(),
            parent: None,
            name: id.to_string(),
            type_line: type_line.to_string(),
            children,
            items: None,
            metadata: None,
        }
    }

    #[test]
    fn deserializes_camel_case_stash_list_response() {
        let raw = r#"{
            "stashes": [
                {"id": "a", "name": "A", "type": "PremiumStash"},
                {"id": "b", "name": "B", "type": "CurrencyStash", "items": [
                    {"name": "", "typeLine": "Chaos Orb", "baseType": "Chaos Orb", "stackSize": 12, "frameType": 5}
                ]}
            ]
        }"#;
        let parsed: StashListResponse = serde_json::from_str(raw).unwrap();
        assert_eq!(parsed.stashes.len(), 2);
        let currency_tab = &parsed.stashes[1];
        let item = &currency_tab.items.as_ref().unwrap()[0];
        assert_eq!(item.type_line, "Chaos Orb");
        assert_eq!(item.stack_size, Some(12));
        assert_eq!(item.frame_type, 5);
    }

    // Regressão: JSON real da GGG (capturado 2026-09-10 contra uma tab de
    // Fragments real) tem explicitMods/implicitMods como array de OBJETOS
    // (`{"description": "..."}`), não array de strings — isto partia o
    // deserialize inteiro da tab com "error decoding response body" antes
    // de tirarmos esses campos do struct (serde ignora chaves não mapeadas).
    #[test]
    fn ignores_mod_objects_ggg_sends_instead_of_strings() {
        let raw = r#"{
            "stash": {
                "id": "a", "name": "A", "type": "FragmentStash",
                "items": [
                    {
                        "name": "", "typeLine": "Sacrifice Fragment", "baseType": "Sacrifice Fragment",
                        "ilvl": 0, "frameType": 5,
                        "explicitMods": [{"description": "Area contains an additional Legion Encounter"}],
                        "implicitMods": [{"description": "Some implicit", "flags": {"crafted": true}}]
                    }
                ]
            }
        }"#;
        let parsed: StashDetailResponse = serde_json::from_str(raw).unwrap();
        let item = &parsed.stash.items.unwrap()[0];
        assert_eq!(item.type_line, "Sacrifice Fragment");
    }

    #[test]
    fn flatten_drops_folders_but_keeps_their_children() {
        let tabs = vec![
            tab("premium", "PremiumStash", None),
            tab(
                "folder",
                "Folder",
                Some(vec![
                    tab("nested-a", "CurrencyStash", None),
                    tab("nested-b", "EssenceStash", None),
                ]),
            ),
        ];
        let mut out = Vec::new();
        flatten(tabs, &mut out);
        let ids: Vec<&str> = out.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, vec!["premium", "nested-a", "nested-b"]);
    }

    #[tokio::test]
    async fn cache_avoids_repeated_request() {
        let cache = Mutex::new(TabCache::default());
        let calls = std::sync::atomic::AtomicUsize::new(0);
        let fetch = || async {
            calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(tab("t1", "PremiumStash", None))
        };
        let a = cached_tab_with(&cache, "poe1", "Std", "t1", TAB_CACHE_TTL, fetch).await.unwrap();
        assert!(!a.from_cache);
        let b = cached_tab_with(&cache, "poe1", "Std", "t1", TAB_CACHE_TTL, fetch).await.unwrap();
        assert!(b.from_cache);
        assert_eq!(b.tab.id, "t1");
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
        // Outro jogo / outra liga = outra entrada.
        cached_tab_with(&cache, "poe2", "Std", "t1", TAB_CACHE_TTL, fetch).await.unwrap();
        cached_tab_with(&cache, "poe1", "Other", "t1", TAB_CACHE_TTL, fetch).await.unwrap();
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 3);
    }

    #[test]
    fn cache_expires_after_max_age() {
        let mut c = TabCache::default();
        let t0 = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
        c.put("poe1", "Std", tab("t1", "PremiumStash", None), t0);
        let (_, age) = c.get("poe1", "Std", "t1", TAB_CACHE_TTL, t0 + Duration::from_secs(30)).unwrap();
        assert_eq!(age, Duration::from_secs(30));
        assert!(c.get("poe1", "Std", "t1", TAB_CACHE_TTL, t0 + TAB_CACHE_TTL).is_none());
    }

    #[test]
    fn item_class_and_plain_mods_like_clipboard() {
        let raw = r#"{
            "name": "Doom Loop", "typeLine": "Sapphire Ring", "baseType": "Sapphire Ring", "frameType": 2,
            "properties": [{"name": "Ring", "values": []}],
            "explicitMods": ["+53 to maximum [EnergyShield|Energy Shield]", "+12 to maximum Life"]
        }"#;
        let it: StashItem = serde_json::from_str(raw).unwrap();
        assert_eq!(it.item_class().as_deref(), Some("Rings"));
        assert_eq!(it.plain_mod_texts(), vec!["+53 to maximum Energy Shield", "+12 to maximum Life"]);
        assert_eq!(pluralize_class("Helmet"), "Helmets");
        assert_eq!(pluralize_class("Body Armour"), "Body Armours");
        assert_eq!(pluralize_class("Boots"), "Boots");
        assert_eq!(pluralize_class("Quarterstaff"), "Quarterstaves");
        assert_eq!(pluralize_class("Focus"), "Foci");
        assert_eq!(pluralize_class("Staff"), "Staves");
        // Propriedade com valores (ex. Quality) não é classe.
        let q: StashItem = serde_json::from_str(r#"{"typeLine": "x", "properties": [{"name": "Quality", "values": [["+20%", 1]]}]}"#).unwrap();
        assert_eq!(q.item_class(), None);
    }
}
