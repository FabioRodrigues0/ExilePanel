# Tarefa (Grok): Árvore GPUI — SPRITES (arte) + HOVER (info do nó)

Decisão tomada: a árvore FICA em GPUI. Já funciona: `app-gpui/src/passive_tree.rs` desenha
TUDO num ÚNICO canvas (`render`): edges = 2 paths stroked, nós = `paint_quad` redondos,
com culling (só pinta o visível), pan (arrasto) e zoom (roda). PERF só é fluida em build
**RELEASE** — testa SEMPRE com `/tmp/app-gpui-target/release/app-gpui`, não debug.

Faltam 2 coisas, UMA DE CADA VEZ. **Mexe só em `app-gpui/src/passive_tree.rs`** (e, se
precisares de estado novo, no struct ExileApp + arm "Árvore" de `main.rs`).

## A) SPRITES (arte real dos nós) — substitui os quads coloridos
- As imagens estão como **PNG individuais na coluna `tree_sprites.png` da DB de jogo**
  (`crate::auth::game_db_path()`), key = `<estado>:<iconPath>`. O iconPath vem de
  `passive_nodes.extra` JSON: `inactiveIcon` / `activeIcon`. Ex. keys: `masteryInactive:Art/…`,
  `masteryConnected:Art/…`. Cada key tem w,h.
- Precisas, por nó: resolver a key (alocado→activeIcon, senão inactiveIcon) → bytes PNG da DB
  → **decodificar p/ `Arc<gpui::RenderImage>`** → `window.paint_image(bounds, corner_radii, img, ...)`
  no canvas, no lugar do `paint_quad`. Mantém o culling (só nós visíveis).
- **DECODE É O PONTO INCERTO.** PNG bytes → RenderImage: confirma a API real (procura no
  gpui `0a514d7` como se constrói um `RenderImage` a partir de bytes/`image::Frame`; há o crate
  `image`). **FAZ CHECKPOINT: escreve na tua resposta o que tencionas usar p/ o decode ANTES de
  o escrever**, para eu confirmar. Decodifica UMA vez e CACHEIA (HashMap key→Arc<RenderImage>);
  NÃO decodifiques por frame (mataria a perf). A cache pode viver no struct PassiveTree (campo novo)
  ou num OnceCell; confirma comigo onde a pões.
- Começa por UM nó/sprite e mostra que aparece, antes de aplicar a todos.

## B) HOVER (info do nó)
- O canvas não tem tooltip por elemento → faz **hit-test**: no arm "Árvore" (main.rs), no
  `on_mouse_move`, converte a posição do rato p/ o espaço da árvore (inverte scale/pad/pan) e
  acha o nó mais próximo dentro do raio; guarda `hovered_node: Option<usize>` em ExileApp.
- Mostra a info (nome + stats do nó) num pequeno painel sobreposto (div absoluto no canto, ou
  junto ao rato). Stats do nó: `TreeNode.stats` (JsonValue) já vem do `load_tree`, ou
  `passive_node_stats`.

## Regras duras
- Build SEMPRE no DISTROBOX (no host falha em fontconfig; isso NÃO é erro do código):
```sh
distrobox enter exilepanel-dev -- bash -lc 'export PATH=$HOME/.rustup/toolchains/1.95.0-x86_64-unknown-linux-gnu/bin:$PATH; export CARGO_TARGET_DIR=/tmp/app-gpui-target; cd /var/home/fabio/Documents/ExilePanel/ExilePanel/app-gpui && cargo build 2>&1 | tail -25'
```
- `use gpui::{... prelude::*, ...}` obrigatório. NÃO inventes APIs — confirma no fonte OU pergunta.
- NÃO reportes "feito" sem `Finished` (exit 0) no distrobox; diz a VERDADE do build.
- Escreve os checkpoints/dúvidas NA TUA RESPOSTA (o utilizador mostra-mas e eu respondo); não
  dependas de `hc send` (não submete aí). Começa pela A, sprite de UM nó, e checkpoint do decode.
