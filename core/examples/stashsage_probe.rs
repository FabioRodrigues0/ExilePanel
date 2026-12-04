// Teste MANUAL do StashSage com o equipamento real (não corre nos testes).
//
//   cargo run --example stashsage_probe            # todas as personagens PoE2
//   cargo run --example stashsage_probe -- NOME…   # só estas
//   cargo run --example stashsage_probe -- --league forbidden-rites [NOME…]
//       força a liga do StashSage (p.ex. personagens em Standard, que não
//       têm modelo) — o preço é o dessa liga, não o de Standard.
//
// - Personagens: snapshot local da BD do utilizador, aberta SÓ EM LEITURA
//   (sem migrações, sem escrita); não vai à GGG.
// - Só itens RARE equipados (frameType 2, fora do inventário/flasks soltos).
// - Chave: `stashsage::read_api_key()` (variável/ficheiro de config). Nunca é
//   escrita; qualquer texto de erro é limpo da chave antes de sair.
// - 30 pedidos / 60 s (limitador do core) e, num 429, espera o Retry-After e
//   repete o mesmo item. Previsões NÃO são gravadas em lado nenhum.

use std::time::{Duration, Instant};

use core::account::stash::StashItem;
use core::account::stashsage::{self, ApiError, RareInput, RateLimiter, StashSageClient};
use rusqlite::{Connection, OpenFlags};

/// Slots de equipamento (inventoryId da GGG). Inventário/stash ficam de fora.
fn is_equipped_slot(slot: &str) -> bool {
    !matches!(slot, "MainInventory" | "ExpandedMainInventory" | "Cursor" | "" )
        && !slot.starts_with("Stash")
}

fn redact(s: &str, key: &str) -> String {
    if key.len() >= 4 { s.replace(key, "<redacted>") } else { s.to_string() }
}

fn short(s: &str, n: usize) -> String {
    let c: Vec<char> = s.chars().collect();
    if c.len() <= n { s.to_string() } else { format!("{}…", c[..n].iter().collect::<String>()) }
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let forced_league = args.iter().position(|a| a == "--league").map(|i| {
        let v = args.get(i + 1).cloned().expect("--league <id>");
        args.drain(i..=i + 1);
        v
    });
    let only = args;
    let home = std::env::var("HOME").expect("HOME");
    let db_path = format!("{home}/.local/share/com.exilepanel.app/exilepanel.db");
    let conn = Connection::open_with_flags(&db_path, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX)
        .unwrap_or_else(|e| panic!("BD só leitura: {e}"));

    let Some(key) = stashsage::read_api_key() else {
        println!("sem chave StashSage — nada foi enviado");
        return;
    };
    let http = reqwest::Client::builder().timeout(Duration::from_secs(30)).build().expect("http");
    let client = StashSageClient::new(http, key.clone());

    // (personagem, liga, JSON)
    let mut chars: Vec<(String, String, serde_json::Value)> = vec![];
    {
        let mut st = conn
            .prepare("SELECT name, COALESCE(league, ''), data FROM characters WHERE game = 'poe2' ORDER BY level DESC, name")
            .expect("query");
        let rows = st
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))
            .expect("rows");
        for (name, league, data) in rows.flatten() {
            if !only.is_empty() && !only.contains(&name) {
                continue;
            }
            if let Ok(v) = serde_json::from_str(&data) {
                chars.push((name, league, v));
            }
        }
    }
    if chars.is_empty() {
        println!("nenhuma personagem PoE2 na cópia local");
        return;
    }

    let known = match client.leagues().await {
        Ok(l) => l,
        Err(e) => {
            println!("GET /leagues falhou: {}", redact(&e.to_string(), &key));
            return;
        }
    };
    let ids: Vec<&str> = known.leagues.iter().map(|l| l.id.as_str()).collect();
    println!("ligas StashSage: {ids:?} (default {:?})", known.default);

    let mut limiter = RateLimiter::default();
    let mut sent = 0usize;
    let started = Instant::now();
    println!("{:<18} {:<12} {:<22} {:>10}  {:<10} mods", "personagem", "slot", "base", "exalted", "estado");

    for (name, league, v) in &chars {
        let ss_league = match &forced_league {
            Some(f) => {
                if !ids.contains(&f.as_str()) {
                    println!("liga «{f}» não existe no StashSage");
                    return;
                }
                println!("{name}: liga GGG «{league}» → StashSage «{f}» (forçada com --league)");
                Some(f.clone())
            }
            None => stashsage::match_league(league, &known),
        };
        let Some(ss_league) = ss_league else {
            println!("{name:<18} liga «{league}» sem modelo StashSage — ignorada (usa --league)");
            continue;
        };
        let items = v.get("equipment").and_then(|e| e.as_array()).cloned().unwrap_or_default();
        for raw in items {
            let slot = raw.get("inventoryId").and_then(|s| s.as_str()).unwrap_or("").to_string();
            if !is_equipped_slot(&slot) {
                continue;
            }
            let Ok(item) = serde_json::from_value::<StashItem>(raw.clone()) else { continue };
            let Some(input) = RareInput::from_stash(&item) else { continue }; // só rares
            let mods: Vec<String> = item
                .explicit_mods
                .iter()
                .filter_map(|m| m.as_str().map(String::from).or_else(|| m.get("description")?.as_str().map(String::from)))
                .map(|t| core::tree_jewels::strip_poe_markup(&t))
                .collect();
            let mods_txt = short(&mods.iter().take(4).cloned().collect::<Vec<_>>().join(" | "), 110);

            let (price, status) = loop {
                while !limiter.try_acquire(Instant::now()) {
                    tokio::time::sleep(Duration::from_millis(500)).await;
                }
                sent += 1;
                match client.predict(&input.item_text, &ss_league).await {
                    Ok(p) => break (format!("{:.1}", p.price_exalted), "ok".to_string()),
                    Err(ApiError::RateLimited { retry_after }) => {
                        eprintln!("  429: a esperar {}s (Retry-After)", retry_after.as_secs());
                        limiter.block_for(Instant::now(), retry_after);
                    }
                    Err(ApiError::NoModel { category, segment }) => {
                        break (
                            "-".into(),
                            format!("no_model ({}/{})", category.as_deref().unwrap_or("?"), segment.as_deref().unwrap_or("-")),
                        )
                    }
                    Err(e) => break ("-".into(), redact(&short(&e.to_string(), 160), &key)),
                }
            };
            println!(
                "{:<18} {:<12} {:<22} {:>10}  {:<10} {}",
                short(name, 18),
                slot,
                short(&input.base, 22),
                price,
                status,
                mods_txt
            );
        }
    }
    println!("pedidos /predict: {sent} em {:.0}s (liga GGG → StashSage por nome)", started.elapsed().as_secs_f64());
}
