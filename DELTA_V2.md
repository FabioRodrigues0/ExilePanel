# Delta v2 — correção do bug das armas + API por-linha (crate `core`)

Data: 2026-11-24. Tudo em `core/src/gamedata.rs` (+ 1 derive em `core/src/calc.rs`).
Não toquei em `app-gpui` / `src-tauri` / `gpui-spike`.

## (a) Causa-raiz do bug das armas e o fix

Sintoma: ao trocar uma ARMA, o efeito **global/DoT** da arma antiga não entrava
no delta (dava 0), apesar de `calculate_ex_added` e `contribution_deltas`
estarem corretos.

Foram DUAS causas, ambas em `item_delta_from_parsed`:

1. **`weapon_set = 0` (causa principal).** A UI (app-gpui `main.rs`) chama
   `item_delta_from_parsed(..., ws=0, ...)`, usando `0` como sentinela de "set
   ativo". Mas o motor (`calc.rs`) trata o weapon set à letra: um item equipado
   no slot `Weapon`/`Offhand` fica com `weapon_set = Some(1)`, e os filtros
   `set.map_or(true, |s| s == weapon_set)` (linha ~1309) e
   `it.weapon_set.is_some_and(|s| s != weapon_set)` (linha ~1585) com
   `weapon_set == 0` dão `1 != 0` → **a arma inteira é excluída do cálculo**.
   Resultado: com `ws=0` NENHUMA arma está ativa, logo remover/trocar a arma não
   mexe em nada → delta 0. (Todo o resto do código usa `weapon_set.unwrap_or(1)`;
   só esta via passava `0` cru.)
   **Fix:** normalizar no topo de `item_delta_from_parsed`:
   `let ws = if ws <= 0 { 1 } else { ws };` (convénio do projeto: 0 → set 1).

2. **Skill principal ausente no resumo.** `contribution_deltas` só emite os
   stats da SKILL (DPS, **PoisonDPS/IgniteDPS/TotalDot**, etc.) quando recebe um
   `group`. A UI chama com `skill_group = None`, e `item_delta_from_parsed`
   passava esse `None` tal-qual → o resumo ficava só com stats de personagem,
   **sem DoT/DPS da skill**. `node_power_compute` já fazia o fallback a
   `top_skill`; `item_delta_from_parsed` não.
   **Fix:** resolver a skill principal quando `skill_group` é `None`:
   `crate::calc::top_skill(&base)` (mesmo padrão do `node_power_compute`), e usar
   esse `(grupo, nome, parte)` no `contribution_deltas`.

Prova direta (ChillieBlock, remover o Rapier equipado, `ws` correto):
`contribution_deltas(base, sem-rapier)` passou de **lista vazia** (com `ws=0`)
para Str +24, CritMultiplier +35, **PoisonDPS +238.9 (+12.4%)**,
IgniteDPS +9, CombinedDPS +309.4.

## (b) API nova e como a UI a chama por linha

### Classificador (deliverable 2) — superset do `is_local_defence(text)` da UI
```rust
pub fn is_local_stat(stat_id: &str, text: &str, game: &str) -> bool
```
- `true` (LOCAL → comparar item-vs-item): `property.*` (ar/ev/es, pDPS/eDPS/DPS,
  aps, crit%, quality); propriedades de arma mostradas pelo jogo
  ("Physical Damage: …", "Attacks per Second: …", "Critical Strike Chance: …",
  "Quality: …"); defesas locais flat + `increased Armour/Evasion/Energy
  Shield/Ward`; dano local de arma (`Adds # to # <elem> Damage` sem sufixo
  global, `increased Physical Damage`, `increased Attack Speed`,
  `increased Critical Strike/Hit Chance`).
- `false` (GLOBAL → comparar pelo recálculo): vida/mana/espírito, resistências,
  atributos, movimento, dano global, crit-**multiplier**, dano "to Attacks/
  Spells", e **Damage-over-Time / ailments / poison**.
- Precedência: `property.*` → props de arma/qualidade → overrides globais
  (`to attacks`, `to spells`, `global`, `damage over time`, `with hits`,
  `to minions`) → defesas locais → dano local de arma.
- Caveat documentado: `increased Attack Speed` / `increased Critical Strike
  Chance` são locais numa ARMA mas globais em luvas/aljava/amuleto; sem o tipo da
  peça assume-se local (o resumo global continua autoritário). `game` reservado
  p/ divergências de wording poe1/poe2.

