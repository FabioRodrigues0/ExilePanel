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

# BRIEF B — STASHES: (1) select de tab não funciona; (2) hover com tooltip nos itens da tab

## Feedback do Fábio (literal)
- «em stashes: o select de escolher a tab não funciona então não consigo mudar a
  tab para procurar»
- «stashes: itens que aparecem na tab quando clicas na tab tem que deixar dar
  hover no item, porque saber qual é o item apenas pelo nome é complicado»

## Fix 1 — o select de tab não funciona
Há (pelo menos) dois sítios onde se escolhe tab em `app-gpui/src/stash_screen.rs`:
- o `Select` («upgrades_tab_select», `sync_upgrades_select`, subscrito com
  `SelectEvent::Changed`) usado em `upgrades_panel::render_stash_section` para
  escolher em que tab procurar upgrades;
- a lista «Tabs» à esquerda (`tabs_and_sell`, `selectable_row` → `start_sell_eval`).
Tarefa: **reproduz/descobre porquê não muda** (lê `gpui-spike/ui/src/select.rs`:
o dropdown abre? o menu fica por baixo/cortado por overflow/z-order? o clique
numa opção não emite `SelectEvent::Changed`? `set_selected` é chamado a cada
`sync_upgrades_select` e repõe sempre a primeira opção/valor antigo? as
`tab_select_options` ficam vazias?). Corrige a causa raiz (no `select.rs` se o
bug for do componente — é reutilizável, mantém a API — ou no ecrã). Garante:
abrir o dropdown, escolher outra tab, o valor mostrado muda **e**
`upgrades_tab_id` actualiza **e** a pesquisa de upgrades usa essa tab. Se também
a lista de tabs à esquerda tiver bug de clique, corrige-o. Sem gambiarras que
repõem o estado a cada render.

## Fix 2 — hover com tooltip do item nos itens listados da tab
Quando se clica numa tab, o sell-finder lista os itens (`valued_item_list` com
`ValuedItem {name, subtitle, source, value_label}`) só por nome. Tem de haver
**hover com o tooltip completo do item**, igual ao do ecrã Items.
- Reutiliza o tooltip existente: `ItemTip` em `app-gpui/src/items_screen.rs`
  (`pub(crate) struct ItemTip`, `ItemTip::new(item_view, theme, contrib_key,
  header, host_obs, cx)`, usado em `.tooltip({...})` em `doll_item_cell`) — ver
  também o card tipo-jogo `item_card`/helpers em `main.rs` (~l.4867) e o
  `seller_tip` do Trade (~l.5167-5211). **Não dupliques**: se `ItemTip` for
  demasiado acoplado ao ecrã Items, extrai o que for preciso para um componente
  em `gpui-spike/ui/src/` (ou torna-o `pub(crate)` e reutilizável), mantendo o
  ecrã Items a funcionar (o agente A é dono de `items_screen.rs`: se tiveres de
  editar esse ficheiro, só o mínimo e avisa-o com `hc send`).
- Dados: `evaluate_tab_for_sale` (core `account/wealth.rs`) devolve itens
  avaliados (`r.items`) com nome/ilvl/source/valor. Verifica se traz o item
  completo (mods, tipo, raridade, ícone, etc.) ou só um resumo. Se faltar,
  estende o resultado com o item da API da GGG (ou o `ItemView` equivalente) de
  forma aditiva — core + `src-tauri/src/account/wealth.rs` partilham a lógica,
  não partas o Tauri (`cargo check` em src-tauri com `CARGO_TARGET_DIR=$HOME/.cache/tauri-target` se mexeres lá).
- `ValuedItem`/`valued_item_list` (em `gpui-spike/ui/src/valued_item_list.rs`)
  deve ganhar suporte opcional a tooltip por linha (ex. um callback/`Option<Arc<dyn Fn(&mut App)->AnyView>>`
  ou um campo com o item), de forma genérica e reutilizável; também os itens da
  lista de upgrades (`upgrade_card`) podem beneficiar se for barato — opcional.
- Armadilha: o callback do tooltip corre fora do render, por isso pode usar
  `host.read_with(...)` para o tema; mas a **construção das linhas** no render
  tem de receber dados por valor.

## Aceitação
- No ecrã Stashes: o select de tab abre, muda de tab, e a pesquisa de upgrades
  usa a tab escolhida. Clicar numa tab da lista continua a avaliar a tab.
- Passar o rato por cima de um item da lista do sell-finder mostra o tooltip do
  item (mods, raridade, etc.) como nos Items.
- Build verde (comando acima). `cargo check` do Tauri verde se tocares no
  `src-tauri`. Sem commit.

## Entrega
Escreve `BRIEF_FIX_STASH_SCREEN_RESULTS.md` na raiz do repo: causa raiz do bug
do select, o que mudou (ficheiros/componentes), como testar à mão, estado da
build, o que ficou por fazer. Termina com uma linha «FEITO» ou «PARCIAL: …».

## Feedback 28 nov 12:01 (Fábio)
- Remover do ecrã Stashes a indicação/secção de upgrades (render_stash_section do upgrades_panel). Upgrades só aparecem no ecrã Items.
- Em Stashes, cada item só precisa de indicar se tem valor ou não (preço/valor estimado ou "sem valor").
- Não mexer em items_screen.rs nem upgrades_panel.rs::for_slot (são do t8t). Build verde com CARGO_TARGET_DIR=$HOME/.cache/exilepanel-target, atualizar BRIEF_FIX_STASH_SCREEN_RESULTS.md. Sem commit.

