//! Cache local de ícones (arte de items/gems). O gpui só traz `NullHttpClient`
//! por omissão, por isso `img(url)` remoto não funciona — descarregamos nós os
//! URLs (GGG `web.poecdn.com`, das personagens importadas da API) para ficheiros
//! locais e damos esses caminhos ao `img()`, que lê ficheiros sem problema.
//!
//! Fluxo: o ecrã desenha `cached(url)` → se o ficheiro já existe, `img(path)`;
//! senão, placeholder. `prefetch` (chamado ao abrir/ calcular a build) descarrega
//! os que faltam numa thread e a UI re-renderiza quando acabam.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

/// Pasta de cache: `$XDG_CACHE_HOME/exilepanel/icons` (ou `~/.cache/…`).
fn cache_dir() -> &'static Path {
    static D: OnceLock<PathBuf> = OnceLock::new();
    D.get_or_init(|| {
        let base = std::env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))
            .unwrap_or_else(|| PathBuf::from("/tmp"));
        let d = base.join("exilepanel/icons");
        let _ = std::fs::create_dir_all(&d);
        d
    })
}

fn hashed(url: &str) -> String {
    let mut h = DefaultHasher::new();
    url.hash(&mut h);
    // GGG serve PNG; a extensão é só rótulo (o gpui deteta pelo conteúdo).
    format!("{:016x}.png", h.finish())
}

/// Resolve um valor `icon` cru → URL descarregável. URLs http (GGG, das
/// personagens da API) ficam como estão; caminhos do PoB (ex.
/// `Art/2DItems/…/x.dds`) vão para o CDN do poe2db em `.webp` (como no Tauri).
pub fn resolve(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if raw.is_empty() {
        None
    } else if raw.starts_with("http") {
        Some(raw.to_string())
    } else {
        let path = raw.trim_start_matches('/').replace(".dds", ".webp");
        Some(format!("https://cdn.poe2db.tw/image/{path}"))
    }
}

fn walk_icons(v: &serde_json::Value, out: &mut Vec<String>) {
    match v {
        serde_json::Value::Object(m) => {
            // `socketedIcon` = arte da runa/soul core dentro do socket.
            for key in ["icon", "socketedIcon"] {
                if let Some(serde_json::Value::String(s)) = m.get(key) {
                    if let Some(u) = resolve(s) {
                        out.push(u);
                    }
                }
            }
            for (_, x) in m {
                walk_icons(x, out);
            }
        }
        serde_json::Value::Array(a) => {
            for x in a {
                walk_icons(x, out);
            }
        }
        _ => {}
    }
}

/// TODOS os ícones (resolvidos) dentro do snapshot JSON da personagem — items,
/// gems, supports, runas.
pub fn collect_all(data: &serde_json::Value) -> Vec<String> {
    let mut out = Vec::new();
    walk_icons(data, &mut out);
    out.sort();
    out.dedup();
    out
}

/// Mapa nome-da-gem → URL do ícone, do snapshot (qualquer objeto com `icon` e um
/// nome). Usado pelo ecrã Gems (character_skills não guarda ícone).
pub fn gem_icons(data: &serde_json::Value) -> std::collections::HashMap<String, String> {
    fn walk(v: &serde_json::Value, out: &mut std::collections::HashMap<String, String>) {
        match v {
            serde_json::Value::Object(m) => {
                let icon = m.get("icon").and_then(|x| x.as_str()).and_then(resolve);
                let name = m
                    .get("typeLine")
                    .or_else(|| m.get("baseType"))
                    .and_then(|x| x.as_str());
                if let (Some(name), Some(icon)) = (name, icon) {
                    out.entry(name.to_string()).or_insert(icon);
                }
                for (_, x) in m {
                    walk(x, out);
                }
            }
            serde_json::Value::Array(a) => {
                for x in a {
                    walk(x, out);
                }
            }
            _ => {}
        }
    }
    let mut out = std::collections::HashMap::new();
    walk(data, &mut out);
    out
}

/// Caminho local do ícone se já estiver em cache (ficheiro não-vazio).
pub fn cached(url: &str) -> Option<PathBuf> {
    if !crate::perf::enabled() {
        return cached_inner(url);
    }
    let t = std::time::Instant::now();
    let r = cached_inner(url);
    crate::perf::record_icon_stat(t.elapsed());
    r
}

fn cached_inner(url: &str) -> Option<PathBuf> {
    if url.is_empty() {
        return None;
    }
    let p = cache_dir().join(hashed(url));
    match std::fs::metadata(&p) {
        Ok(m) if m.len() > 0 => Some(p),
        _ => None,
    }
}

/// URLs cujo download já está em curso (evita duplicar entre prefetches).
fn inflight() -> &'static Mutex<std::collections::HashSet<String>> {
    static S: OnceLock<Mutex<std::collections::HashSet<String>>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(std::collections::HashSet::new()))
}

/// Descarrega (bloqueante) os URLs que faltam para a cache. Usa um runtime tokio
/// próprio (o reqwest é async e não corre no executor do gpui). Devolve quantos
/// descarregou.
pub fn download_all(urls: &[String]) -> usize {
    let todo: Vec<String> = {
        let mut guard = inflight().lock().unwrap();
        let mut todo = Vec::new();
        for u in urls {
            if !u.is_empty() && cached(u).is_none() && !guard.contains(u) {
                guard.insert(u.clone());
                todo.push(u.clone());
            }
        }
        todo
    };
    if todo.is_empty() {
        return 0;
    }
    let rt = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(_) => {
            inflight().lock().unwrap().retain(|u| !todo.contains(u));
            return 0;
        }
    };
    let n = rt.block_on(async {
        let client = reqwest::Client::new();
        let mut done = 0;
        for url in &todo {
            if let Ok(resp) = client.get(url).send().await {
                if let Ok(bytes) = resp.bytes().await {
                    if !bytes.is_empty() {
                        let tmp = cache_dir().join(format!("{}.tmp", hashed(url)));
                        let final_p = cache_dir().join(hashed(url));
                        if std::fs::write(&tmp, &bytes).is_ok()
                            && std::fs::rename(&tmp, &final_p).is_ok()
                        {
                            done += 1;
                        }
                    }
                }
            }
        }
        done
    });
    inflight().lock().unwrap().retain(|u| !todo.contains(u));
    n
}
