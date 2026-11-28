# Coordenação (herdr) — lê isto primeiro

O teu id de terminal está em `$HC_TERMINAL_ID`. **Não há orquestrador**: o teu
relatório é **só** o ficheiro `*_RESULTS.md` indicado no fim deste brief (na raiz
do repo). Contexto: feedback do Fábio depois de testar a app GPUI no PoE2. Há **2
agentes em paralelo** no mesmo working tree:

| Brief | Agente | Dono de (só ele edita) |
|---|---|---|
| `BRIEF_FIX_ITEMS_UPGRADES.md` (A) | cursor-agent (ver `hc ls`; o agente do brief B é o t8p) | `app-gpui/src/items_screen.rs`; `app-gpui/src/upgrades_panel.rs` (a fn `for_slot` e novas fns de indicador por slot); `gpui-spike/ui/src/upgrade_card.rs`; novos componentes `gpui-spike/ui/src/upgrade_*.rs`; `core/src/account/upgrades.rs` |
| `BRIEF_FIX_STASH_SCREEN.md` (B) | cursor-agent (t8p) | `app-gpui/src/stash_screen.rs`; `upgrades_panel.rs` **só** `render_stash_section`/`tab_select_options`; `gpui-spike/ui/src/select.rs` (só se o bug do select estiver lá); `gpui-spike/ui/src/valued_item_list.rs`; `core/src/account/wealth.rs` + `src-tauri/src/account/wealth.rs` (só se for preciso expor o item completo) |

Ficheiros partilhados — **só hunks aditivos e mínimos**:
- `app-gpui/src/main.rs`: cada um só acrescenta/edita o estritamente necessário,
  perto do seu código (A: `start_stash_upgrades`/passagem de `upgrades` para o
  ecrã Items; B: região stash `stash_*`, `render_stashes`). Não reformates, não
  reordenes. Relê o ficheiro **imediatamente antes** de cada edição (o outro
  agente também pode estar a mexer).
- `gpui-spike/ui/src/lib.rs`, `core/src/lib.rs`, `core/src/account/mod.rs`: só
  acrescentar o teu `pub mod` / `pub use`.
- `components.rs`, Theme: não editar (reutiliza).
- Se precisares de tocar num ficheiro do outro, **pára** e manda-lhe UMA mensagem
  curta: `hc send <id> "<o que precisas>"` (ids: vê `hc ls`). Segue com outra
  parte sem esperar.

## Regras (Fábio)
- **Tudo o mais component-based possível**: UI reutilizável vai para
  `gpui-spike/ui/src/<novo>.rs` (export aditivo em `lib.rs`); os ecrãs só
  compõem. Antes de criar, vê o que já existe em `gpui-spike/ui/src/`.
- **NÃO** `git commit` / `push` / `checkout` / `restore` / `reset` / `stash`. Há
  muito trabalho por commitar de outros — `git status`/`git diff` antes de editar
  e deixa o dos outros intacto.
- **NÃO** `hc kill` / `hc rm` de terminais que não criaste. **NÃO** mates a app
  `app-gpui` que o Fábio tenha aberta. **NÃO** corras a app (`cargo run`).
- Prazo: app minimamente usável a **11 Dez 2026** (release PoE2). MVP que
  compila > algo grande a meio.
- **ARMADILHA GPUI (já crashou a app)**: NUNCA ler `Entity<ExileApp>`
  (`cx.entity().read(cx)`, `handle.read(cx)`, `read_with` dentro do render) dentro
  do `render` do ExileApp nem em helpers chamados a partir dele — panic
  «cannot read ExileApp while it is already being updated». Passa os dados **por
  valor** (clones) para os componentes/ecrãs. (Dentro de callbacks de `.tooltip()`
  / `cx.listener` / tasks, que correm fora do render, `host.read_with` é ok —
  como já é feito em `items_screen.rs::doll_item_cell`.)

