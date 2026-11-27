// Client da stash API oficial (OAuth) — GET /stash/{league} (lista) e
// GET /stash/{league}/{id} (detalhe com items). Formato de request/response
// ainda por confirmar num teste real (ver SPEC.md "Autenticação oficial",
// nota "confirmar formato exato quando client_id sair aprovado") — shape dos
// campos aqui espelha reference/sidekick-src/.../Sidekick.Apis.Poe.Account/Stash
// (StashTab/StashTabResult/StashTabListResult), que é a mesma API oficial.
use super::{API_BASE, OAUTH_USER_AGENT};
use serde::{Deserialize, Serialize};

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

#[derive(Debug, Serialize, Deserialize, Default)]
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

#[derive(Debug, Serialize, Deserialize)]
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

#[derive(Debug, Serialize, Deserialize, Default)]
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
    let resp = auth_headers(client.get(&url), access_token)
        .send()
        .await
        .map_err(|e| format!("lista de stash falhou: {e}"))?;

    if resp.status() == reqwest::StatusCode::TOO_MANY_REQUESTS {
        let wait = resp
            .headers()
            .get("Retry-After")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("?")
            .to_string();
        return Err(format!(
            "lista de stash: limite de pedidos da GGG atingido, tenta daqui a {wait}s"
        ));
    }
    if !resp.status().is_success() {
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        return Err(format!("lista de stash falhou ({status}): {body}"));
    }

    let parsed: StashListResponse = resp
        .json()
        .await
        .map_err(|e| format!("resposta da lista de stash inválida: {e}"))?;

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
    let resp = auth_headers(client.get(&url), access_token)
        .send()
        .await
        .map_err(|e| format!("detalhe da stash falhou: {e}"))?;

    if resp.status() == reqwest::StatusCode::TOO_MANY_REQUESTS {
        let wait = resp
            .headers()
            .get("Retry-After")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("?")
            .to_string();
        return Err(format!(
            "detalhe da stash: limite de pedidos da GGG atingido, tenta daqui a {wait}s"
        ));
    }
    if !resp.status().is_success() {
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        return Err(format!("detalhe da stash falhou ({status}): {body}"));
    }

    let parsed: StashDetailResponse = resp
        .json()
        .await
        .map_err(|e| format!("resposta do detalhe da stash inválida: {e}"))?;
    Ok(parsed.stash)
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
}