Auxiliar de mapeamento linha→stat de personagem (stats aditivos inequívocos):
```rust
pub fn line_char_stat(text: &str) -> Option<&'static str>
// Life, Mana, Spirit, {Fire,Cold,Lightning,Chaos}ResistTotal, Str, Dex, Int.
// Dano/DoT → None (sem stat único por linha; o resumo global trata).
```

### API por-linha (deliverable 3)
```rust
pub struct LineDelta {
    pub index: usize,                            // índice em ParsedItem.mods
    pub text: String,
    pub local: bool,                             // is_local_stat
    pub local_delta: Option<(f64, f64)>,         // LOCAL: (delta, pct) item-vs-item
    pub char_delta: Option<core::calc::StatDelta>,  // GLOBAL: impacto na personagem (mapeado)
    pub skill_delta: Option<core::calc::StatDelta>, // GLOBAL: impacto na skill (reservado; ver nota)
}
pub struct ItemLineReport {
    pub local: Option<EquippedCompare>,  // sobras vs equipado (delta local)
    pub build: ItemDelta,                // resumo global autoritário (personagem + skill, com DoT)
    pub lines: Vec<LineDelta>,
}
#[allow(clippy::too_many_arguments)]
pub fn item_line_deltas(
    conn: &Connection, game_db: &Connection, game: &str,
    parsed: &core::price_check::parser::ParsedItem, name: &str, ws: i64,
    replace_item_id: Option<&str>, skill_group: Option<i64>,
    skill_name: Option<&str>, skill_part: Option<&str>,
) -> Result<ItemLineReport, String>
```
Junta `equipped_compare` (local) + `item_delta_from_parsed` (global, já com o
fix do weapon set) e classifica cada linha. `skill_delta` fica `None` por agora:
a atribuição por-linha de dano/DoT não é fiável (o resumo `build.deltas` cobre-a);
o campo existe p/ quando uma linha mapear diretamente p/ um stat de skill.

Uso na UI (substitui `equipped_compare` + `item_delta_from_parsed` + a lógica
`is_local_defence` por linha de `main.rs`):
```rust
let rep = core::gamedata::item_line_deltas(
    &conn, &game_db, &game, &item, &name, 0, None, None, None, None)?;
for ld in &rep.lines {
    if ld.local {
        if let Some((d, pct)) = ld.local_delta { /* chip inline item-vs-item */ }
    } else if let Some(sd) = &ld.char_delta { /* chip inline global (sd.delta, sd.pct) */ }
    // senão: sem chip inline — o impacto está em rep.build.deltas
}
// resumo global: rep.build.deltas (personagem + skill principal, com DoT/poison)
// sobras vs equipado: rep.local (EquippedCompare)
```
`is_local_stat` pode também ser chamada isolada por linha (ex. manter o
`match` atual, trocando `!is_local_defence(&m.text)` por
`core::gamedata::is_local_stat(sid, &m.text, &game)`).

## (c) Números de validação (ChillieBlock, poe1 Reliquarian nv.72)

Build: arma `Weapon`=Apex Rapier (Rapture Impaler), `Weapon2`=Jasper Axe,
`Offhand`=Crimson Round Shield. Skill principal (ws=1) = Shield Charge, com
PoisonDPS/IgniteDPS.

Troca de arma via `item_line_deltas(..., ws=0, ...)` (valor que a UI manda),
com um Rapier de teste (DoT + globais). ANTES do fix: `build.deltas` vazio
(nenhuma arma ativa) → CombinedDPS/PoisonDPS ausentes. DEPOIS:

| stat | base | delta | % |
|---|---|---|---|
| CombinedDPS | 5233.0 | **+1569.4** | +30.0% |
| PoisonDPS (DoT) | 2708.5 | **+775.8** | +28.6% |
| IgniteDPS (DoT) | 239.5 | +192.9 | +80.5% |
| CritMultiplier | 130.0 | +45.0 | +34.6% |
| Str | 211.0 | +40.0 | +19.0% |

Classificação por-linha do Rapier (ws=0): props de arma + `Adds Fire Damage` +
`increased Attack Speed` → **LOCAL**; `+40% Damage over Time Multiplier`,
`+45% Global Critical Strike Multiplier` → **GLOBAL** (sem chip inline, no
resumo); `+40 to Strength` → **GLOBAL** com `char_delta` Str +40 (+19.0%).

Testes: `cargo test` verde (61 passam, +3 novos em `classifier_tests`).
Exemplo: `cargo run --example delta_test` (secção 1 = delta local das botas;
secção 2 = prova da troca de arma, com `assert` de CombinedDPS + PoisonDPS != 0).
Ambiente: distrobox `exilepanel-dev`, toolchain 1.95.0,
`CARGO_TARGET_DIR=/tmp/core-delta-target`.