## Build (OBRIGATÓRIO verde, exit 0) — dentro do distrobox
**ATENÇÃO: o target dir agora é `$HOME/.cache/exilepanel-target`** (NÃO
`/tmp/app-gpui-target` — o /tmp é apagado a cada reboot).
```sh
distrobox enter exilepanel-dev -- bash -lc 'export PATH=$HOME/.rustup/toolchains/1.95.0-x86_64-unknown-linux-gnu/bin:$PATH; export CARGO_TARGET_DIR=$HOME/.cache/exilepanel-target; cd /var/home/fabio/Documents/ExilePanel/ExilePanel/app-gpui && cargo build 2>&1 | tail -25'
```
O cargo tem lock no target dir, por isso builds simultâneas dos 2 agentes ficam
em fila (normal; espera). Testes do core: `... cd .../ExilePanel/core && CARGO_TARGET_DIR=$HOME/.cache/exilepanel-core-target cargo test <filtro> 2>&1 | tail -30`.
Se a build falhar num ficheiro que **não é teu** (outro agente a meio), espera
1–2 min e volta a tentar; não o «corrijas» — avisa o dono com `hc send`.

---

# BRIEF A — ITEMS: sugestões de upgrades do stash têm de estar visíveis logo

## Feedback do Fábio (literal)
«items: não sei se realmente está a sugerir porque só aparece se clicar no item,
devia aparecer logo como opção sem que tivesse de clicar no item.»

## Problema
No ecrã Items, os upgrades sugeridos a partir dos stashes só aparecem no painel
de detalhe depois de selecionar/clicar num item (`items_screen.rs::item_detail`
chama `crate::upgrades_panel::for_slot(th, it.slot.as_deref(), upgrades, cx)`).
O utilizador nem sabe que há sugestões. Têm de estar **visíveis imediatamente**,
sem clicar num item.

## O que fazer
1. Lê primeiro: `app-gpui/src/upgrades_panel.rs` (`for_slot`, `card_data`),
   `app-gpui/src/items_screen.rs` (o `item_detail` ~l.1014-1030, a assinatura que
   recebe `upgrades: &UpgradesLoad`, o render principal ~l.1378-1490 e o boneco
   `doll_item_cell` ~l.605), `app-gpui/src/stash_screen.rs` (`UpgradesLoad`,
   `start_stash_upgrades` em `main.rs`), `core/src/account/upgrades.rs`
   (`UpgradeItem`, `slot`, `deltas`), `gpui-spike/ui/src/upgrade_card.rs`.
2. Descobre também **quando** a pesquisa de upgrades corre. Se só corre depois
   de o Fábio abrir o ecrã Stashes e carregar em «procurar», isso também é parte
   do problema: no ecrã Items deve haver um botão/estado claro («Procurar
   upgrades nos stashes») e, se já houver resultado (`UpgradesLoad::Done`), mostrar
   logo. Se a pesquisa já tiver cache, usa-o. Não dispares chamadas de rede
   automáticas pesadas sem ser a pedido; um botão visível chega, mas o resultado
   existente tem de aparecer sem cliques adicionais.
3. UI no ecrã Items **sem item selecionado**:
   - **Indicador por slot** no boneco (`doll_item_cell` / células do boneco):
     um pequeno badge/ponto (ex. «▲ 3») nos slots que têm upgrade(s) disponível,
     com o maior ganho. Hover no badge → tooltip/lista curta dos melhores
     upgrades desse slot.
   - **Painel «Upgrades sugeridos»** visível no ecrã Items (por exemplo por baixo
     ou ao lado do boneco / na zona do inventário), com os top N upgrades
     (agrupados por slot ou ordenados por ganho), usando `upgrade_card`. Estados:
     a carregar (spinner), sem resultados, erro, e «ainda não procuraste».
   - Ao selecionar um item, o detalhe pode continuar a mostrar os upgrades daquele
     slot (já existe) — mantém.
4. Componentes reutilizáveis em `gpui-spike/ui/src/` (ex. `upgrade_badge.rs`
   para o indicador e/ou `upgrade_list.rs`); `items_screen.rs` só compõe.
   Os dados de upgrades chegam ao Items **por valor/referência já passada** (como
   `upgrades: &UpgradesLoad` hoje) — respeita a armadilha do `Entity<ExileApp>`.
5. Mantém o PoE2 não-bloqueado: se for PoE2 (API de stash fechada) mostra
   mensagem clara em vez de painel vazio.

## Aceitação
- Abrir o ecrã Items → vê-se de imediato (sem clicar em nenhum item) se há
  upgrades sugeridos / como os procurar, e indicadores nos slots com upgrade.
- Build verde (comando acima). Sem panics de leitura de `Entity<ExileApp>`.
- Sem commit.

