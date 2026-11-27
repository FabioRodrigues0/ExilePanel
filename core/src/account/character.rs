// Client da character API oficial (OAuth, scope `account:characters`) —
// GET /character[/<realm>] (lista) e GET /character[/<realm>]/<name>
// (personagem completa: equipment, jewels, passives e, no PoE2, skills).
// Realm: PoE1 PC = sem segmento, PoE2 = `/poe2` (doc oficial, confirmado
// também em reference/pathofbuilding-2-src/src/Classes/PoEAPI.lua:210-219).
//
// A resposta guarda-se CRUA (serde_json::Value) na tabela `characters` (ver
// db.rs): os shapes diferem entre jogos (PoE2 tem `skills` à parte e
// `specialisations`; PoE1 tem as gems dentro de `socketedItems` dos items,
// `hashes_ex`, `mastery_effects`, bandit/pantheon) e o Calculator vai ler
// isto depois — não perder nenhum campo é mais importante que tipar já.
use super::{API_BASE, OAUTH_USER_AGENT};
use rusqlite::{Connection, OptionalExtension};
use serde::Serialize;
use serde_json::Value as JsonValue;

fn realm_segment(game: &str) -> &'static str {
    if game == "poe2" {
        "/poe2"
    } else {
        ""
    }
}

// 429 traz `Retry-After` (segundos) — mensagem clara em vez do body cru.
async fn get_json(
    client: &reqwest::Client,
    access_token: &str,
    url: &str,
    what: &str,
) -> Result<JsonValue, String> {
    let resp = client
        .get(url)
        .header("User-Agent", OAUTH_USER_AGENT)
        .header("Authorization", format!("Bearer {access_token}"))
        .send()
        .await
        .map_err(|e| format!("{what} falhou: {e}"))?;
    let status = resp.status();
    if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
        let wait = resp
            .headers()
            .get("Retry-After")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("?")
            .to_string();
        return Err(format!(
            "{what}: limite de pedidos da GGG atingido, tenta daqui a {wait}s"
        ));
    }
    if !status.is_success() {
        let body = resp.text().await.unwrap_or_default();
        return Err(format!("{what} falhou ({status}): {body}"));
    }
    resp.json()
        .await
        .map_err(|e| format!("resposta de {what} inválida: {e}"))
}

#[derive(Debug, Serialize)]
pub struct CharacterSummary {
    pub name: String,
    pub class: String,
    pub level: u64,
    pub league: Option<String>,
    pub current: bool,
    pub expired: bool,
    // Quando foi importada pra BD local (None = nunca).
    pub imported_at: Option<String>,
}

fn summary_from(c: &JsonValue) -> CharacterSummary {
    CharacterSummary {
        name: c["name"].as_str().unwrap_or_default().to_string(),
        class: c["class"].as_str().unwrap_or_default().to_string(),
        level: c["level"].as_u64().unwrap_or(0),
        league: c["league"].as_str().map(str::to_string),
        current: c["current"].as_bool().unwrap_or(false),
        expired: c["expired"].as_bool().unwrap_or(false),
        imported_at: None,
    }
}

pub async fn list_characters(
    client: &reqwest::Client,
    access_token: &str,
    game: &str,
) -> Result<Vec<CharacterSummary>, String> {
    let url = format!("{API_BASE}/character{}", realm_segment(game));
    let body = get_json(client, access_token, &url, "lista de personagens").await?;
    let list = body["characters"].as_array().cloned().unwrap_or_default();
    Ok(list.iter().map(summary_from).collect())
}

pub async fn fetch_character(
    client: &reqwest::Client,
    access_token: &str,
    game: &str,
    name: &str,
) -> Result<JsonValue, String> {
    let url = format!(
        "{API_BASE}/character{}/{}",
        realm_segment(game),
        urlencoding::encode(name)
    );
    let body = get_json(client, access_token, &url, "personagem").await?;
    match body.get("character") {
        Some(c) if !c.is_null() => Ok(c.clone()),
        _ => Err(format!("personagem '{name}' não encontrada nesta conta")),
    }
}

// Upsert por (game, name) — reimportar substitui o snapshot anterior.
pub fn save_character(conn: &Connection, game: &str, character: &JsonValue) -> Result<(), String> {
    let s = summary_from(character);
    conn.execute(
        r#"INSERT INTO characters (game, name, class, level, league, data, imported_at)
           VALUES (?1, ?2, ?3, ?4, ?5, ?6, datetime('now'))
           ON CONFLICT(game, name) DO UPDATE SET
               class = excluded.class, level = excluded.level, league = excluded.league,
               data = excluded.data, imported_at = excluded.imported_at"#,
        rusqlite::params![
            game,
            s.name,
            s.class,
            s.level as i64,
            s.league,
            character.to_string()
        ],
    )
    .map_err(|e| format!("erro a guardar personagem: {e}"))?;
    Ok(())
}

pub fn imported_at(conn: &Connection, game: &str, name: &str) -> Result<Option<String>, String> {
    conn.query_row(
        "SELECT imported_at FROM characters WHERE game = ?1 AND name = ?2",
        (game, name),
        |r| r.get(0),
    )
    .optional()
    .map_err(|e| e.to_string())
}

#[derive(Debug, Serialize)]
pub struct SavedCharacter {
    pub imported_at: String,
    // JSON cru da GGG (objeto `character`).
    pub data: JsonValue,
    // Só no import: porque é que a ligação aos dados de jogo falhou (o
    // snapshot fica guardado na mesma).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link_error: Option<String>,
}

