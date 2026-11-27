# Build Editor (app-gpui) — estado 2026-11-25

Editor de build no `app-gpui`: ver e **editar** os 3 aspetos da personagem
(items, gems, árvore) reaproveitando o motor de cálculo do core, com os stats a
acompanhar cada edição. Documento do trabalho desta sessão.

---

## 1. Princípios

- **Reutiliza o calc do core** (`core::calc::calculate`) — zero mudanças ao
  motor. O editor só muta as tabelas que o calc já lê.
- **Game-agnostic** — tudo keyed por `(game, character)`; o que se faz p/ poe1
  herda p/ poe2.
- **Uma só fonte de verdade**: display + cálculo + edição leem as mesmas tabelas
  normalizadas (`core::build_view`), não o `data` JSON cru do import.

---

## 2. Modelo de edição (importante)

**Edita-se a PRÓPRIA personagem importada** (as tabelas normalizadas). NÃO há
rascunho escondido (`__draft__`), abandonado a meio da sessão por decisão do
user.

`ExileApp::apply_edit(cx, |conn, char| op)` aplica uma op de edição à personagem
ativa e recalcula. As ops vivem em `core::build_edit`:

- `set_gem_level`, `set_gem_quality`, `remove_gem`
- `set_passive(node, alloc)`
- `set_item_quality`, `set_mod_values`, `set_mod_active`

> Editar um item, por agora, só **remove/desliga** stats (toggle de mod +
> qualidade). Adicionar/trocar mod ou base ainda NÃO está feito (precisa de BD
> de items — ver §8).

### Item sets (variantes dentro da personagem)

Em vez de criar personagens-cópia em Builds (rejeitado pelo user), há **item
sets** dentro de uma personagem — como o dropdown do PoB-Redux.

- Tabela `character_item_sets(game, character, set_name, active, data JSON, position)`.
- O set **ativo** vive nas tabelas normais (`character_items`,
  `character_socketed`, `character_mod_lines[owner_type='item']` e
  `character_skills`); os outros ficam guardados em `data` (JSON das linhas).
- **Trocar de set = swap**: serializa o set atual p/ a sua linha, carrega o
  alvo nas tabelas. **O calc não muda** (lê sempre o set ativo).
- Um set cobre **items E gems** (o user quis o mesmo sistema p/ as gems).

API (`core::build_edit`): `list_sets`, `active_set`, `ensure_default_set`,
`duplicate_set`, `switch_set`, `delete_set`. UI: barra de chips (`set_bar`) no
header de **Items** e **Gems** — clicar troca, `+ Duplicar` duplica o atual e
passa a editar a cópia (o anterior congela).

Como o re-import só mexe no nome importado (`save_character` faz upsert por
`(game, name)`), os sets sobrevivem ao re-import — guardam-se os tweaks e
compara-se contra o estado novo vindo do jogo.

---

## 3. Read-model (`core::build_view`)

Lê das tabelas normalizadas (mesma fonte do calc):

- `gems(conn, game, char) -> Vec<GemGroup>` — grupos de socket, cada
  `GemView { group, position, name, support, level, quality, granted_effect_id, host_item_id }`.
- `items(conn, game, char) -> Vec<ItemView>` — equipamento, cada
  `ItemView { item_id, slot, rarity, name, base_type, ilvl, quality, corrupted, icon, mods }`
  com `ModLineView { line_index, kind, text, template, values, active }`.
- `allocated(conn, game, char) -> Vec<i64>` — nós da árvore alocados.

---

## 4. Ecrãs (master-detail)

Padrão: lista à esquerda → seleciona → detalhe/edição à direita, na mesma
screen. O screen "Calculator" foi **removido** do nav.

### Gems (`gems_screen.rs`)
- Pilha vertical de skills; card em 3 linhas: **ícone + nome** / **nível +
  qualidade (editáveis, steppers [−][+])** / **ícones dos supports** (só
  ícone, hover mostra qual é).
- Clicar numa skill → **detalhe de dano ao lado** (mesma screen): secções
  Damage / Ailments & DoT / Usage / Critical / Accuracy / Cost, portadas do
  `calculator/ui.js` do Tauri. Dano por tipo colorido, notas.

### Items (`items_screen.rs`)
- **Boneco de equipamento** (doll) no topo — grelha de imagens tipo jogo
  (hover = tooltip, clique = selecionar).
- Lista de todo o equipamento (slot + nome colorido por raridade).
- Selecionar → detalhe/edição à direita (qualidade, ligar/desligar mods).

