// Dados "da conta" (OAuth) — Stash Overview (M7), ver SPEC.md. Login PKCE +
// stash da liga ativa. Wealth (M8) e preços agregados (M9) vêm depois disto.
pub mod character;
pub mod character_link;
pub mod oauth;
pub mod pob_import;
pub mod pricing;
pub mod stash;

use rusqlite::OptionalExtension;
use tauri::{AppHandle, Manager};

use crate::db::DbState;

pub(crate) const API_BASE: &str = "https://api.pathofexile.com";
// GGG exige este formato pro User-Agent das apps OAuth registadas — valor
// confirmado no pedido submetido (ver SPEC.md "Autenticação oficial").
pub(crate) const OAUTH_USER_AGENT: &str = "OAuth exilepanel/1.0.0 (contact: fabio.rod@outlook.pt)";

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct AccountProfile {
    pub name: String,
    #[serde(default)]
    pub realm: Option<String>,
}

#[tauri::command]
pub async fn account_login(app: AppHandle) -> Result<AccountProfile, String> {
    oauth::login(&app).await
}

#[tauri::command]
pub fn account_logout(app: AppHandle) -> Result<(), String> {
    oauth::logout(&app)
}

// Chamado ao abrir a tab Stashes — não dispara o browser, só olha pro token
// guardado (com refresh silencioso se tiver expirado); `None` = user precisa
// clicar "Ligar conta" (account_login).
#[tauri::command]
pub async fn account_status(app: AppHandle) -> Result<Option<AccountProfile>, String> {
    oauth::status(&app).await
}

#[tauri::command]
pub async fn list_stash_tabs(app: AppHandle) -> Result<Vec<stash::StashTab>, String> {
    let access_token = oauth::access_token(&app).await?;
    let state = app.state::<crate::price_check::PriceCheckState>();
    let client = state.http_client();
    let league = state.league.lock().unwrap().clone();
    stash::list_tabs(&client, &access_token, &league).await
}

// Chamado quando o user clica numa tab — a listagem (list_stash_tabs) não
// traz `items` das tabs grandes, só o id/nome; os items vêm daqui.
#[tauri::command]
pub async fn get_stash_tab(app: AppHandle, id: String) -> Result<stash::StashTab, String> {
    let access_token = oauth::access_token(&app).await?;
    let state = app.state::<crate::price_check::PriceCheckState>();
    let client = state.http_client();
    let league = state.league.lock().unwrap().clone();
    stash::get_tab(&client, &access_token, &league, &id).await
}

#[derive(serde::Serialize)]
pub struct PricedStashTabResult {
    pub tab: stash::StashTab,
    pub primary_currency: String,
}

// Igual a `get_stash_tab`, mas tenta preço best-effort em cada item — primeiro
// contra a Currency Exchange (`pricing::primary_value_of`, type_line depois
// base_type), depois contra o item-overview do poe.ninja
// (`pricing::priced_value`, uniques/cluster jewels/gems/maps por nome — ver
// SPEC.md) — usado pela navegação normal de tabs (as que NÃO são
// currency-exchange dedicado, ver `EXCHANGE_STASH_TYPES`). Ainda assim
// muitos rares/items obscuros ficam sem preço (sem listings suficientes no
// poe.ninja, ou dataset não cobre a variante exata) — pedido do user: "os
// items que não vão pra cima, dar o valor conforme, o item base isso existe
// no poe.ninja pode ser uma boa pra já".
#[tauri::command]
pub async fn get_priced_stash_tab(
    app: AppHandle,
    id: String,
) -> Result<PricedStashTabResult, String> {
    let access_token = oauth::access_token(&app).await?;
    let state = app.state::<crate::price_check::PriceCheckState>();
    let client = state.http_client();
    let league = state.league.lock().unwrap().clone();
    let game = state.game.lock().unwrap().clone();

    let mut tab = stash::get_tab(&client, &access_token, &league, &id).await?;
    let (exchange_prices, primary_currency, _secondary) =
        pricing::fetch_prices(&client, &league, &game).await?;
    let (item_prices, base_type_prices) =
        pricing::fetch_item_prices(&client, &league, &game).await?;
    let ds = pricing::dataset(&game);
    if let Some(items) = tab.items.as_mut() {
        for item in items.iter_mut() {
            item.value =
                pricing::priced_value(item, &exchange_prices, &item_prices, &base_type_prices, ds);
        }
    }

    Ok(PricedStashTabResult {
        tab,
        primary_currency,
    })
}