## Entrega
Escreve `BRIEF_FIX_ITEMS_UPGRADES_RESULTS.md` na raiz do repo: o que mudou
(ficheiros, componentes novos), como testar à mão, estado da build, o que ficou
por fazer. Termina com uma linha «FEITO» ou «PARCIAL: …».

---

# Feedback 28 nov 11:55 (Fábio, depois de ver a app antes de sair de casa)

Isto é **trabalho extra** sobre o que já está em `BRIEF_FIX_ITEMS_UPGRADES_RESULTS.md` (FEITO). Não desfaças o painel/badges. Acrescenta isto e, quando acabares, **actualiza** o RESULTS (secção nova «Feedback 28 nov 11:55») + build verde + sem commit.

## a) Hover com tooltip completo do item
O item que aparece no ecrã Items tem de ter hover com o tooltip completo (`ItemTip`, o mesmo do boneco / do sell-finder do Stashes). Isto aplica-se a:
- as linhas / lista de itens equipados (e quaisquer rows de item no ecrã Items que ainda não tenham tooltip);
- os itens sugeridos como upgrade (cartões de `upgrade_card` / painel «Upgrades sugeridos» / lista no detalhe do slot).

Reutiliza `ItemTip`. Se o cartão de upgrade ainda não tiver o item completo (mods, raridade, ícone, base…), estende os dados de forma aditiva (core `UpgradeItem` e/ou o que o painel já tem). Sem duplicar o tooltip. Dados passam **por valor**. Armadilha: nunca leias `Entity<ExileApp>` no render.

## b) Comparações uma por linha
As comparações (deltas de stats vs o item equipado) estão todas numa linha. Têm de aparecer **uma por linha**. Provavelmente em `gpui-spike/ui/src/upgrade_card.rs` (`UpgradeDeltaLine` / o layout do cartão) e/ou onde o detalhe mostra os deltas. Corrige o layout, não o cálculo.

## c) Ícone / arte do item ao lado
Mostra o ícone/arte do item ao lado (lista de items no ecrã Items e as sugestões de upgrade), para ser mais fácil encontrar o item certo.
- Verifica se a API de stash/character já traz `icon` (URL). O boneco já usa `item_ico` em `items_screen.rs` — reutiliza / extrai para `gpui-spike/ui` se ainda não estiver lá.
- GPUI tem `img()` com URLs/paths; se precisares, cache em disco. Componente reutilizável no kit (`item_icon` ou similar). Se a URL não vier no `UpgradeItem`, acrescenta o campo a partir dos dados da API.

## Aceitação
- Hover no item da lista / no upgrade sugerido → tooltip completo estilo jogo.
- Deltas visíveis um por linha.
- Ícone visível ao lado do nome (quando a API tem `icon`).
- Build verde com `CARGO_TARGET_DIR=$HOME/.cache/exilepanel-target` (comando no topo do brief). Sem commit. Não corras a app (`cargo run`) — o Fábio pode ter uma instância aberta; não a mates.
- Actualiza `BRIEF_FIX_ITEMS_UPGRADES_RESULTS.md` e termina a secção nova com «FEITO» ou «PARCIAL: …».

---

# Feedback 28 nov 17:27 (Fábio)

Literal: «dantes havia upgrades agora já não tem upgrades? não aparecem quando carrego em procurar eles, mas nem devia ter que procurar porque a intenção é eu descobrir que tenho um upgrade por a app me avisar, não eu ir verificar se tem ou não.»

Isto é trabalho extra sobre o que já está em `BRIEF_FIX_ITEMS_UPGRADES_RESULTS.md`. Não desfaças o painel/badges/`item_icon`/deltas por linha/ItemTip. Acrescenta isto e, quando acabares, **actualiza** o RESULTS (secção nova «Feedback 28 nov 17:27») + build verde + sem commit.

## Coordenação (obrigatório)
Há 3 frentes no mesmo tree. **Não sobrescrevas, não reverts, não reformates** o trabalho dos outros:
- **Cline (t96)** — brief `BRIEF_OVERVIEW.md`, **já acabou**. Único ficheiro: `app-gpui/src/overview_screen.rs`. Não o edites.
- **t8p (B)** — `app-gpui/src/stash_screen.rs`, `valued_item_list.rs`, wealth/sell-finder (grid, ícones, raridade). Tu não és dono desses.
- `main.rs`: só hunks aditivos mínimos na tua zona (`start_stash_upgrades`, auto-scan). Relê imediatamente antes de editar.