### Árvore (`passive_tree.rs`)
- **Por fazer.** O atual é só um PoC de perf com ~1500 nós sintéticos, não é a
  árvore real. Precisa da geometria real (Admin) + overlay de `allocated` +
  clique → `set_passive`.

---

## 5. Ícones

O gpui traz `NullHttpClient` por omissão → `img(url)` remoto não funciona.
Solução: **cache local** (`app-gpui/src/icons.rs`).

- `prefetch_icons` (no `start_calc`) varre o snapshot inteiro da personagem
  (`icons::collect_all`, recursivo por `icon`) e descarrega os que faltam
  (reqwest + tokio numa thread) p/ `$XDG_CACHE_HOME/exilepanel/icons/<hash>.png`;
  re-renderiza no fim (`cx.notify`).
- Os ecrãs desenham `img(cached(url))` (ficheiro local, lido por
  `Resource::Path`, sem http) ou um placeholder.
- **Items**: `icon` vem de `character_items.data.$.icon`.
- **Gems**: `character_skills` não guarda ícone → `icons::gem_icons(snapshot)`
  faz mapa nome→URL. `icons::resolve` transforma paths do PoB em
  `cdn.poe2db.tw/image/*.webp`; URLs GGG ficam como estão.

> Só as personagens importadas pela **API** trazem URLs (GGG). As de **PoB** não
> têm — arte derivada da base (ficheiros do jogo, via Admin item-art) fica p/
> depois.

---

## 6. Hover tooltips (estilo FIXO do jogo)

Os tooltips de item/gem replicam a caixa do jogo, por isso usam **cores fixas,
NÃO do theme** (não mudam com o tema — mesma regra do price-check):

- `ItemTip` (`items_screen.rs`, `impl Render`): título por raridade, base, mods
  a azul, qualidade/ilvl/corrupted.
- `GemTip` (`gems_screen.rs`, `impl Render`): nome + papel + nível/qualidade.

gpui `.tooltip(|w, app| app.new(|_| View).into())` só funciona em elementos
**stateful** (precisam de `.id()` único).

---

## 7. Ficheiros

| Ficheiro | O quê |
|---|---|
| `core/src/build_edit.rs` | ops de edição + item sets (export/import/swap) + `copy_character`/`fork_draft` (fork não usado pelo app) |
| `core/src/build_view.rs` | read-model (gems/items/allocated) das tabelas normalizadas |
| `core/src/db.rs` | tabela `character_item_sets` |
| `app-gpui/src/icons.rs` | cache local de ícones + walk do snapshot + resolve |
| `app-gpui/src/items_screen.rs` | ecrã Items: doll, lista, set_bar, item_detail, `ItemTip` |
| `app-gpui/src/gems_screen.rs` | ecrã Gems: pilha, steppers, skill_detail, `GemTip` |
| `app-gpui/src/main.rs` | `apply_edit`, `prefetch_icons`, `item_sets`/`duplicate_item_set`/`switch_item_set`, routing, estado `selected_skill`/`selected_item` |

---

## 8. Por fazer (próxima sessão)

1. **BD de items** (col3 estilo PoB-Redux) + **seletores dropdown por slot** →
   escolher/trocar/adicionar items a testar (e a edição real: add/trocar
   mod/base, não só remover).
2. **"Items in build"** numa tab secundária (o user acha-a menos importante).
3. **Upgrades do stash** — items melhores por slot vindos dos stashes (a
   feature principal; vem depois do acima).
4. **Ícones de chars PoB** (arte derivada da base, Admin item-art).
5. **Árvore editável** (geometria real + alocar/desalocar).

---

## 9. Testes & correr

- `core::build_edit`: 5 testes (fork/draft + `item_sets_duplicate_switch_isolates_edits`).
- `core::build_view`: 4 testes.
- Correr: `distrobox enter exilepanel-dev -- /var/home/fabio/Documents/ExilePanel/ExilePanel/app-gpui/target/debug/app-gpui`
  (abrir uma build **da API** p/ ver arte + doll + hovers).
- Build: `distrobox enter exilepanel-dev -- bash -lc "cd …/app-gpui && cargo build"`.

---

## Pausado

- **Viscera price-check** — filtro de mod não resolvido; o user pausou.
- **Auditoria de calc** (precisão vs PoB) — dados crus em
  `tools/pob-headless/audit-2026-11-25/` (harness PoB imperfeita; fiar só nos
  DPS com `pob_match`). Sinais: DoT baixo (Blight −84%), atributos +10%,
  Fire/LightRes ~−20.
