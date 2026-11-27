// Debug: lê um item (ficheiro passado como arg) e imprime cada mod (texto,
// stat_id, group). `cargo run --example parse_dbg -- <ficheiro>`.
fn main() {
    let path = std::env::args().nth(1).expect("uso: parse_dbg <ficheiro> [game]");
    let game = std::env::args().nth(2).unwrap_or_else(|| "poe1".into());
    let text = std::fs::read_to_string(&path).expect("ler ficheiro");
    let p = core::price_check::parser::parse_item_text(&text, &game).expect("parse");
    println!("name={} class={} rarity={}", p.name, p.item_class, p.rarity);
    println!("phys={:?} elem={:?} aps={:?}", p.physical_damage, p.elemental_damage, p.attacks_per_second);
    for (i, m) in p.mods.iter().enumerate() {
        println!("[{i}] group={:?} stat_id={:?} | {}", m.group, m.stat_id, m.text);
    }
}
