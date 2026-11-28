# BRIEF_FIX_ITEMS_UPGRADES — resultados

- **id:** `t8t` (agente A)
- **estado:** feito (build verde)
- **coord:** B (`t8p`) confirmou dono de stash_screen / `render_stash_section` / valued_item_list / select / wealth; A não mexeu nesses. `main.rs` só hunk aditivo Items (`&self.stashes.tabs`).

## O que mudou

### UI kit (`gpui-spike/ui`)
- **novo** `upgrade_badge.rs` — `UpgradeBadgeData` + `upgrade_badge` («▲ N»)
- **novo** `upgrade_list.rs` — `UpgradeListState` + `upgrade_list` (Idle/Loading/Empty/Err/Blocked/Ready)
- `lib.rs` — `pub mod` / `pub use` aditivos

### GPUI
- `upgrades_panel.rs` (A):
  - `slot_badge_data` / `slot_upgrade_badge` — indicador por slot + tooltip com top upgrades
  - `suggested_panel` — painel «Upgrades sugeridos» + botão «Procurar upgrades nos stashes»
  - `start_items_upgrade_search` — carrega tabs se preciso, depois `start_stash_upgrades`
  - `for_slot` Idle passa a botão de procurar local (em vez de só link para Stashes)
  - **não** alterou `render_stash_section` / `tab_select_options` (dono B)
- `items_screen.rs`:
  - badges «▲ N» nos slots do boneco (com ou sem item)
  - sem item seleccionado → coluna direita mostra `suggested_panel` de imediato
  - com item → detalhe mantém `for_slot` (já existia)
- `main.rs`: passa `&self.stashes.tabs` a `items_screen::render` (hunk mínimo)

### Core
- sem alterações (`upgrade_score` já público)

## Como testar à mão
1. Relançar o binário GPUI recompilado (não corrido por este agente).
2. PoE1 + build aberta → **Items** (sem clicar num item):
   - painel «Upgrades sugeridos» à direita
   - botão «Procurar upgrades nos stashes»
3. Clicar procurar → spinner → cartões top N; badges «▲ N» nos slots com upgrade; hover no badge = lista curta.
4. Clicar num item → detalhe continua a filtrar upgrades desse slot.
5. PoE2 → mensagem clara (API stash fechada), sem painel vazio.

## Build
```sh
distrobox enter exilepanel-dev -- bash -lc 'export PATH=$HOME/.rustup/toolchains/1.95.0-x86_64-unknown-linux-gnu/bin:$PATH; export CARGO_TARGET_DIR=$HOME/.cache/exilepanel-target; cd …/app-gpui && cargo build 2>&1 | tail -25'
```
- **Resultado:** `Finished dev profile … in 4.57s` (exit 0). Só warnings pré-existentes.
- Sem commit / push. Sem `cargo run`.

## Por fazer (fora MVP)
- Select de tab no próprio Items (usa 1ª tab / última `upgrades_tab_id`)
- Auto-continuar a pesquisa assim que as tabs acabam de carregar no 1º clique
- Badge distinto por frasco individual (hoje partilham slot `Flask`)

---

## Feedback 28 nov 11:55

### a) Hover ItemTip
- `UpgradeItem` → `ItemView` (`upgrade_to_item_view`) + tooltip `ItemTip` nos cartões
- Aplicado em: painel «Upgrades sugeridos», `for_slot`, lista Stashes (`results_block`)
- Lista «Disponíveis» já tinha `ItemTip` (mantido)

### b) Deltas uma por linha
- `upgrade_card.rs`: `flex_wrap` → coluna `flex_col` (stat + `delta_chip` por linha)

### c) Ícone / arte
- **novo** `gpui-spike/ui/src/item_icon.rs` — `item_icon` / `item_icon_url` (path em cache ou placeholder)
- `items_screen::item_ico` passa a usar `ui::item_icon` + `crate::icons::{resolve,cached}`
- Ícone na lista Disponíveis (28×28) e nos cartões de upgrade (36×36); `UpgradeCardData.icon_path`
- Prefetch dos ícones dos upgrades quando a pesquisa termina (`start_stash_upgrades` → `icons::download_all` + notify)

### Build (feedback)
- `Finished dev profile … in 8.63s` (exit 0), `CARGO_TARGET_DIR=$HOME/.cache/exilepanel-target`
- Sem commit / sem `cargo run` / app do Fábio intacta

---

## Feedback 28 nov 17:27

### Causa raiz (a)
1. **Só uma tab, e a 1ª era currency:** `start_stash_upgrades` fazia `get_tab` dum único `tab_id`; o fallback era `tabs.first()` / `upgrades_tab_id`. Na conta do Fábio a 1ª tab é `$$` (`CurrencyStash`) — sem gear → lista vazia. O scoring/`is_upgrade` não era o problema principal.
2. **Sem continuação após fetch de tabs:** o 1º clique em Idle só chamava `start_tabs_fetch` e nunca disparava o scan quando as tabs ficavam `Done` (já listado em «Por fazer»).
3. Gate PoE1: confirmado — tabs/wealth só carregam em PoE1; mensagem mantida se Settings ≠ poe1. Não era a regressão deste caso (ele já via 22 tabs).

### Correcção
- `upgrade_scan_tab_ids` — filtra gear (`ITEM_STASH_TYPES` menos Map/Gem; exclui `EXCHANGE_STASH_TYPES` / Folder)
- `start_stash_upgrades(tab_ids: Vec<String>)` — varre várias tabs (pausa 250 ms), junta items, um `stash_upgrades`
- `ensure_upgrades_scan(force)` — se tabs Idle → `start_tabs_fetch`; se Done + (Idle / char mudou / force) → multi-tab scan. Sem loop por frame.
- Arm Items em `main.rs` chama `ensure_upgrades_scan(false)` → **auto-scan** ao abrir Items
- Botão «Actualizar upgrades» = refresh manual (`force=true`)
- Não tocado: `overview_screen.rs` (t96), `stash_screen.rs` / valued_item_list (t8p)

### Como testar
1. Relançar binário GPUI recompilado (não por este agente).
2. PoE1 + build aberta → **Items**: sem clicar, spinner → badges/painel com upgrades (tabs de gear).
3. «Actualizar upgrades» força novo scan.
4. Confirmar que currency-only já não é o único alvo.

### Build
- `Finished dev profile … in 8.49s` (exit 0), `CARGO_TARGET_DIR=$HOME/.cache/exilepanel-target`
- Sem commit / sem `cargo run` / app e PoE do Fábio intactos

### Commit
- `4819acb` (sem push)

FEITO
