# Pré-visualização da árvore passiva 1.0 (PoE2) — `alternate_1_0`

Carregado só quando o ecrã Árvore está em «1.0 (pré-visualização)». Não é uma
versão de árvore da base de dados, não grava alocações e não entra em cálculos.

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
