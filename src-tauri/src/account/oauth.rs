// Fluxo OAuth PKCE oficial da GGG — portado de
// reference/pathofbuilding-2-src/src/Classes/PoEAPI.lua +
// src/LaunchServer.lua (ver SPEC.md "Autenticação oficial (OAuth)" e memória
// project-oauth-flow-confirmed). Client próprio registado (client_id
// "exilepanel", aprovado pela GGG 2026-09-10) — nunca reusar o "pob" do PoB.
//
// Scope `account:trade` NÃO existe (GGG confirmou por email 2026-09-08, ver
// SPEC.md) — Price Check já funciona sem auth nenhuma (status "securable").
// Este módulo só serve pra Stash Overview (M7): account:characters,
// account:stashes, account:profile.
use super::{AccountProfile, API_BASE, OAUTH_USER_AGENT};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use std::{fs, thread};
use tauri::AppHandle;
use tauri::Manager;

const CLIENT_ID: &str = "exilepanel";
// Registado junto da GGG no pedido OAuth — fixo, ao contrário do PoB que
// tenta portas 49082-49084 (o nosso redirect URI é sempre este).
const REDIRECT_URI: &str = "http://localhost:8080/oauth/callback";
const CALLBACK_PORT: u16 = 8080;
const SCOPES: &[&str] = &["account:profile", "account:characters", "account:stashes"];
const AUTHORIZE_URL: &str = "https://www.pathofexile.com/oauth/authorize";
const TOKEN_URL: &str = "https://www.pathofexile.com/oauth/token";
const CALLBACK_TIMEOUT: Duration = Duration::from_secs(120);
// Margem antes do expires_in real — evita usar um token que expira a meio de
// um pedido em curso.
const EXPIRY_MARGIN_SECS: u64 = 30;

const TOKENS_FILE: &str = "oauth_tokens.json";

#[derive(Debug, Clone, Serialize, Deserialize)]
struct TokenSet {
    access_token: String,
    refresh_token: String,
    expires_at: u64,
    #[serde(default)]
    profile: Option<AccountProfile>,
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    refresh_token: String,
    expires_in: u64,
}

#[derive(Deserialize)]
struct ProfileResponse {
    name: String,
    #[serde(default)]
    realm: Option<String>,
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn tokens_path(app: &AppHandle) -> Result<PathBuf, String> {
    let dir = app
        .path()
        .app_config_dir()
        .map_err(|e| format!("config dir indisponível: {e}"))?;
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir.join(TOKENS_FILE))
}

fn load_tokens(app: &AppHandle) -> Option<TokenSet> {
    let path = tokens_path(app).ok()?;
    let raw = fs::read_to_string(path).ok()?;
    serde_json::from_str(&raw).ok()
}

fn save_tokens(app: &AppHandle, tokens: &TokenSet) -> Result<(), String> {
    let path = tokens_path(app)?;
    let raw = serde_json::to_string_pretty(tokens).map_err(|e| e.to_string())?;
    fs::write(path, raw).map_err(|e| e.to_string())
}

fn clear_tokens(app: &AppHandle) {
    if let Ok(path) = tokens_path(app) {
        let _ = fs::remove_file(path);
    }
}

fn random_url_safe(len: usize) -> String {
    let mut bytes = vec![0u8; len];
    rand::thread_rng().fill_bytes(&mut bytes);
    URL_SAFE_NO_PAD.encode(bytes)
}

fn code_challenge(verifier: &str) -> String {
    let digest = Sha256::digest(verifier.as_bytes());
    URL_SAFE_NO_PAD.encode(digest)
}

fn open_browser(url: &str) -> Result<(), String> {
    // Linux-only (mesma convenção do resto do projeto, ver focus.rs) — abre
    // no browser default do sistema.
    std::process::Command::new("xdg-open")
        .arg(url)
        .spawn()
        .map_err(|e| format!("não consegui abrir o browser (xdg-open): {e}"))?;
    Ok(())
}

struct CallbackResult {
    code: String,
    state: String,
}

enum ConnOutcome {
    // Ligação sem query de OAuth válida (ex.: probe de favicon) — ignora e
    // continua à espera da ligação a sério.
    Ignore,
    Denied(String),
    Success(CallbackResult),
}

