//! Ponte de auth p/ a API GGG sem Tauri: lê o token OAuth que a app Tauri já
//! gravou (`~/.config/com.exilepanel.app/oauth_tokens.json`) e, se expirou,
//! renova pelo endpoint (sem browser). O fluxo de login inicial continua na app
//! Tauri; aqui só reutilizamos/renovamos o token para chamadas live do `core`.

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use core::account::OAUTH_USER_AGENT;

const TOKEN_URL: &str = "https://www.pathofexile.com/oauth/token";
const CLIENT_ID: &str = "exilepanel";
const MARGIN_SECS: u64 = 60;

#[derive(Serialize, Deserialize, Clone)]
struct TokenSet {
    access_token: String,
    refresh_token: String,
    expires_at: u64,
    #[serde(default)]
    profile: Option<serde_json::Value>,
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    refresh_token: String,
    expires_in: u64,
}

fn config_dir() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_default();
    PathBuf::from(home).join(".config/com.exilepanel.app")
}

fn tokens_path() -> PathBuf {
    config_dir().join("oauth_tokens.json")
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

/// Liga configurada na app (settings.json da app Tauri).
pub fn league() -> String {
    core::settings::load_from_path(config_dir().join("settings.json")).league
}

/// Jogo configurado ("poe1"/"poe2").
pub fn game() -> String {
    core::settings::load_from_path(config_dir().join("settings.json")).game
}

/// Caminho do settings.json (para gravar edições).
pub fn settings_path() -> PathBuf {
    config_dir().join("settings.json")
}

/// Settings completas (ecrã Settings).
pub fn settings() -> core::settings::AppSettings {
    core::settings::load_from_path(settings_path())
}

fn theme_file() -> PathBuf {
    config_dir().join("gpui_theme.txt")
}

/// Nome do tema escolhido (ficheiro local do app-gpui; default "Escuro").
pub fn theme_name() -> String {
    std::fs::read_to_string(theme_file())
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Escuro".to_string())
}

pub fn save_theme_name(name: &str) {
    let _ = std::fs::create_dir_all(config_dir());
    let _ = std::fs::write(theme_file(), name);
}

/// Nome da conta GGG (do profile guardado no token), se houver login.
pub fn account_name() -> Option<String> {
    let raw = std::fs::read_to_string(tokens_path()).ok()?;
    let v: serde_json::Value = serde_json::from_str(&raw).ok()?;
    v.get("profile")?
        .get("name")?
        .as_str()
        .map(|s| s.to_string())
}

fn data_dir() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_default();
    PathBuf::from(home).join(".local/share")
}

/// DB de personagens importadas (a mesma da app Tauri).
pub fn user_db_path() -> PathBuf {
    data_dir().join("com.exilepanel.app/exilepanel.db")
}

/// DB de dados de jogo: a do Admin se existir, senão o pack do repo.
pub fn game_db_path() -> PathBuf {
    let admin = data_dir().join("com.exilepanel.admin/exilepanel-admin.db");
    if admin.exists() {
        return admin;
    }
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../src-tauri/resources/gamedata.db")
}

/// Devolve um access token válido, renovando se necessário. Erro = não há login
/// (o user tem de entrar uma vez pela app Tauri).
pub async fn access_token(client: &reqwest::Client) -> Result<String, String> {
    let raw = std::fs::read_to_string(tokens_path())
        .map_err(|_| ui::t("not logged in — sign in once in the app to authorise the GGG account").to_string())?;
    let mut ts: TokenSet =
        serde_json::from_str(&raw).map_err(|e| ui::tf("unreadable token: {}", &[&ui::i18n::tr(&e.to_string())]))?;

    if ts.expires_at > now_secs() + MARGIN_SECS {
        return Ok(ts.access_token);
    }

    // Renova pelo refresh_token (sem browser).
    let resp = client
        .post(TOKEN_URL)
        .header("User-Agent", OAUTH_USER_AGENT)
        .form(&[
            ("client_id", CLIENT_ID),
            ("grant_type", "refresh_token"),
            ("refresh_token", ts.refresh_token.as_str()),
        ])
        .send()
        .await
        .map_err(|e| ui::tf("token refresh failed: {}", &[&ui::i18n::tr(&e.to_string())]))?;

    if !resp.status().is_success() {
        return Err(ui::tf("token refresh: HTTP {} (you may need to log in again in the app)", &[&resp.status()]));
    }

    let tr: TokenResponse = resp
        .json()
        .await
        .map_err(|e| ui::tf("unreadable refresh response: {}", &[&ui::i18n::tr(&e.to_string())]))?;

    ts.access_token = tr.access_token;
    ts.refresh_token = tr.refresh_token;
    ts.expires_at = now_secs() + tr.expires_in.saturating_sub(MARGIN_SECS);

    if let Ok(serialized) = serde_json::to_string_pretty(&ts) {
        let _ = std::fs::write(tokens_path(), serialized);
    }

    Ok(ts.access_token)
}

