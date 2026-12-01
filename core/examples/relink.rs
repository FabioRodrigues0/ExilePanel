// Religa personagens (= botão "Religar"): volta a ligar o snapshot guardado
// aos dados de jogo atuais. Útil depois de mudar a ligação no core.
//   cargo run --example relink -- <game> <personagem>...
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let home = std::env::var("HOME").unwrap();
    let mut u = core::db::open_file(format!("{home}/.local/share/com.exilepanel.app/exilepanel.db")).unwrap();
    let g = core::db::open_file(format!("{home}/.local/share/com.exilepanel.admin/exilepanel-admin.db")).unwrap();
    for name in &a[1..] {
        match core::gamedata::link_saved_character(&mut u, &g, &a[0], name, "relink") {
            Ok(r) => println!("{name}: ok ({} linhas)", serde_json::to_value(&r).ok().and_then(|v| v["lines"].as_u64()).unwrap_or(0)),
            Err(e) => println!("{name}: {e}"),
        }
    }
}