// Soma o valor de todas as tabs de tipos "currency-exchange" (ver
// `pricing::EXCHANGE_STASH_TYPES` — currency, fragments, essences, div
// cards, delirium, oils, ultimatum, breach splinters, expedition, ritual,
// delve, não só "CurrencyStash") — escopo pedido pelo user: "todos os
// items que possam ser trade pelo Currency Exchange contam como currency".
// Fica dentro do rate limit real da GGG pro account:stashes (~30
// pedidos/300s) porque só lê tabs desses tipos, não as ~250 duma conta
// inteira. poe.ninja tem economia PoE1 e PoE2 (confirmado 2026-09-10,
// `poe.ninja/poe2/api/...`) — mas `/stash` continua PoE1-only na GGG, por
// isso o gate abaixo persiste até isso mudar, não é limitação do preço.
#[tauri::command]
pub async fn get_currency_value(app: AppHandle) -> Result<pricing::CurrencyValueResult, String> {
    let access_token = oauth::access_token(&app).await?;
    let state = app.state::<crate::price_check::PriceCheckState>();
    let client = state.http_client();
    let league = state.league.lock().unwrap().clone();
    let game = state.game.lock().unwrap().clone();
    if game != "poe1" {
        return Err("stash só funciona em PoE1 por agora (API oficial da GGG é PoE1-only, ver SPEC.md M7) — troca o jogo em Settings".into());
    }

    let all_tabs = stash::list_tabs(&client, &access_token, &league).await?;
    let exchange_tabs: Vec<stash::StashTab> = all_tabs
        .into_iter()
        .filter(|t| pricing::EXCHANGE_STASH_TYPES.contains(&t.type_line.as_str()))
        .collect();

    let result =
        pricing::value_exchange_tabs(&client, &access_token, &league, &game, &exchange_tabs)
            .await?;

    // Best-effort: um snapshot falhado (disco cheio, etc) não deve derrubar
    // um cálculo que já correu (custou minutos de rate limit) — só regista.
    let db = app.state::<DbState>();
    if let Err(e) = save_value_snapshot(&db, &game, &league, &result) {
        log::warn!("falha a guardar snapshot de valor da conta: {e}");
    }

    Ok(result)
}

#[derive(serde::Serialize)]
pub struct AccountValueSnapshot {
    pub taken_at: String,
    pub total_primary: f64,
    pub total_secondary: f64,
    pub primary_currency: String,
    pub secondary_currency: String,
}

// Grava o snapshot E o breakdown item-a-item (pedido do user: "não é só
// guardado o valor final? e não o dos items também?") numa transação só —
// ou os dois ficam gravados, ou nenhum (evita um snapshot "órfão" sem
// items se a app fechar a meio, por exemplo).
fn save_value_snapshot(
    db: &DbState,
    game: &str,
    league: &str,
    result: &pricing::CurrencyValueResult,
) -> Result<(), String> {
    let mut conn = db.0.lock().unwrap();
    let tx = conn.transaction().map_err(|e| e.to_string())?;

    tx.execute(
        "INSERT INTO account_value_snapshots
            (game, league, total_primary, total_secondary, primary_currency, secondary_currency)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        rusqlite::params![
            game,
            league,
            result.total_primary,
            result.total_secondary,
            result.primary_currency,
            result.secondary_currency,
        ],
    )
    .map_err(|e| e.to_string())?;
    let snapshot_id = tx.last_insert_rowid();

    for item in &result.items {
        tx.execute(
            "INSERT INTO account_value_snapshot_items
                (snapshot_id, name, icon, quantity, unit_value, total_value)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            rusqlite::params![
                snapshot_id,
                item.name,
                item.icon,
                item.quantity,
                item.unit_value,
                item.total_value
            ],
        )
        .map_err(|e| e.to_string())?;
    }

    tx.commit().map_err(|e| e.to_string())
}