// ───────────────────────── Login OAuth (ecrã Builds) ─────────────────────────
// Fluxo PKCE oficial da GGG, portado de src-tauri/account/oauth.rs (sem Tauri:
// só conexões + servidor local + browser). client_id "exilepanel" (aprovado).

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use rand::RngCore;
use sha2::{Digest, Sha256};
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::time::{Duration, Instant};

const REDIRECT_URI: &str = "http://localhost:8080/oauth/callback";
const CALLBACK_PORT: u16 = 8080;
const SCOPES: &[&str] = &["account:profile", "account:characters", "account:stashes"];
const AUTHORIZE_URL: &str = "https://www.pathofexile.com/oauth/authorize";
const CALLBACK_TIMEOUT: Duration = Duration::from_secs(120);

#[derive(Deserialize)]
struct ProfileResponse {
    name: String,
    #[serde(default)]
    realm: Option<String>,
}

fn random_url_safe(len: usize) -> String {
    let mut bytes = vec![0u8; len];
    rand::thread_rng().fill_bytes(&mut bytes);
    URL_SAFE_NO_PAD.encode(bytes)
}

fn code_challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

fn open_browser(url: &str) -> Result<(), String> {
    std::process::Command::new("xdg-open")
        .arg(url)
        .spawn()
        .map_err(|e| ui::tf("couldn't open the browser (xdg-open): {}", &[&ui::i18n::tr(&e.to_string())]))?;
    Ok(())
}

struct CallbackResult {
    code: String,
    state: String,
}

/// Servidor TCP mínimo (uma ligação) à espera do redirect do OAuth.
fn wait_for_callback() -> Result<CallbackResult, String> {
    let listener = TcpListener::bind(("127.0.0.1", CALLBACK_PORT))
        .map_err(|e| ui::tf("couldn't open localhost:{}: {}", &[&CALLBACK_PORT, &ui::i18n::tr(&e.to_string())]))?;
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let deadline = Instant::now() + CALLBACK_TIMEOUT;
    loop {
        match listener.accept() {
            Ok((stream, _)) => {
                if let Some(r) = handle_connection(stream) {
                    return Ok(r);
                }
            }
            Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                if Instant::now() >= deadline {
                    return Err(ui::t("timed out waiting for authorisation (120s)").into());
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(e) => return Err(format!("erro no callback: {e}")),
        }
    }
}

/// `None` = ligação sem code/state (probe de favicon etc.) → continuar à espera.
fn handle_connection(mut stream: TcpStream) -> Option<CallbackResult> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let mut request_line = String::new();
    {
        let mut reader = BufReader::new(&stream);
        if reader.read_line(&mut request_line).is_err() || request_line.is_empty() {
            return None;
        }
    }
    let path = request_line.split_whitespace().nth(1)?;
    let query = path.split_once('?').map(|(_, q)| q).unwrap_or("");
    let (mut code, mut state) = (None, None);
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            let dec = urlencoding::decode(v)
                .map(|c| c.into_owned())
                .unwrap_or_default();
            match k {
                "code" => code = Some(dec),
                "state" => state = Some(dec),
                _ => {}
            }
        }
    }
    let ok = code.is_some();
    let body = if ok {
        "<html><body style=\"background:#121212;color:#fff;font-family:sans-serif;text-align:center;padding-top:80px\"><h1>ExilePanel — autenticado</h1><p>Já podes fechar esta janela.</p></body></html>"
    } else {
        "<html><body style=\"background:#121212;color:#fff;font-family:sans-serif;text-align:center;padding-top:80px\"><h1>ExilePanel — falhou</h1><p>Tenta outra vez.</p></body></html>"
    };
    let _ = stream.write_all(
        format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        )
        .as_bytes(),
    );
    let _ = stream.flush();
    match (code, state) {
        (Some(code), Some(state)) => Some(CallbackResult { code, state }),
        _ => None,
    }
}

