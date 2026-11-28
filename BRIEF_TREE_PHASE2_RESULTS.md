# BRIEF_TREE_PHASE2 — resultados (t9c)

## Ficheiros
- **novo** `core/src/tree_scan.rs` — elegibilidade, BFS, `scan_queues`, `batches` + 4 testes
- `core/src/passive_path.rs` — `costs_point`, `count_points`, `available_main_points` + testes
- `core/src/lib.rs` — `pub mod tree_scan;`
- `app-gpui/src/passive_tree.rs` — `click_allocate`, `reset_to_imported`, pontos, `render(..., power_heat)` + heatmap
- `app-gpui/src/main.rs` — clique caminho, scan F2, overlay Pontos/Repor/Mostrar power

## Testes
```
cargo test passive_path  →  13 passed
cargo test tree_scan     →   4 passed
```

## Build
```
app-gpui cargo build → Finished (exit 0)
```

## Pontos disponíveis
PoE2: `available = level`. Asc cap = 8. Sem nível → só usados + «disponíveis: n/d».

## Persistência
`character_passives` via `build_edit::set_passive` + `apply_edit`. Botão **Repor**.

## De fora
- Sem `pob_node_power_scan` (só `node_power_compute`).
- Cluster jewels: scan com conjunto cluster vazio.

## O que o Fábio deve testar na UI
1. Personagem calculada → Árvore.
2. Pontos / Asc / Repor / Mostrar power.
3. Clique aloca caminho / remove dependentes (não o class start).
4. Scan «node power: N/M» + heatmap.

## Commits
- `05846c7` — jewels core (JEWELS)
- `43b0635` — jewels UI (JEWELS_UI)
- `e671523` — feat PHASE2 (em cima de `43b0635`)

**STATUS: FECHADO.** Sem push.
