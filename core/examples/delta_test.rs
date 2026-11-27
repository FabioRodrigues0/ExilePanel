// Teste manual do delta do price-check contra a BD real (ChillieBlock, poe1).
//   cargo run --example delta_test
//
// Secção 1: delta LOCAL item-vs-item (equipped_compare) — defesas/mods locais.
// Secção 2: BUG DAS ARMAS — troca de arma via a API nova `item_line_deltas`,
//           passando ws=0 (o valor que a UI manda). Antes do fix, com ws=0
//           nenhuma arma estava ativa → o delta global/DoT da arma antiga dava
//           ZERO. Agora a arma conta e o DoT (PoisonDPS) aparece com valor.
fn main() {
    let home = std::env::var("HOME").unwrap();
    let user = core::db::open_file(&format!(
        "{home}/.local/share/com.exilepanel.app/exilepanel.db"
    ))
    .expect("user db");
    let game_db = core::db::open_file(&format!(
        "{home}/.local/share/com.exilepanel.admin/exilepanel-admin.db"
    ))
    .expect("game db");

    let name = "ChillieBlock";

    // ---------------------------------------------------------------------
    // Secção 1 — delta LOCAL (item-vs-item). Rage Hoof (Serpentscale Boots).
    // ---------------------------------------------------------------------
    let boots = "Item Class: Boots\n\
Rarity: Rare\n\
Rage Hoof\n\
Serpentscale Boots\n\
--------\n\
Armour: 139\n\
Evasion Rating: 139\n\
--------\n\
Requirements:\n\
Level: 42\n\
Str: 40\n\
Dex: 40\n\
--------\n\
Item Level: 55\n\
--------\n\
+15 to Strength\n\
58% increased Armour and Evasion\n\
+86 to maximum Life\n\
+34% to Cold Resistance\n\
+18% to Lightning Resistance\n\
20% increased Movement Speed\n";

    let parsed = core::price_check::parser::parse_item_text(boots, "poe1").expect("parse");
    println!("== SECÇÃO 1: delta LOCAL (botas) ==");
    match core::gamedata::equipped_compare(&user, &game_db, "poe1", &parsed, name) {
        Some(cmp) => {
            println!("vs {} — {} ({})", cmp.character, cmp.replaced_item.as_deref().unwrap_or("?"), cmp.slot_label);
            for m in &parsed.mods {
                if let (Some(sid), Some(nv)) = (&m.stat_id, m.value) {
                    let old = cmp.get(sid).map(|s| s.value).unwrap_or(0.0);
                    let local = core::gamedata::is_local_stat(sid, &m.text, "poe1");
                    println!("  [{}] {:<42} {:+.0}", if local { "LOCAL " } else { "GLOBAL" }, m.text, nv - old);
                }
            }
        }
        None => println!("[{name}] sem item equipado no slot"),
    }

    // ---------------------------------------------------------------------
    // Secção 2 — BUG DAS ARMAS: troca de Rapier com DoT/globais. ws=0 (UI).
    // ---------------------------------------------------------------------
    let rapier = "Item Class: One Hand Swords\n\
Rarity: Rare\n\
Venom Fang\n\
Apex Rapier\n\
--------\n\
One Handed Sword\n\
Physical Damage: 40-95\n\
Elemental Damage: 60-140 (fire)\n\
Critical Strike Chance: 6.50%\n\
Attacks per Second: 1.60\n\
--------\n\
Requirements:\n\
Level: 65\n\
--------\n\
Item Level: 82\n\
--------\n\
Adds 60 to 140 Fire Damage\n\
35% increased Attack Speed\n\
+40% to Damage over Time Multiplier\n\
+40 to Strength\n\
+45% to Global Critical Strike Multiplier\n";

    let parsed = core::price_check::parser::parse_item_text(rapier, "poe1").expect("parse rapier");
    println!("\n== SECÇÃO 2: troca de ARMA (Rapier), ws=0 como a UI ==");
    // ws = 0 (sentinela da UI) — normalizado p/ set 1 dentro da API.
    let rep = core::gamedata::item_line_deltas(
        &user, &game_db, "poe1", &parsed, name, 0, None, None, None, None,
    )
    .expect("item_line_deltas");

    println!("slot comparado: {:?} (substitui {:?})", rep.build.compared_slot, rep.build.replaced_item);
    println!("\nclassificação por linha:");
    for ld in &rep.lines {
        let tag = if ld.local { "LOCAL " } else { "GLOBAL" };
        let extra = match (&ld.local_delta, &ld.char_delta) {
            (Some((d, _)), _) => format!("item-vs-item {:+.1}", d),
            (_, Some(sd)) => format!("build {:+.1} ({:+.1}%)", sd.delta, sd.pct),
            _ => "(resumo global)".into(),
        };
        println!("  [{tag}] {:<46} {extra}", ld.text);
    }

    println!("\nresumo global (impacto na build + skill principal, com DoT):");
    for d in rep.build.deltas.iter().take(16) {
        println!("  {:<22} base={:>12.2} {:+12.2} ({:+.1}%)", d.stat, d.base, d.delta, d.pct);
    }

    // Prova: com ws=0 (UI) o DoT/DPS agora CONTA (antes do fix: lista vazia / 0).
    let dps = rep.build.deltas.iter().find(|d| d.stat == "CombinedDPS");
    let poison = rep.build.deltas.iter().find(|d| d.stat == "PoisonDPS");
    println!("\nPROVA (ws=0): CombinedDPS={:?} PoisonDPS={:?}",
        dps.map(|d| d.delta), poison.map(|d| d.delta));
    assert!(dps.is_some(), "CombinedDPS devia contar numa troca de arma (bug: era 0 com ws=0)");
    assert!(poison.is_some_and(|d| d.delta != 0.0), "PoisonDPS (DoT) devia mudar ao trocar a arma");
    println!("OK: o global/DoT da arma agora entra no delta.");
}