/// Abre o browser no authorize da GGG, espera o redirect local, troca o code por
/// tokens e grava-os (mesmo ficheiro que o Tauri). Devolve o nome da conta.
pub async fn login() -> Result<String, String> {
    let client = reqwest::Client::new();
    let verifier = random_url_safe(64);
    let challenge = code_challenge(&verifier);
    let expected_state = random_url_safe(16);
    let scope_param = urlencoding::encode(&SCOPES.join(" ")).into_owned();
    let redirect_param = urlencoding::encode(REDIRECT_URI).into_owned();
    let auth_url = format!(
        "{AUTHORIZE_URL}?client_id={CLIENT_ID}&response_type=code&scope={scope_param}&state={expected_state}&code_challenge={challenge}&code_challenge_method=S256&redirect_uri={redirect_param}"
    );

    // Listener ANTES de abrir o browser (senão perde-se o redirect rápido).
    let listener = tokio::task::spawn_blocking(wait_for_callback);
    open_browser(&auth_url)?;
    let callback = listener
        .await
        .map_err(|e| format!("listener OAuth falhou: {e}"))??;
    if callback.state != expected_state {
        return Err(ui::t("OAuth state mismatch — authorise again").into());
    }

    // Troca code → tokens.
    let scope = SCOPES.join(" ");
    let resp = client
        .post(TOKEN_URL)
        .header("User-Agent", OAUTH_USER_AGENT)
        .form(&[
            ("client_id", CLIENT_ID),
            ("grant_type", "authorization_code"),
            ("code", callback.code.as_str()),
            ("redirect_uri", REDIRECT_URI),
            ("scope", scope.as_str()),
            ("code_verifier", verifier.as_str()),
        ])
        .send()
        .await
        .map_err(|e| ui::tf("token request failed: {}", &[&ui::i18n::tr(&e.to_string())]))?;
    if !resp.status().is_success() {
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        return Err(ui::tf("token request failed ({}): {}", &[&status, &body]));
    }
    let tr: TokenResponse = resp
        .json()
        .await
        .map_err(|e| ui::tf("invalid token response: {}", &[&ui::i18n::tr(&e.to_string())]))?;

    // Perfil (nome da conta).
    let prof = client
        .get(format!("{}/profile", core::account::API_BASE))
        .header("User-Agent", OAUTH_USER_AGENT)
        .header("Authorization", format!("Bearer {}", tr.access_token))
        .send()
        .await
        .map_err(|e| ui::tf("profile request failed: {}", &[&ui::i18n::tr(&e.to_string())]))?;
    let profile: Option<ProfileResponse> = if prof.status().is_success() {
        prof.json().await.ok()
    } else {
        None
    };
    let account = profile.as_ref().map(|p| p.name.clone()).unwrap_or_default();

    let ts = TokenSet {
        access_token: tr.access_token,
        refresh_token: tr.refresh_token,
        expires_at: now_secs() + tr.expires_in.saturating_sub(MARGIN_SECS),
        profile: profile.map(|p| serde_json::json!({ "name": p.name, "realm": p.realm })),
    };
    let _ = std::fs::create_dir_all(config_dir());
    let serialized = serde_json::to_string_pretty(&ts).map_err(|e| e.to_string())?;
    std::fs::write(tokens_path(), serialized).map_err(|e| e.to_string())?;
    Ok(account)
}

/// Apaga o token guardado (termina sessão).
pub fn logout() {
    let _ = std::fs::remove_file(tokens_path());
}