// Servidor TCP mínimo, uma ligação de cada vez — mesma ideia do
// LaunchServer.lua do PoB (parse manual da query string do GET), mas sem
// fallback de portas porque o redirect URI registado é fixo.
fn wait_for_callback() -> Result<CallbackResult, String> {
    let listener = TcpListener::bind(("127.0.0.1", CALLBACK_PORT)).map_err(|e| {
        format!(
            "não consegui abrir localhost:{CALLBACK_PORT} pro callback OAuth: {e} \
             (outra instância da app já pode estar à escuta nessa porta)"
        )
    })?;
    listener
        .set_nonblocking(true)
        .map_err(|e| format!("erro a configurar listener: {e}"))?;

    let deadline = Instant::now() + CALLBACK_TIMEOUT;
    loop {
        match listener.accept() {
            Ok((stream, _)) => match handle_connection(stream) {
                ConnOutcome::Success(result) => return Ok(result),
                ConnOutcome::Denied(msg) => return Err(msg),
                ConnOutcome::Ignore => {}
            },
            Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                if Instant::now() >= deadline {
                    return Err("timeout à espera da autorização (120s) — tenta outra vez".into());
                }
                thread::sleep(Duration::from_millis(100));
            }
            Err(e) => return Err(format!("erro a aceitar ligação do callback: {e}")),
        }
    }
}

fn handle_connection(mut stream: TcpStream) -> ConnOutcome {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));

    let mut request_line = String::new();
    {
        let mut reader = BufReader::new(&stream);
        if reader.read_line(&mut request_line).is_err() || request_line.is_empty() {
            return ConnOutcome::Ignore;
        }
    }

    let Some(path) = request_line.split_whitespace().nth(1) else {
        return ConnOutcome::Ignore;
    };
    let query = path.split_once('?').map(|(_, q)| q).unwrap_or("");

    let mut code = None;
    let mut state = None;
    let mut error = None;
    for pair in query.split('&') {
        let Some((k, v)) = pair.split_once('=') else {
            continue;
        };
        let decoded = urlencoding::decode(v)
            .map(|c| c.into_owned())
            .unwrap_or_default();
        match k {
            "code" => code = Some(decoded),
            "state" => state = Some(decoded),
            "error" => error = Some(decoded),
            _ => {}
        }
    }

    let is_success = code.is_some();
    let body = if is_success {
        "<html><body style=\"background:#121212;color:#fff;font-family:sans-serif;text-align:center;padding-top:80px\">\
         <h1>ExilePanel — autenticado</h1><p>Já podes fechar esta janela.</p></body></html>"
    } else {
        "<html><body style=\"background:#121212;color:#fff;font-family:sans-serif;text-align:center;padding-top:80px\">\
         <h1>ExilePanel — falhou</h1><p>Autorização recusada ou inválida, tenta outra vez.</p></body></html>"
    };
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body.len(),
        body
    );
    let _ = stream.write_all(response.as_bytes());
    let _ = stream.flush();

    match (code, state) {
        (Some(code), Some(state)) => ConnOutcome::Success(CallbackResult { code, state }),
        _ => ConnOutcome::Denied(format!(
            "autorização falhou: {}",
            error.unwrap_or_else(|| "resposta OAuth sem code/state".into())
        )),
    }
}

async fn exchange_code(
    client: &reqwest::Client,
    code: &str,
    code_verifier: &str,
) -> Result<TokenResponse, String> {
    let scope = SCOPES.join(" ");
    let params = [
        ("client_id", CLIENT_ID),
        ("grant_type", "authorization_code"),
        ("code", code),
        ("redirect_uri", REDIRECT_URI),
        ("scope", scope.as_str()),
        ("code_verifier", code_verifier),
    ];
    post_token(client, &params).await
}

async fn refresh_token(
    client: &reqwest::Client,
    refresh_token: &str,
) -> Result<TokenResponse, String> {
    let params = [
        ("client_id", CLIENT_ID),
        ("grant_type", "refresh_token"),
        ("refresh_token", refresh_token),
    ];
    post_token(client, &params).await
}

async fn post_token(
    client: &reqwest::Client,
    params: &[(&str, &str)],
) -> Result<TokenResponse, String> {
    let resp = client
        .post(TOKEN_URL)
        .header("User-Agent", OAUTH_USER_AGENT)
        .form(params)
        .send()
        .await
        .map_err(|e| format!("pedido de token falhou: {e}"))?;

    if !resp.status().is_success() {
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        return Err(format!("pedido de token falhou ({status}): {body}"));
    }

    resp.json()
        .await
        .map_err(|e| format!("resposta de token inválida: {e}"))
}

async fn fetch_profile(
    client: &reqwest::Client,
    access_token: &str,
) -> Result<AccountProfile, String> {
    let resp = client
        .get(format!("{API_BASE}/profile"))
        .header("User-Agent", OAUTH_USER_AGENT)
        .header("Authorization", format!("Bearer {access_token}"))
        .send()
        .await
        .map_err(|e| format!("pedido de perfil falhou: {e}"))?;

    if !resp.status().is_success() {
        return Err(format!("pedido de perfil falhou: {}", resp.status()));
    }

    let parsed: ProfileResponse = resp
        .json()
        .await
        .map_err(|e| format!("resposta de perfil inválida: {e}"))?;
    Ok(AccountProfile {
        name: parsed.name,
        realm: parsed.realm,
    })
}