---

# Feedback 28 nov 17:27 (Fábio)

Literal (Stashes): «devia aparecer também o icon do item, e além de aparecer a art o nome devia estar com a raridade estão todos a branco, coluna das tabs a escolher devia ser bem mais estreita, e a dos items ter em grid, com possivelmente 3 colunas de items.»

Isto é trabalho extra sobre o FEITO anterior (incl. 12:01: sem secção upgrades no Stashes; cada item com valor ou «sem valor»). Não desfaças isso. Actualiza `BRIEF_FIX_STASH_SCREEN_RESULTS.md` (secção nova «Feedback 28 nov 17:27») + build verde + sem commit.

## Coordenação (obrigatório)
Há 3 frentes no mesmo tree. **Não sobrescrevas, não reverts, não reformates** o trabalho dos outros:
- **Cline (t96)** — brief `BRIEF_OVERVIEW.md`, **já acabou**. Único ficheiro: `app-gpui/src/overview_screen.rs`. Não o edites.
- **t8t (A)** — `items_screen.rs`, `upgrades_panel.rs` (`for_slot` / `suggested_panel` / auto-scan), `upgrade_card.rs`. Tu não és dono desses.
- `main.rs`: só hunks aditivos mínimos na tua zona (stash / sell-finder). Relê imediatamente antes de editar.
- Reutiliza `gpui-spike/ui` (`item_icon.rs`, `Theme::rarity`, componentes). Ecrã só compõe.

## c) Ícone / arte ao lado de cada item
No sell-finder (e qualquer lista de items do ecrã Stashes), mostra o ícone/arte ao lado. Reutiliza `gpui-spike/ui/src/item_icon.rs` (`item_icon` / `item_icon_url`) e o cache `crate::icons` (já usado no Items). Se o `SellItem` ainda não tiver `icon`, acrescenta o campo a partir da API (aditivo; não partas o Tauri).

## d) Nome com a cor da raridade
Os nomes estão todos brancos. Usa `theme.rarity(...)` (já existe: normal/magic/rare/unique/currency/gem/…). Precisas da raridade no `SellItem` / `ValuedItem` (campo aditivo). Não inventes cores novas.

## e) Coluna das tabs bem mais estreita
A lista de tabs à esquerda ocupa demasiado. Estreita-a (largura máxima pequena; o nome da tab pode truncar com tooltip nativo ou o type_line). A área dos items ganha o espaço.

## f) Área dos items em grelha (~3 colunas)
Em vez duma lista de linhas, uma grelha de **cerca de 3 colunas** de cartões: ícone + nome colorido pela raridade + valor ou «sem valor». Hover com `ItemTip` mantido (callback fora do render). Preferível um componente reutilizável em `gpui-spike/ui` (ex. `item_grid.rs` / extensão de `valued_item_list.rs`) — não dupliques o tooltip. Se a janela for estreita, 3 → 2 colunas é aceitável.

## Env de teste (para prints sem clicar)
No GNOME Wayland não conseguimos clicar nas tabs com o rato de forma fiável (e o Path of Exile está aberto). Acrescenta uma env var de dev, por exemplo `EXILEPANEL_START_STASH_TAB` (id, nome ou índice da tab), que no arranque do ecrã Stashes selecciona/avalia essa tab automaticamente (como o sell-finder após um clique). Não dispares isto em loop a cada frame.

## Aceitação
- Stashes: tabs estreitas; items em grelha ~3 colunas; ícone visível; nome na cor da raridade; valor ou «sem valor»; tooltip no hover.
- Sem secção de upgrades neste ecrã (fica no Items).
- Build verde com `CARGO_TARGET_DIR=$HOME/.cache/exilepanel-target`. Sem commit. Não corras a app nem mates instâncias do Fábio (há uma `app-gpui` e o Path of Exile abertos).
- Actualiza `BRIEF_FIX_STASH_SCREEN_RESULTS.md` e termina a secção com «FEITO» ou «PARCIAL: …».

## Commit (regra 28 nov 17:32, Fábio)
Quando acabares, **faz commit** do que tu mudaste. Sem `push`.
- `git add` **só** os ficheiros que tu alteraste nesta tarefa (não `git add -A`).
- Mensagem clara que nomeie o brief (ex. «Items: scan automático de upgrades (BRIEF_FIX_ITEMS_UPGRADES, feedback 17:27)» ou o equivalente do Stashes).
- **Nunca** incluir: `gamedata.db`, `src-tauri/resources/pob2/`, cache `.impeccable`.
- **Não** incluir `app-gpui/src/overview_screen.rs` (Cline, BRIEF_OVERVIEW.md — o Cline faz o commit dele).
- **Não** incluir o trabalho do outro agente (t8t ↔ t8p). Se `main.rs` tiver hunks dos dois, adiciona o ficheiro só se os teus hunks estiverem lá e o outro já tiver commitado os dele, ou deixa o `main.rs` para o que acabar em último com um commit que descreva só a tua parte e não reverte a do outro.
- Não `commit --amend` de commits que não são teus. Não `restore`/`checkout`/`reset` de ficheiros alheios.
