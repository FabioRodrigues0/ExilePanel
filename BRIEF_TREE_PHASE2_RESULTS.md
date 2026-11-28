# BRIEF_TREE_PHASE2 — resultados (t9c)

## Ficheiros
- **novo** `core/src/tree_scan.rs` — elegibilidade, BFS distâncias, `scan_queues`, `batches` + 4 testes
- `core/src/passive_path.rs` — `costs_point`, `count_points`, `available_main_points`, `ASCENDANCY_POINT_CAP` + 4 testes novos (caminho curto, asc oculta, ciclo, pontos)
- `core/src/lib.rs` — `pub mod tree_scan;`
- `app-gpui/src/passive_tree.rs` — `imported_allocated`, `remember_imported`, `click_allocate`, `reset_to_imported`, `point_counts`, `visible_asc_set`; `render(..., power_heat)` + bloco `// --- power heatmap ---`
- `app-gpui/src/main.rs` — clique aloca caminho / remove dependentes; persistência `character_passives` via `build_edit::set_passive`; scan F2 (`start_tree_power_scan` / `SCAN_GEN`); overlay Pontos/Asc/Repor/Mostrar power; progresso `node power: done/total`
- `BRIEF_TREE_COORD.md` — ids t9c / t9d

## Testes
```
cargo test passive_path  →  13 passed
cargo test tree_scan     →   4 passed
```
(`CARGO_TARGET_DIR=$HOME/.cache/exilepanel-target`, distrobox `exilepanel-dev`)

## Build
```
distrobox … app-gpui && cargo build
→ Finished `dev` profile … (exit 0)
```

## Pontos disponíveis
PoE2: `available = level` da personagem (1 ponto/nível). O PoB2 `PassiveSpec.lua` não expõe fórmula fiável aparte. Asc cap = 8. Se não houver nível na DB → mostra só usados + «disponíveis: n/d».

## Persistência
Sim: `character_passives` via `core::build_edit::set_passive` + `apply_edit` (recalc). Botão **Repor** volta à alocação do load (`imported_allocated`).

## De fora / notas
- Motor PoB (`pob_node_power_scan`) não ligado — só `node_power_compute` do core.
- Cluster jewels: fila de scan assume conjunto vazio (GPUI ainda não carrega subgraph cluster como nós).
- Heatmap usa headline CombinedDPS→…→TotalDot (toggle «Mostrar power»).
- `passive_tree.rs` / `main.rs` partilhados com BRIEF_TREE_JEWELS (t9d) — coordenado por `hc send`.

## O que o Fábio deve testar na UI
1. Personagem **já calculada** → separador **Árvore**.
2. Contador «Pontos: usados / nível» + «Asc: x/8» no canto.
3. Clique num nó **não alocado** longe → aloca o caminho verde inteiro; pontos sobem; recalc.
4. Clique num nó **alocado** âncora → remove-o + órfãos (vermelho); **não** remove o class start.
5. **Repor** → volta à alocação importada.
6. Progresso «node power: N/M» em baixo enquanto o scan corre; hover fica instantâneo nos nós já scaneados.
7. **Mostrar power** → anéis verdes/vermelhos/laranja proporcionais ao DPS; desligar limpa o heatmap.
8. Mudar de personagem / clicar a meio do scan → cancela o anterior (sem misturar resultados).

## Commits (ordem coordenador: jewels → PHASE2)
- `05846c7` — `feat(tree): jewels + timeless (BRIEF_TREE_JEWELS)` (JEWELS_COMMIT / t9d)
- `2f4effd` — `feat(tree): path click + power scan (BRIEF_TREE_PHASE2)` (inclui UI jewels misturada em passive_tree/main)
- HEAD verificado: cargo build app-gpui OK; cargo test passive_path 13; tree_scan 4
