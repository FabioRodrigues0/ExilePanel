# BRIEF_TREE_ROUND2 — Agente A (árvore) RESULTS

Terminal: `t102`. Commit principal: `d30c31d` (+ nota `a021a5a`). Sem lançar a app; verificação = build distrobox + `cargo test --lib` no core.

Nota: hunks de `main.rs` (scan/heat/prefetch/tooltip/leap hover) já estavam em HEAD via commit gems (`9d666c2`); `d30c31d` traz core + `passive_tree` + RESULTS. O follow-up `a021a5a` actualiza o RESULTS (e apanhou no índice ficheiros do Agente B que já estavam staged — `jewel_edit` / `ROUND2_B_RESULTS`).

## A1 — «Mostrar power»
- **Causa:** disco do heatmap pintado *antes* do sprite opaco → invisível; escala pelo max tornava tudo ténue; DPS=0 sem fallback; erros do scan silenciosos.
- Heatmap agora é **anel stroke** (2.5px) *por cima* do ícone/frame (`passive_tree.rs`).
- Normalização **p95** + alfa mín. ~0.5 (`tree_scan::heat_percentile_scale` / `heat_alpha`).
- Stat: DPS → EHP/Life → qualquer ≠ 0 (`pick_heat_delta`).
- Scan: `eprintln!` + label (`tree_scan_status`: «sem cálculo — abre o Overview…», «node power: erro …», progresso `N/M`, «sem variação»).
- Tooltip no botão: «Realça os nós pela variação de DPS se alocados/removidos».
- Testes: `pick_heat_*`, `heat_scale_uses_percentile_not_max`.

## A2 — Socket com jewel vazio
- Prefetch já não fica órfão: `prefetch_tree_jewel_icons` (thread + `cx.notify`).
- Em paint, `get_spr` lê `icons::cached` se o PNG ainda não estava no load.
- Ícone da jewel pinta **por cima** do frame, diametro ≥ frame×1.55.

## A3 — From Nothing / Controlled Metamorphosis
- Parse mods (`strip_poe_markup`, `parse_leap_mods`) — 3 variantes do brief.
- Raio PoB2 (`jewelRadii` + mult 1.2); From Nothing centrado no **keystone**; CM = annulus no socket.
- `leap_nodes` + `add_path_ex` / `remove_dependents_ex` / `prune_unreachable`.
- Leap alocado = raiz própria; **não** ancora vizinhos (PoB2).
- UI: anel violeta no keystone; hover «Pode ser alocado sem ligação (From Nothing)».
- Testes: parse ×3, leap in/out radius, ring CM, socket não alocado, path/orphan/prune.

## Ficheiros
- `core/src/tree_scan.rs`, `passive_path.rs`, `tree_jewels.rs`
- `app-gpui/src/passive_tree.rs`
- `app-gpui/src/main.rs` (só hunks árvore: scan/heat/prefetch/tooltip/leap hover)

## Verificação
```
cargo test --lib   → 143 passed (leap_/pick_heat/heat_scale/parse_*)
distrobox … cargo build (app-gpui) → Finished
```
