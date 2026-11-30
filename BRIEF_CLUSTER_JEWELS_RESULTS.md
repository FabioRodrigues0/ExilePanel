# Cluster jewels + subgraph — resultados

Branch `feat/cluster-jewels` (worktree `.wt-cluster`, base `main` 0494bc8). Sem push.

## O que faz
- `core/src/cluster_jewels.rs` (novo): porta do `PassiveSpec:BuildSubgraph` do PoB1.
  - Lê `cluster_jewels*` + `cluster_jewel_meta` (notableSortOrder, orbitOffsets, keystones),
    sockets `expansionJewel`, proxies e notables sem grupo da BD de jogo (cache por processo).
  - Parse dos mods (Item.lua/ModParser): nº de passives, sockets (+override), notables
    "1 Added Passive Skill is X", skill pelo enchant, "also grant", "% increased Effect",
    nothingness, keystones das uniques.
  - Gera nodes (ids à PoB: bit 16 + índice Large/Medium + tamanho + índice; sockets
    aninhadas com o id real da árvore), órbita/posição (orbitOffsets + Translate 12→16,
    ângulos 16/40), anel fechado (excepto Small), entrada ligada à socket pai, recursão
    para Medium/Small nas sockets aninhadas, mastery do cluster (só imagem).
  - `ggg_id_map`: `hashes_ex`/subgraph da GGG → ids gerados por (proxy, orbitIndex), como o PoB.
- Link (`character_link.rs`): `hashes_ex` traduzidos para ids gerados (antes: ids crus que
  colidiam com a árvore, ex. 89 = Mine Mastery); hashes ≥0x10000 de exports do PoB → kind
  `cluster`; linhas de stat dos nodes de cluster = geradas (GGG ganha quando bate);
  "Added Small Passive Skills have X% increased Effect" → `flags.node_effect`.
- Migração automática das linhas antigas (`migrate_legacy_for`, ao abrir a árvore; no-op
  na 2.ª vez; sockets aninhadas não são tocadas).
- Node power / delta (`node_power_compute`): ADICIONAR nó de cluster usa as linhas geradas
  (cache por personagem + linked_at). REMOVER já funcionava via `character_mod_lines`.
- Árvore GPUI: subgraphs desenhados (fundos GroupBackground*Alt, ícones/molduras normais),
  alocáveis por clique (grafo de caminho), entram no scan de power; tooltip mostra
  "Cluster: <jewel>". Debug: `EXILEPANEL_DEBUG_TREE_HOVER` mantém o nó centrado quando o
  viewport real chega.

## Testes
- `cargo test --lib` core: 160 ok. Ignorados (DBs locais) `cluster_jewels::*` ok:
  - Crabsboy + BC_Spartha: subgraph gerado = da GGG (nome por proxy+orbitIndex, centro do
    grupo), todos os `hashes_ex` mapeados.
  - Relink numa CÓPIA da BD: 15 nodes cluster com ids gerados, linhas de stat, delta add
    (Unwaveringly Evil +11157 CombinedDPS) e remove (−4462) ≠ 0.

## Limitações
- Editar a árvore (alocar/desalocar) não reescreve `character_mod_lines` — vale para toda a
  árvore, não só clusters (o calc só conta o que o link escreveu; o delta/power sim).
- Jewels de raio (Thread of Hope, etc.) não afectam nodes de cluster (sem `node_geo`).
- Calc mostra "Passive: 65574" como fonte (nomes de cluster fora de `node_names`).
- PoE2: sem cluster jewels (no-op).
- `main` commitado não compila sem a alteração local de `pricing.rs` (derive Debug/Clone) —
  usada localmente no worktree, NÃO commitada.
