# BRIEF_TREE_ROUND3 — RESULTS

Terminal: `t10f`. Commit: *(preenchido após commit)*. Sem lançar a app; verificação = build distrobox + `cargo test --lib`.

## 1. Items › «Jewels da árvore»: só sockets alocados

**Causa:** `list_jewel_sockets` devolvia todos os `jewel_slots` (com `allocated: false` nos não alocados); a UI pintava-os cinzentos (`opacity 0.55`).

**Fix:**
- `core/src/account/jewel_edit.rs`: filtra para `allocated.contains(node_id)` — só sockets na árvore da personagem.
- `app-gpui/src/items_screen.rs` (`render_tree_jewels_section`): filtro defensivo + mensagem «Sem sockets de jewel alocados…»; removido estilo muted.
- Testes: `list_jewel_sockets_only_allocated`; actualizado `set_tree_jewel_persists_…`.

## 2. Anel Impossible Escape / From Nothing (PoE1)

**Causa (confirmada nos dados reais ChillieBlock):**
1. `parse_leap_mods` só procurava `"passives in radius of "` — a jewel PoE1 diz `"Passive Skills in Radius of …"` (+ linha `Passage` + markup `[id|Nome]`).
2. `compute_leap_state` preferia `jewel_radius_by_label("Small")` (= 1000×1.2 = **1200** PoE2) **antes** de `jewel_data[x].radius` (**960** GGG PoE1).

**Fix:**
- Parse aceita PoE1 («Passive Skills in Radius of X») e PoE2 («Passives in Radius of X»); markup + «Passage» ignorados.
- Raio: label CM → `sock.radius` (GGG) → default Small×1.2 só se não houver radius. PoE1 não leva o mult 1.2.
- `passive_tree.rs`: skip do anel no socket usa `parse_leap_mods` (cobre PoE1).
- Cadeia confirmada: `compute_tree_jewels` / `recompute_leap_from_sockets` → `leap_nodes`/`leap_rings`; click → `add_path_ex` / `remove_dependents_ex`. Keystone PoE1 «Elemental Equilibrium» = node **39085**.
- Regressão PoE2 From Nothing: testes existentes passam.

**Testes novos:**
- `parse_poe1_impossible_escape_real_mod` (string real)
- `leap_poe1_impossible_escape_uses_jewel_data_radius_no_poe2_mult`
- `leap_poe1_case_insensitive_keystone_lookup`
- `chillieblock_impossible_escape_integration` (`#[ignore]`, passou com `--ignored` contra user DB + gamedata.db)

## Ficheiros (só estes no commit)
- `core/src/account/jewel_edit.rs`
- `core/src/tree_jewels.rs`
- `app-gpui/src/items_screen.rs`
- `app-gpui/src/passive_tree.rs`
- `BRIEF_TREE_ROUND3_RESULTS.md`

**Não tocados:** `gems_screen.rs`, `gem_edit.rs`, hunks gems em `main.rs`, `pricing.rs`.

## Verificação
```
cargo test --lib                    → 147 passed; 7 ignored
cargo test … chillieblock_… -- --ignored → ok
distrobox … cargo build (app-gpui)  → Finished
```

## O que o Fábio deve testar
1. **Items → Jewels da árvore** (ChillieBlock / PoE1): só sockets alocados; sem linhas cinzentas.
2. **Árvore → ChillieBlock**: anel violeta à volta de **Elemental Equilibrium** (não no socket da Impossible Escape); raio ~960.
3. Clicar num nó **dentro** do anel (sem caminho): aloca só esse nó.
4. Clicar num nó **fora** do anel: continua a exigir caminho.
5. PoE2 com From Nothing: anel no keystone + alocação solta (regressão).
