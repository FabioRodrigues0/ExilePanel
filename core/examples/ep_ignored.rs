// Diagnóstico F1: linhas `ignored` do calc e o breakdown de stats globais.
//   cargo run --example ep_ignored -- <game> <personagem> [ws] [filtro] [stat...]
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let home = std::env::var("HOME").unwrap();
    // DB_USER sobrepõe a BD do utilizador (ex. uma cópia com outra Configuração).
    let u = core::db::open_file(std::env::var("DB_USER").unwrap_or(format!("{home}/.local/share/com.exilepanel.app/exilepanel.db"))).unwrap();
    let g = core::db::open_file(format!("{home}/.local/share/com.exilepanel.admin/exilepanel-admin.db")).unwrap();
    let ws = a.get(2).and_then(|w| w.parse().ok()).unwrap_or(1);
    let r = core::calc::calculate(&u, &g, &a[0], &a[1], ws).unwrap();
    let f = a.get(3).map(|s| s.to_lowercase()).unwrap_or_default();
    if std::env::var("BUFFS").is_ok() {
        for b in &r.buffs {
            println!("BUFF g{} {} {} prio={} mods={:?}", b.group, b.kind, b.name, b.priority, b.mods.iter().map(|m| format!("{} {} {}", m.0, m.1, m.2)).collect::<Vec<_>>());
        }
    }
    for i in r.ignored.iter().filter(|i| i.text.to_lowercase().contains(&f)) {
        println!("IGN {} | {} | {}", i.source, i.text, i.reason);
    }
    for k in a.iter().skip(4) {
        // `Skill/Stat` = stat duma skill (1ª com esse nome).
        if let Some((sk, st)) = k.split_once('/') {
            for s in r.skills.iter().filter(|s| s.name == sk) {
                if let Some(v) = s.stats.get(st) {
                    println!("SKILL {sk} [{}] {st} = {}", s.part.as_deref().unwrap_or(""), v.value);
                    for c in &v.breakdown {
                        println!("   {} {} {}", c.mod_type, c.value, c.source);
                    }
                }
            }
            continue;
        }
        if let Some(s) = r.stats.get(k) {
            println!("STAT {k} = {}", s.value);
            for c in &s.breakdown {
                println!("   {} {} {}", c.mod_type, c.value, c.source);
            }
        }
    }
}