// Histórico de valor da conta pra liga/jogo ativos (settings) — alimenta o
// gráfico "evolução do valor da conta" na tab Stashes (pedido do user
// 2026-09-11) e dá pra mostrar o último valor conhecido ao abrir a tab sem
// forçar recálculo (que bate na trade API/poe.ninja/GGG, pode levar
// minutos). Ordenado do mais antigo pro mais recente (ordem de gráfico).
#[tauri::command]
pub fn get_value_history(app: AppHandle) -> Result<Vec<AccountValueSnapshot>, String> {
    let state = app.state::<crate::price_check::PriceCheckState>();
    let league = state.league.lock().unwrap().clone();
    let game = state.game.lock().unwrap().clone();

    let db = app.state::<DbState>();
    let conn = db.0.lock().unwrap();
    let mut stmt = conn
        .prepare(
            "SELECT taken_at, total_primary, total_secondary, primary_currency, secondary_currency
             FROM account_value_snapshots
             WHERE game = ?1 AND league = ?2
             ORDER BY taken_at ASC",
        )
        .map_err(|e| e.to_string())?;

    let rows = stmt
        .query_map(rusqlite::params![game, league], |row| {
            Ok(AccountValueSnapshot {
                taken_at: row.get(0)?,
                total_primary: row.get(1)?,
                total_secondary: row.get(2)?,
                primary_currency: row.get(3)?,
                secondary_currency: row.get(4)?,
            })
        })
        .map_err(|e| e.to_string())?;

    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

#[derive(serde::Serialize)]
pub struct CachedSnapshot {
    pub taken_at: String,
    pub total_primary: f64,
    pub total_secondary: f64,
    pub primary_currency: String,
    pub secondary_currency: String,
    pub items: Vec<pricing::PricedItem>,
}

// Snapshot mais recente + o breakdown item-a-item guardado com ele — dá pra
// mostrar o mesmo detalhe de `get_currency_value` (não só o total) ao abrir
// a tab, sem forçar recálculo. `None` se ainda não houver nenhum cálculo
// guardado pra esta liga/jogo (user ainda não clicou "Calcular" nenhuma
// vez).
#[tauri::command]
pub fn get_latest_snapshot(app: AppHandle) -> Result<Option<CachedSnapshot>, String> {
    let state = app.state::<crate::price_check::PriceCheckState>();
    let league = state.league.lock().unwrap().clone();
    let game = state.game.lock().unwrap().clone();

    let db = app.state::<DbState>();
    let conn = db.0.lock().unwrap();

    let snapshot = conn
        .query_row(
            "SELECT id, taken_at, total_primary, total_secondary, primary_currency, secondary_currency
             FROM account_value_snapshots
             WHERE game = ?1 AND league = ?2
             ORDER BY taken_at DESC
             LIMIT 1",
            rusqlite::params![game, league],
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, f64>(2)?,
                    row.get::<_, f64>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(5)?,
                ))
            },
        )
        .optional()
        .map_err(|e| e.to_string())?;

    let Some((
        snapshot_id,
        taken_at,
        total_primary,
        total_secondary,
        primary_currency,
        secondary_currency,
    )) = snapshot
    else {
        return Ok(None);
    };

    let mut stmt = conn
        .prepare(
            "SELECT name, icon, quantity, unit_value, total_value
             FROM account_value_snapshot_items
             WHERE snapshot_id = ?1
             ORDER BY total_value DESC",
        )
        .map_err(|e| e.to_string())?;
    let items = stmt
        .query_map(rusqlite::params![snapshot_id], |row| {
            Ok(pricing::PricedItem {
                name: row.get(0)?,
                icon: row.get(1)?,
                quantity: row.get(2)?,
                unit_value: row.get(3)?,
                total_value: row.get(4)?,
            })
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;

    Ok(Some(CachedSnapshot {
        taken_at,
        total_primary,
        total_secondary,
        primary_currency,
        secondary_currency,
        items,
    }))
}

// ---------- Personagens (tab Personagens, 2026-10-18) ----------
//
// Jogo vem do toggle de Settings (`PriceCheckState.game`), como o resto.

fn current_game(app: &AppHandle) -> String {
    app.state::<crate::price_check::PriceCheckState>()
        .game
        .lock()
        .unwrap()
        .clone()
}

// Lista da conta (API) + quando cada uma foi importada pra BD local.
#[tauri::command]
pub async fn list_account_characters(
    app: AppHandle,
) -> Result<Vec<character::CharacterSummary>, String> {
    let access_token = oauth::access_token(&app).await?;
    let client = app
        .state::<crate::price_check::PriceCheckState>()
        .http_client();
    let game = current_game(&app);
    let mut list = character::list_characters(&client, &access_token, &game).await?;
    let db = app.state::<DbState>();
    let conn = db.0.lock().unwrap();
    for c in list.iter_mut() {
        c.imported_at = character::imported_at(&conn, &game, &c.name)?;
    }
    Ok(list)
}

// Busca a personagem completa à GGG e guarda o snapshot.
#[tauri::command]
pub async fn import_character(
    app: AppHandle,
    name: String,
) -> Result<character::SavedCharacter, String> {
    let access_token = oauth::access_token(&app).await?;
    let client = app
        .state::<crate::price_check::PriceCheckState>()
        .http_client();
    let game = current_game(&app);
    let data = character::fetch_character(&client, &access_token, &game, &name).await?;
    let db = app.state::<DbState>();
    {
        let conn = db.0.lock().unwrap();
        character::save_character(&conn, &game, &data)?;
    }
    // Liga logo às tabelas da Calculator. Sem dados de jogo (Admin sem stat
    // lines, sem pacote) não é fatal: o snapshot fica e o "Religar" refaz.
    let link_error = crate::gamedata::link_saved_character(&app, &game, &name).err();
    if let Some(e) = &link_error {
        log::warn!("personagem {name} importada mas não ligada: {e}");
    }
    let conn = db.0.lock().unwrap();
    let mut saved = character::load_character(&conn, &game, &name)?
        .ok_or_else(|| "personagem não ficou guardada".to_string())?;
    saved.link_error = link_error;
    Ok(saved)
}

#[derive(serde::Serialize)]
pub struct PobImport {
    pub game: String,
    pub saved: character::SavedCharacter,
    // Avisos da conversão (items sem base conhecida, jewels sem socket...).
    pub notes: Vec<String>,
}

// Build do Path of Building (código de partilha ou XML) → guardada como
// personagem do jogo da build, com a Configuração dela, e ligada logo.
#[tauri::command(async)]
pub fn import_pob_build(app: AppHandle, code: String, name: String) -> Result<PobImport, String> {
    let name = name.trim().to_string();
    if name.is_empty() {
        return Err("dá um nome à build".into());
    }
    let xml = pob_import::decode(&code)?;
    let mut build = crate::gamedata::with_game_db(&app, |conn| pob_import::convert(&xml, conn, &name))?;
    let db = app.state::<DbState>();
    {
        let conn = db.0.lock().unwrap();
        pob_import::fill_icons(&conn, &build.game, &mut build.data);
        // Código original, pra o CLI (`exilepanel-cli sync`) reimportar.
        build.data["pobCode"] = serde_json::Value::String(code.trim().to_string());
        character::save_character(&conn, &build.game, &build.data)?;
        conn.execute(
            "INSERT INTO character_config (game, character, input) VALUES (?1, ?2, ?3)
             ON CONFLICT(game, character) DO UPDATE SET input = excluded.input",
            (&build.game, &name, serde_json::Value::Object(build.config.clone()).to_string()),
        )
        .map_err(|e| e.to_string())?;
    }
    let link_error = crate::gamedata::link_saved_character(&app, &build.game, &name).err();
    let conn = db.0.lock().unwrap();
    let mut saved = character::load_character(&conn, &build.game, &name)?
        .ok_or_else(|| "build não ficou guardada".to_string())?;
    saved.link_error = link_error;
    Ok(PobImport { game: build.game, saved, notes: build.notes })
}

// Refaz as tabelas ligadas de uma personagem (depois de atualizar o Admin).
// async: corre fora da thread principal (senão congela a janela).
#[tauri::command(async)]
pub fn relink_character(
    app: AppHandle,
    name: String,
) -> Result<character_link::LinkReport, String> {
    let game = current_game(&app);
    crate::gamedata::link_saved_character(&app, &game, &name)
}

#[derive(serde::Serialize)]
pub struct RelinkAll {
    pub linked: usize,
    pub errors: Vec<String>,
}

// async: corre fora da thread principal (senão congela a janela).
#[tauri::command(async)]
pub fn relink_all_characters(app: AppHandle) -> Result<RelinkAll, String> {
    let game = current_game(&app);
    let names: Vec<String> = {
        let db = app.state::<DbState>();
        let conn = db.0.lock().unwrap();
        character::list_saved(&conn, &game)?
            .into_iter()
            .map(|c| c.name)
            .collect()
    };
    let mut out = RelinkAll {
        linked: 0,
        errors: vec![],
    };
    for n in names {
        match crate::gamedata::link_saved_character(&app, &game, &n) {
            Ok(_) => out.linked += 1,
            Err(e) => out.errors.push(format!("{n}: {e}")),
        }
    }
    Ok(out)
}

#[tauri::command]
pub fn get_character_link_status(
    app: AppHandle,
    name: String,
) -> Result<Option<character_link::LinkStatus>, String> {
    let game = current_game(&app);
    let db = app.state::<DbState>();
    let conn = db.0.lock().unwrap();
    character_link::link_status(&conn, &game, &name)
}

#[tauri::command]
pub fn list_saved_characters(app: AppHandle) -> Result<Vec<character::CharacterSummary>, String> {
    let game = current_game(&app);
    let db = app.state::<DbState>();
    let conn = db.0.lock().unwrap();
    character::list_saved(&conn, &game)
}

// async: corre fora da thread principal (senão congela a janela).
#[tauri::command(async)]
pub fn get_saved_character(
    app: AppHandle,
    name: String,
) -> Result<Option<character::SavedCharacter>, String> {
    let game = current_game(&app);
    let db = app.state::<DbState>();
    let conn = db.0.lock().unwrap();
    character::load_character(&conn, &game, &name)
}

#[tauri::command]
pub fn delete_saved_character(app: AppHandle, name: String) -> Result<(), String> {
    let game = current_game(&app);
    let db = app.state::<DbState>();
    let conn = db.0.lock().unwrap();
    character::delete_character(&conn, &game, &name)
}