## a) Porquê o «Procurar upgrades nos stashes» não devolve nada — investiga e corrige
O Fábio viu o painel «Upgrades sugeridos» e carregou em Procurar: não aparecem upgrades (dantes havia). Encontra a causa raiz e descreve-a no RESULTS. Pistas a verificar (não assumas só uma):
1. **Continuação após fetch das tabs:** `start_items_upgrade_search` em `upgrades_panel.rs`, no ramo `TabsLoad::Idle|Err`, só chama `start_tabs_fetch` e **não** dispara `start_stash_upgrades` quando as tabs acabam. Já estava em «Por fazer» no RESULTS. Um 1º clique pode ficar em Idle/Loading para sempre em upgrades.
2. **Só uma tab, e costuma ser currency:** `start_stash_upgrades` em `main.rs` faz `get_tab` de **um** `tab_id`. O fallback é `upgrades_tab_id` ou `tabs.first()`. Na lista do Fábio a 1ª tab é `$$` (CurrencyStash) — essa tab não tem gear, o scan devolve vazio. A pesquisa deve varrer as tabs relevantes (todas as de equipamento, ou todas excepto currency/map/fragment se fizer sentido), não só a primeira.
3. **Gate PoE1:** há early-return se `auth::game() != "poe1"`. O Stashes dele já listou 22 tabs e wealth — os dados existem. Se o jogo em Settings for PoE2, o botão pode falhar ou a mensagem não ser óbvia. Mensagem clara se a API estiver mesmo bloqueada; se as tabs já carregam, o scan deve usá-las.
4. Filtro de scoring demasiado agressivo, items da tab não passados, `active_char_name` em falta, ou regressão do feedback 12:01 (remoção do Select de tab no Stashes). Confirma no código, não adivinhes.

## b) A app é que avisa — scan automático, sem o Fábio ter de procurar
A intenção: a app avisa que há um upgrade, não o utilizador ir verificar. Quando os dados de personagem/build **e** das tabs de stash estão carregados (e quando se actualizam / refresh), corre o scan sozinho. O painel «Upgrades sugeridos» e os badges «▲ N» nos slots mostram resultados **sem nenhum clique**. O botão «Procurar…» fica só como refresh manual (ou remove-o se o auto-scan for fiável). Não dispares pedidos de rede em ciclo a cada frame; um scan por conjunto de dados (e outro no refresh) chega. Respeita a armadilha do `Entity<ExileApp>` (nunca o leias no render).

## Aceitação
- Abrir Items com build + stash disponíveis → upgrades/badges aparecem sozinhos (ou spinner → resultados), sem clicar.
- «Procurar» (se existir) como refresh também devolve resultados quando os há.
- Causa raiz no RESULTS. Build verde com `CARGO_TARGET_DIR=$HOME/.cache/exilepanel-target` (comando no topo do brief). Sem commit. Não corras a app (`cargo run`) nem mates instâncias do Fábio (há uma `app-gpui` e o Path of Exile abertos).
- Actualiza `BRIEF_FIX_ITEMS_UPGRADES_RESULTS.md` e termina a secção com «FEITO» ou «PARCIAL: …».

## Commit (regra 28 nov 17:32, Fábio)
Quando acabares, **faz commit** do que tu mudaste. Sem `push`.
- `git add` **só** os ficheiros que tu alteraste nesta tarefa (não `git add -A`).
- Mensagem clara que nomeie o brief (ex. «Items: scan automático de upgrades (BRIEF_FIX_ITEMS_UPGRADES, feedback 17:27)» ou o equivalente do Stashes).
- **Nunca** incluir: `gamedata.db`, `src-tauri/resources/pob2/`, cache `.impeccable`.
- **Não** incluir `app-gpui/src/overview_screen.rs` (Cline, BRIEF_OVERVIEW.md — o Cline faz o commit dele).
- **Não** incluir o trabalho do outro agente (t8t ↔ t8p). Se `main.rs` tiver hunks dos dois, adiciona o ficheiro só se os teus hunks estiverem lá e o outro já tiver commitado os dele, ou deixa o `main.rs` para o que acabar em último com um commit que descreva só a tua parte e não reverte a do outro.
- Não `commit --amend` de commits que não são teus. Não `restore`/`checkout`/`reset` de ficheiros alheios.