fn http_client(app: &AppHandle) -> reqwest::Client {
    app.state::<crate::price_check::PriceCheckState>()
        .http_client()
}

// Abre o browser do sistema pro authorize, espera o redirect local, troca o
// code por tokens e guarda tudo em disco. Chamado pelo botão "Ligar conta"
// na tab Stashes.
pub async fn login(app: &AppHandle) -> Result<AccountProfile, String> {
    let client = http_client(app);

    let code_verifier = random_url_safe(64);
    let challenge = code_challenge(&code_verifier);
    let expected_state = random_url_safe(16);

    let scope_param = urlencoding::encode(&SCOPES.join(" ")).into_owned();
    let redirect_param = urlencoding::encode(REDIRECT_URI).into_owned();
    let auth_url = format!(
        "{AUTHORIZE_URL}?client_id={CLIENT_ID}&response_type=code&scope={scope_param}&state={expected_state}&code_challenge={challenge}&code_challenge_method=S256&redirect_uri={redirect_param}"
    );

    // Listener tem de estar a ouvir ANTES de abrir o browser — senão perde-se
    // o redirect se o user autorizar rápido demais.
    let listener_task = tauri::async_runtime::spawn_blocking(wait_for_callback);

    open_browser(&auth_url)?;

    let callback = listener_task
        .await
        .map_err(|e| format!("listener OAuth falhou: {e}"))??;

    if callback.state != expected_state {
        return Err("state OAuth não corresponde — autoriza outra vez".into());
    }

    let token_resp = exchange_code(&client, &callback.code, &code_verifier).await?;
    let profile = fetch_profile(&client, &token_resp.access_token).await?;

    let tokens = TokenSet {
        access_token: token_resp.access_token,
        refresh_token: token_resp.refresh_token,
        expires_at: now_secs() + token_resp.expires_in.saturating_sub(EXPIRY_MARGIN_SECS),
        profile: Some(profile.clone()),
    };
    save_tokens(app, &tokens)?;
    Ok(profile)
}

pub fn logout(app: &AppHandle) -> Result<(), String> {
    clear_tokens(app);
    Ok(())
}

// Sem side-effects visíveis pro user — só olha pro token guardado, faz
// refresh silencioso se tiver expirado. `None` cobre "nunca autenticou" e
// "refresh falhou" (sessão morta), ambos pedem o mesmo botão de login.
pub async fn status(app: &AppHandle) -> Result<Option<AccountProfile>, String> {
    let Some(tokens) = load_tokens(app) else {
        return Ok(None);
    };
    if now_secs() < tokens.expires_at {
        return Ok(tokens.profile);
    }
    match access_token(app).await {
        Ok(_) => Ok(load_tokens(app).and_then(|t| t.profile)),
        Err(_) => Ok(None),
    }
}

// Devolve um access_token válido pra qualquer chamada a api.pathofexile.com
// (stash, character), fazendo refresh automático se tiver expirado — chamado
// no início de todos os comandos de stash.
pub async fn access_token(app: &AppHandle) -> Result<String, String> {
    let Some(mut tokens) = load_tokens(app) else {
        return Err("sem sessão ligada — clica em \"Ligar conta\" na tab Stashes".into());
    };

    if now_secs() >= tokens.expires_at {
        let client = http_client(app);
        let resp = refresh_token(&client, &tokens.refresh_token)
            .await
            .map_err(|e| {
                clear_tokens(app);
                format!("sessão expirou e o refresh falhou ({e}) — liga a conta outra vez")
            })?;
        tokens.access_token = resp.access_token;
        tokens.refresh_token = resp.refresh_token;
        tokens.expires_at = now_secs() + resp.expires_in.saturating_sub(EXPIRY_MARGIN_SECS);
        save_tokens(app, &tokens)?;
    }

    Ok(tokens.access_token)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Vetor de teste oficial do PKCE (RFC 7636, Appendix B) — apanha bugs de
    // padding/charset no base64url (troca de "+"/"/" por "-"/"_", sem "=").
    #[test]
    fn code_challenge_matches_rfc7636_test_vector() {
        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        assert_eq!(
            code_challenge(verifier),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }

    #[test]
    fn random_url_safe_has_no_padding_or_reserved_chars() {
        let value = random_url_safe(64);
        assert!(!value.contains('='));
        assert!(!value.contains('+'));
        assert!(!value.contains('/'));
    }
}
