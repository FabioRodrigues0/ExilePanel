# Árvore passiva 1.0 (PoE2) — dados de origem

Desde 2026-12-08 estes ficheiros são a **fonte da versão `poe2 1_0_preview`
da game DB** (a árvore PoE2 por omissão da app), construída pelo Admin
(`ExilePanelAdmin/src-tauri/src/passive_tree/planner_tree.rs`, `build`):

    ADMIN_DB_DEST=<bd do Admin> TREE_ASSETS=<esta pasta> \
      cargo test dev_build_planner_tree -- --ignored --nocapture

Reconstruir não pisa o que foi preenchido à mão no Admin (`manually_edited`).

- `tree_version.json` — manifesto: nome/display da versão, versão anterior
  (`0_5`) de onde se copiam os nós iguais e as ascendências, imagem de fundo,
  tipo de nó por raio do planner, tolerâncias.
- `official_keystones.json` — keystones com texto oficial 1.0 (patch notes);
  sem posição conhecida ficam como nós sem posição.

**Chaves temporárias** (`passive_nodes.string_id` e `tree_node_id_map`):
`g:<índice do grafo>`, `u:<nome>` (sem posição), `p:<id 0_5>` (ascendências
copiadas). O `node_id` é `100000000 + índice`, `110000000 + n` ou
`120000000 + id 0_5` — fora dos ids do jogo (< 65536), nunca se confunde com
um id real. `tree_node_id_map.prev_node_id` liga cada nó ao id 0_5 (é por aí
que as personagens com ids 0_5 aparecem na árvore 1.0; os sem par ficam
listados como não mapeados e não contam no cálculo). Quando sair a árvore
oficial: importar a versão oficial e correr `planner_tree::apply_official`
(liga `official_id` por posição/nome, passa as edições manuais, torna a
oficial a por omissão).

A pré-visualização antiga (`alternate_1_0`, pílula «1.0 planner preview» do
ecrã Árvore) continua só para as rodas das ascendências Infiltrator/Knight e
para o marcador da Deceptive Coin; não grava alocações nem entra em cálculos.

- `graph.json` — geometria do planner 1.0 (igual desde 2026-11-30), em píxeis
  de `main.jpg` (2810×2870). `nodes`: `[x, y, raio]`; `edges`: `[a, b, k]`, com
  `k` = sagita com sinal / corda (|k| < 0.001 = reta); `targets`: nós marcados a
  vermelho no planner. Sem nomes nem stats.
- `main.jpg` — imagem da árvore completa (fundo; a arte já tem as ligações).
- `infiltrator.jpg`, `knight.jpg` — roda da ascendência recortada da imagem da
  revelação, sem os painéis de tooltip e sem as linhas de anotação.
- `preview.json` — nós das ascendências (coords no recorte), nomes/stats só nos
  nós com posição confirmada, e listas «conhecidos, posição desconhecida».
  `main.placed`: passivas da árvore principal com posição confirmada — `node`
  (índice de `graph.json`) ou `x`/`y`/`r` para um marcador próprio num sítio que
  não é nó do grafo (acrescentado depois dos nós do grafo, sem ligações nem
  alocação).
- `same_as_current.json` — clusters do grafo 1.0 iguais aos da árvore atual
  (0.5): mesma posição do cluster, nós a ≤ 3 px, mesmos tamanhos e mesmas
  ligações internas, sem nós a mais na área, pelo menos 2 nós. Nome/stats/
  escolhas copiados da 0.5 (anel azul na app). Os nomes de `main.placed` têm
  prioridade. Gerado por `tools/match_current_clusters.py <gamedata.db>`.
  O mesmo ficheiro tem `jewel_sockets`: sockets da 0.5 (cada um é um grupo de
  um só nó) cujo nó 1.0 está no mesmo sítio e tem exatamente os mesmos
  vizinhos e ligações. A arte da 1.0 não distingue sockets de nós pequenos, e
  os nós de raio 10 do planner são pontas de keystone, não sockets.