pub fn load_character(
    conn: &Connection,
    game: &str,
    name: &str,
) -> Result<Option<SavedCharacter>, String> {
    let row: Option<(String, String)> = conn
        .query_row(
            "SELECT imported_at, data FROM characters WHERE game = ?1 AND name = ?2",
            (game, name),
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    row.map(|(imported_at, data)| {
        let data =
            serde_json::from_str(&data).map_err(|e| format!("snapshot guardado inválido: {e}"))?;
        Ok(SavedCharacter {
            imported_at,
            data,
            link_error: None,
        })
    })
    .transpose()
}

// Personagens já importadas (pra mostrar mesmo sem login / sem rede).
pub fn list_saved(conn: &Connection, game: &str) -> Result<Vec<CharacterSummary>, String> {
    let mut stmt = conn
        .prepare("SELECT name, class, level, league, imported_at FROM characters WHERE game = ?1 ORDER BY level DESC, name")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([game], |r| {
            Ok(CharacterSummary {
                name: r.get(0)?,
                class: r.get(1)?,
                level: r.get::<_, i64>(2)? as u64,
                league: r.get(3)?,
                current: false,
                expired: false,
                imported_at: r.get(4)?,
            })
        })
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

/// Uma build na lista do ecrã Builds: identidade + quando foi aberta/importada
/// + se veio de um código PoB (tem `pobCode` no snapshot).
#[derive(Debug, Clone, Serialize)]
pub struct BuildEntry {
    pub name: String,
    pub class: String,
    pub level: u64,
    pub league: Option<String>,
    pub last_opened: Option<String>,
    pub imported_at: Option<String>,
    pub from_pob: bool,
}

/// Builds guardadas, ordenadas pela última abertura (mais recente primeiro;
/// nunca-aberta cai para a ordem de importação). Para o ecrã Builds.
pub fn list_builds(conn: &Connection, game: &str) -> Result<Vec<BuildEntry>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT name, class, level, league, last_opened, imported_at, \
             (data LIKE '%\"pobCode\"%') AS from_pob \
             FROM characters WHERE game = ?1 \
             ORDER BY (last_opened IS NULL), last_opened DESC, imported_at DESC, name",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([game], |r| {
            Ok(BuildEntry {
                name: r.get(0)?,
                class: r.get(1)?,
                level: r.get::<_, i64>(2)? as u64,
                league: r.get(3)?,
                last_opened: r.get(4)?,
                imported_at: r.get(5)?,
                from_pob: r.get::<_, i64>(6)? != 0,
            })
        })
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
}

/// Marca a build como aberta agora (ordena o ecrã Builds + arranque abre a última).
pub fn touch_last_opened(conn: &Connection, game: &str, name: &str) -> Result<(), String> {
    conn.execute(
        "UPDATE characters SET last_opened = datetime('now') WHERE game = ?1 AND name = ?2",
        (game, name),
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// Nome da build aberta mais recentemente (para o arranque saltar para ela).
pub fn most_recent_build(conn: &Connection, game: &str) -> Option<String> {
    conn.query_row(
        "SELECT name FROM characters WHERE game = ?1 AND last_opened IS NOT NULL \
         ORDER BY last_opened DESC LIMIT 1",
        [game],
        |r| r.get::<_, String>(0),
    )
    .ok()
}

pub fn delete_character(conn: &Connection, game: &str, name: &str) -> Result<(), String> {
    super::character_link::clear(conn, game, name)?;
    conn.execute(
        "DELETE FROM character_config WHERE game = ?1 AND character = ?2",
        (game, name),
    )
    .map_err(|e| e.to_string())?;
    conn.execute(
        "DELETE FROM characters WHERE game = ?1 AND name = ?2",
        (game, name),
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn test_conn() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        crate::db::migrate(&conn).unwrap();
        conn
    }

    #[test]
    fn realm_segment_per_game() {
        assert_eq!(realm_segment("poe1"), "");
        assert_eq!(realm_segment("poe2"), "/poe2");
    }

    // Snapshot completo sobrevive ida e volta (nada se perde), reimport
    // substitui, e os jogos não se misturam.
    #[test]
    fn save_load_and_reimport_character() {
        let conn = test_conn();
        let c = json!({
            "name": "Fulano", "class": "Deadeye", "level": 90, "league": "Standard",
            "equipment": [{"inventoryId": "Helm", "name": "X", "typeLine": "Y", "explicitMods": ["+10 to Life"]}],
            "skills": [{"typeLine": "Lightning Arrow", "socketedItems": [{"typeLine": "Pierce", "support": true}]}],
            "passives": {"hashes": [1, 2, 3], "specialisations": {"set1": [4]}}
        });
        save_character(&conn, "poe2", &c).unwrap();
        let saved = load_character(&conn, "poe2", "Fulano").unwrap().unwrap();
        assert_eq!(saved.data, c);
        assert!(load_character(&conn, "poe1", "Fulano").unwrap().is_none());

        let mut c2 = c.clone();
        c2["level"] = json!(91);
        save_character(&conn, "poe2", &c2).unwrap();
        let list = list_saved(&conn, "poe2").unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].level, 91);

        delete_character(&conn, "poe2", "Fulano").unwrap();
        assert!(list_saved(&conn, "poe2").unwrap().is_empty());
    }
}
