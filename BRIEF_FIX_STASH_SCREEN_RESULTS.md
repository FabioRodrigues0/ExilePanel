# BRIEF_FIX_STASH_SCREEN — resultados

- **id:** `t8p` (cursor-agent)
- **estado:** FEITO (build verde)

## Causa raiz do select

`ExileApp::render` chama `stashes.on_enter` a **cada frame** na tab Stashes, e
`on_enter` → `sync_upgrades_select` → `Select::set_selected`, que fazia
`open = false`. O dropdown abria no clique e era fechado no render seguinte —
o mesmo padrão já documentado em `ensure_leagues_loaded` («senão fecha o menu a
cada frame»).

Contribuição secundária: o menu era `absolute` + `deferred` **dentro** do
`overflow_y_scroll` do ecrã Stashes, por isso podia ficar cortado / sem hit-test.

## O que mudou

### Select (`gpui-spike/ui/src/select.rs`)
- `set_selected`: no-op se o id já é o seleccionado (não fecha o menu).
- Menu via `deferred(anchored(…))` (padrão PopoverMenu do Zed) para escapar ao
  overflow dos ancestors; lista com scroll próprio.

### Stash (`app-gpui/src/stash_screen.rs`)
- Fingerprint das opções (`upgrades_select_fp`): só re-sincroniza o Select quando
  a lista de tabs muda.
- Sell-finder: hover com `ItemTip` (reutilizado de `items_screen`, sem contrib).

### Valued list (`gpui-spike/ui/src/valued_item_list.rs`)
- `ValuedItem.tooltip: Option<ValuedItemTooltip>` (callback genérico).
- Linhas com `.id` + `.tooltip` quando há tip.

### Core (`core/src/account/wealth.rs`)
- `SellItem` aditivo: `corrupted` + `implicit/explicit/enchant/rune_mods` (texto)
  para o tooltip. `src-tauri` só re-exporta — sem mudança de wiring.

### Colateral mínimo (build bloqueada pelo agente A, já finished)
- `upgrade_list.rs`: import `error_text`/`muted_hint` de `stat_card` (não
  `components`).
- `main.rs`: `doll(…, &self.stashes.upgrades, …)` no Overview (assinatura nova
  do Items).

## Como testar à mão

1. Relançar o binário GPUI recompilado (PoE1, com build activa).
2. **Stashes** → secção Upgrades → abrir o Select de tab → escolher outra tab:
   o rótulo muda; «Procurar upgrades» usa essa tab.
3. Clicar numa tab à esquerda → sell-finder lista items → **passar o rato** numa
   linha: tooltip estilo jogo (nome, base, ilvl, mods, corrupted).
4. Lista de tabs à esquerda continua a avaliar a tab ao clique.

## Build

```sh
distrobox enter exilepanel-dev -- bash -lc \
  'export PATH=$HOME/.rustup/toolchains/1.95.0-x86_64-unknown-linux-gnu/bin:$PATH;
   export CARGO_TARGET_DIR=$HOME/.cache/exilepanel-target;
   cd …/app-gpui && cargo build'
```

- **Resultado:** `Finished dev profile …` — **EXIT:0**
- Sem `cargo check` Tauri (só re-export; campos aditivos em Serialize).
- Sem commit.

## Por fazer / fora de âmbito

- Properties/requirements GGG no `SellItem` (tooltip sem Armadura/reqs por agora).
- PoE2 stash API ainda bloqueada.

---

## Feedback 28 nov 12:01

### Pedido
- Remover secção upgrades do ecrã Stashes (só Items).
- Em Stashes, cada item: valor estimado **ou** «sem valor».

### Mudanças
- `stash_screen::render`: sem `render_stash_section`; wealth + histórico + tabs/sell.
- Removidos Select de upgrades / `sync_upgrades_select` / `upgrades_tab_select`.
- Removidos `render_stash_section`, `results_block`, `tab_select_options` de
  `upgrades_panel.rs` (dono B; `for_slot` intacto).
- `main.rs`: `on_enter(cx)` e `stash_screen::render(theme, stashes, cx)` sem char.
- `wealth::value_items_for_sale`: inclui items sem preço (`source: "none"`,
  `value: 0`); ordenação com valor primeiro.
- Sell-finder: label `{valor} {currency}` ou **«sem valor»**; badges
  «N com valor» / «N sem valor»; tooltip `ItemTip` mantido.
- Avisado `t8t`: estado `upgrades`/`tabs` no `StashScreen` continua para Items.

### Testar à mão
1. **Stashes**: sem bloco «Upgrades para …».
2. Clicar tab → lista com preços e linhas «sem valor»; hover = tooltip.
3. **Items**: painel upgrades / procurar continua a funcionar.

### Build
- `Finished dev profile … in 7.83s` — **EXIT:0**
  (`CARGO_TARGET_DIR=$HOME/.cache/exilepanel-target`)
- Sem commit / sem `cargo run`.

---

## Feedback 28 nov 17:27

### Pedido
(c) ícone · (d) nome com cor da raridade · (e) tabs estreitas · (f) grelha ~3 colunas ·
env `EXILEPANEL_START_STASH_TAB` p/ prints sem clicar. Sem desfazer 12:01.

### Mudanças
- **novo** `gpui-spike/ui/src/item_grid.rs` — `valued_item_card` / `valued_item_grid`
  (ícone via `item_icon`, nome com `theme.rarity`, valor/«sem valor», tooltip).
- `ValuedItem`: campos aditivos `rarity` + `icon_path`; lista também usa ícone/raridade.
- `stash_screen`:
  - coluna Tabs `w(148)`; type truncado; sell-finder em grelha ~3 cols (`flex_wrap`).
  - prefetch de ícones ao concluir `evaluate_tab_for_sale`.
  - `EXILEPANEL_START_STASH_TAB` (id | nome | índice) → `start_sell_eval` **uma vez**
    quando as tabs estão `Done` (`start_stash_tab_applied`).
- Sem upgrades neste ecrã; `overview_screen` / Items / `for_slot` / `suggested_panel`
  não tocados. `main.rs` sem hunk neste passo.

### Testar à mão
1. Relançar binário (ou `EXILEPANEL_START_TAB=Stashes` +
   `EXILEPANEL_START_STASH_TAB=0` / nome da tab).
2. Tabs estreitas à esquerda; grelha à direita com arte + nome colorido + valor.
3. Hover = `ItemTip`. Sem secção upgrades.

### Build
- `Finished dev profile … in 10.81s` — **EXIT:0**
  (`CARGO_TARGET_DIR=$HOME/.cache/exilepanel-target`)
- Sem `cargo run` / app do Fábio e PoE intactos.

### Commit
- `8777bcb` `feat(stash): grid, icons, rarity, auto-tab (BRIEF_FIX_STASH_SCREEN)`
- Só ficheiros B (stash_screen, wealth, select, valued_item_list, item_grid,
  item_icon, bar_chart, stat_card, briefs). **Sem** `main.rs` (partilhado com
  t8t), **sem** items/upgrades_panel/upgrade_*, **sem** overview / .impeccable.
- Sem push.

FEITO
