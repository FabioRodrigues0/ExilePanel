# GPUI Screen Map — inventário por ecrã (Fase 2 + Fase 3)

> Design doc para desbloquear a porta dos ecrãs internos. Fonte: `src/js/`
> (READ-ONLY) + comandos em `src-tauri/src/lib.rs` `generate_handler!`.
> Componentes nomeados segundo `GPUI_TRANSITION.md` §2.2; novos só se faltarem.
>
> Ordem = dificuldade crescente = Fase 3 (§3), com **Price Check** à frente
> (Fase 2). Tree e Skill editor são ecrãs próprios no GPUI (hoje Tree vive
> dentro de Characters; Skill editor é placeholder vazio).

---

## 1. Price Check (overlay) — Fase 2

**Purpose.** Overlay always-on-top sobre o jogo: mostra o item do clipboard,
permite filtrar mods/ilvl/sockets/links, pesquisa trade, guarda preço, e
mostra delta vs o item equipado na build ativa.

**Interactions.**
- Auto-abre via clipboard watcher / hotkey (backend); fechar (×) e auto-hide.
- Checkbox por mod mapeado, base type, ilvl, sockets, links.
- `ModeButton` MIN/MAX por filtro (toggle → exact via 2º clique no mesmo).
- Botão «Procurar com filtros» → `search_by_stats`.
- Guardar preço de uma listagem (💾) → sell-finder.
- Troca de slot no delta (anel esq/dir, dual-wield).
- Scroll / hover mantém a overlay aberta.

**`ui` components.**
`OverlayWindow`, `Panel`, `ItemHeader`, `RarityText`, `RequirementsLine`,
`StatRow`, `Checkbox`, `ModeButton` / `ModeToggle`, `Badge`, `SocketDisplay`,
`Button`, `Table`, `PriceRow`, `CurrencyAmount`, `DeltaChip`, `Spinner`,
`ItemCard` (resultados futuros estilo trade).

**`core` / comandos Tauri de hoje.**
- `search_by_stats`
- `save_listing_price_check`
- (eventos / backend, não invoke da UI): `quick_check_from_clipboard`,
  clipboard watcher → eventos `price-check://item-parsed`,
  `price-check://price-fetched`, `price-check://build-delta`
- ligados à build: `set_active_build`, `get_active_build`, `clear_active_build`,
  `price_check_item_delta` (emitido pelo backend)

**State específico.**
Item parseado atual; modos por mod / ilvl / sockets / links; seleção de
checkboxes; listagens; delta (slots + índice); timers de auto-hide;
`mouseOver` / focus.

---

## 2. Stashes (sell-finder + valor) — Fase 3 #1

**Purpose.** Conta GGG: login, valor de currency (poe.ninja + snapshots),
lista de stash tabs, itens por tab, avaliação «para vender».

**Interactions.**
- Login / logout OAuth.
- Toggle avaliação automática (throttle 5 min) + botão calcular valor.
- Selecionar tab; marcar tabs «dump» (checkbox) para sell-finder.
- «Avaliar p/ vender» (uma tab ou batch das dump).
- Tabela de itens com preço / confiança; refresh histórico de valor.

**`ui` components.**
`ScreenScaffold`, `SidebarNav` (shell), `Panel`, `Button`, `Checkbox`,
`Toggle`, `Table`, `Badge`, `CurrencyAmount`, `PriceRow`, `ItemCard` /
`ItemHeader`, `RarityText`, `Spinner`, `Tooltip`, `TextInput` (filtro local
se portado).

**`core` / comandos.**
`account_login`, `account_logout`, `account_status`, `list_stash_tabs`,
`get_priced_stash_tab`, `get_currency_value`, `evaluate_tab_for_sale`,
`get_value_history`, `get_latest_snapshot`
(also disponível, pouco usado na UI atual: `get_stash_tab`,
`save_item_price_check`).

**State.**
Profile; lista de tabs + cache; tab selecionada; itens da tab; resultado
currency + histórico; dump-tabs set; throttle (`lastCalc` / `lastDone`);
auto-on; progresso de avaliação batch.

---

## 3. Characters — Fase 3 #2

**Purpose.** Importar / listar / abrir personagens; equipamento, skills e
atalhos para build / árvore; upgrades da stash vs gear; relink / delete.

**Interactions.**
- Pesquisa por nome/classe; abrir detalhe; voltar ao picker.
- Import conta (`list_account_characters` + `import_character`) / PoB code.
- Tabs internas: Equipment | Skills | Passives (Passives → ecrã Tree no GPUI).
- Weapon set I/II; pin item tooltip; gem tooltips.
- Painel upgrades: escolher stash tab → `stash_upgrades`.
- Relink, delete, «Ver build» → Calculator; rune lines hover.
- Contribution / source hover em mods.

**`ui` components.**
`ScreenScaffold`, `Panel`, `Button`, `TextInput`, `Tabs`, `Dropdown`,
`ItemCard`, `ItemHeader`, `RarityText`, `SocketDisplay`, `GemTooltip`,
`Tooltip`, `Badge`, `Spinner`, `Collapsible`, `Table`, `DeltaChip`
(upgrades), `CurrencyAmount` (se mostrar preço de upgrade).

**Novos (em falta em §2.2):** `CharacterCard`, `ClassIcon` (arte de classe).

**`core` / comandos.**
`list_saved_characters`, `get_saved_character`, `import_character`,
`import_pob_build`, `list_account_characters`, `delete_saved_character`,
`relink_character`, `account_status`, `account_login`, `get_settings`,
`list_stash_tabs`, `stash_upgrades`, `get_gem_lines`, `rune_lines`,
`source_contribution`, `pob_source_contribution`,
`get_passive_tree` (só arte/meta no picker; tree full no ecrã Tree).

**State.**
Lista de chars; selected; view picker/detail; tab ativa; weapon set;
upgrade tabs/result; caches (tree meta, gem tips); search query; pinned item.

---

## 4. Overview / Dashboard — Fase 3 #3

Dois ecrãs JS hoje (`dashboard` na sidebar, `overview` só por código). No
GPUI o nav pede **Overview**; o Dashboard atual é a landing de conta. Tratar
como um ecrã composto (landing + KPIs da build) ou dois painéis no mesmo
`ScreenScaffold`.

### 4a. Dashboard (landing)

**Purpose.** Conta ligada, 3 personagens recentes, valor da conta + sparkline,
atalho para adicionar personagem (PoB / conta).

**Interactions.** Abrir char → Characters/Calculator; «Ver todas»; modal
add (PoB code ou import); link → Stashes.

**Components.** `ScreenScaffold`, `Panel`, `Button`, `TextInput`,
`CurrencyAmount`, `Badge`, `Spinner` + **`CharacterCard`**, **`ClassIcon`**,
**`ValueSparkline`** (novo).

**Comandos.** `get_settings`, `account_status`, `list_saved_characters`,
`get_passive_tree` (arte), `get_latest_snapshot`, `get_value_history`,
`import_pob_build`.

**State.** game, profile, chars, snapshot, history, tree meta, modal open.

### 4b. Overview (KPIs build)

**Purpose.** Resumo estilo PoB Overview: skill principal + DPS, defesas,
resistências — só leitura de `calculate_character`.

**Interactions.** Escolher personagem (se lista) / refresh; navegação a partir
de Characters.

**Components.** `ScreenScaffold`, `Panel`, `Badge`, `CurrencyAmount` (n/a),
`Spinner`, `RarityText` (n/a) + **`StatTile` / `KpiTile`** (novo),
`Button`.

**Comandos.** `calculate_character`, `list_saved_characters`.

**State.** character name, weapon set (fixado 1 hoje), resultado calc.

---

## 5. Calculator (Build) — Fase 3 #4

**Purpose.** Painel tipo PoB Calcs / Character: recursos, defesas, resists,
skills com DPS, config (enemy/charges/conditions), contribution tooltips,
pin de skill para price-check delta.

**Interactions.**
- Back → Characters; weapon set I/II; Recalcular.
- Abrir/fechar `Collapsible` sections; hover stat → contribution.
- Config toggles/sliders (`set_character_config`).
- Pin skill → `set_active_build`.
- Support deltas / source contribution (PoB ou gamedata).

**`ui` components.**
`ScreenScaffold`, `Panel`, `Button`, `Tabs`, `Collapsible`, `Toggle`,
`Checkbox`, `Slider`, `Tooltip`, `GemTooltip`, `Badge`, `DeltaChip`,
`Spinner`, `ModeToggle` (se aplicável).

**Novos:** `StatTile`, `ConfigPanel`, `SkillRow` / `SkillPin`.

**`core` / comandos.**
`calculate_character`, `get_saved_character`, `set_active_build`,
`set_character_config`, `source_contribution`, `pob_source_contribution`.

**State.**
charName, weaponSet, calc result, gemMap, open accordion keys, pinned skill,
hover tip, config values locais.

---

## 6. Tree (passive tree) — Fase 3 #5 (R4)

**Purpose.** Árvore passiva completa: pan/zoom, alocados, search, power
report (cores + top nodes), timeless jewels. Hoje embutida em Characters →
tab Passives (`passive-tree-view.js`).

**Interactions.**
- Fit; search nó/stat; focus nó da power list.
- Power select (stat) → `node_power` / `pob_node_power` (+ scan/cancel).
- Pan/zoom/drag; hover node tooltip.
- Timeless: `get_character_timeless`.

**`ui` components.**
`ScreenScaffold`, `Panel`, `TextInput`, `Dropdown`, `Button`, `Badge`,
`Tooltip`, `Spinner`, `Table` (power list).

**Novos (críticos):** `PassiveTreeView` (canvas GPU — R4), `PowerList`.

**`core` / comandos.**
`get_passive_tree`, `get_character_timeless`, `node_power`, `node_power_scan`,
`node_power_scan_cancel`, `pob_node_power`, `pob_node_power_scan`,
(`pob_tree_power`, `pob_node_power_batch` disponíveis).

**State.**
tree data + art; allocated hashes; search; power stat; power results; view
transform (pan/zoom); character name; ruthless flag; scan id.

---

## 7. Settings — Fase 3 #6

**Purpose.** Língua, aparência local, conta OAuth, jogo/liga, price-check
on/off + hotkey, logs de erro.

**Interactions.**
- Seg controls: lang, theme, contrast slider, scale slider.
- Account login/logout.
- Game PoE1/PoE2; league dropdown + save.
- PC enabled checkbox; hotkey mods + key + save.
- Logs refresh / clear.

**`ui` components.**
`ScreenScaffold`, `Panel`, `Button`, `Checkbox`, `Toggle` / `ModeButton`
(seg), `Slider`, `Dropdown`, `TextInput`, `Table` (logs), `Badge`, `Spinner`.

**Novos:** `HotkeyEditor`, `ErrorLogList` (ou `Table` chega).

**`core` / comandos.**
`get_settings`, `set_language`, `set_game`, `list_leagues`, `set_league`,
`set_price_check_enabled`, `set_hotkey`, `account_status`, `account_login`,
`account_logout`, `list_error_logs`, `count_error_logs`, `clear_error_logs`.

**State.**
settings snapshot; leagues; account profile; hotkey draft; logs list + count;
appearance (theme/contrast/scale — hoje localStorage JS).

---

## 8. Skill editor — Fase 3 #7

**Purpose.** Planeado (pasta `src/js/modules/skill-editor/` vazia;
`placeholder.js`). Editor de gem links / skill groups fora do Calculator.

**Interactions (alvo).** Editar groups, supports, levels; preview DPS via
`calculate_character` / PoB.

**`ui` components.**
`ScreenScaffold`, `Panel`, `Button`, `Dropdown`, `TextInput`, `SocketDisplay`,
`GemTooltip`, `Collapsible`, `Spinner` + **`SkillRow`**.

**`core` / comandos (provável).**
`get_saved_character`, `calculate_character`, `get_gem_lines`,
`set_character_config`, `pob_load_character` / `pob_stats` (quando existir
persistência de edits).

**State.** character; skill groups editáveis; dirty flag; preview result.

---

## Shell (todas as screens)

**Purpose.** Janela principal: brand + nav + content.

**Components.** `SidebarNav`, `ScreenScaffold`, `IconButton` (collapse),
`Panel`.

**Comandos no boot.** `get_settings` (lang); opcional `account_status`.

**State.** `active_screen`; sidebar collapsed; (futuro) nav arg (char name).

---

## Inventário consolidado de componentes

### Já em §2.2 (reusar)

| Componente | Usado em |
|---|---|
| `Panel` | todos |
| `Button` | todos |
| `IconButton` | shell |
| `Checkbox` | Price Check, Stashes, Calculator, Settings |
| `Toggle` / `ModeButton` | Price Check, Settings, Calculator |
| `Slider` | Settings, Calculator config |
| `Badge` | Price Check, Stashes, Characters, Overview, Tree |
| `Tabs` | Characters, Calculator |
| `Collapsible` | Calculator, Characters |
| `Table` | Price Check, Stashes, Settings, Tree power |
| `Tooltip` | Characters, Calculator, Tree |
| `TextInput` | Characters, Dashboard, Tree, Settings |
| `Dropdown` | Settings, Tree, Skill editor |
| `Spinner` | todos os async |
| `ItemHeader` | Price Check, Stashes, Characters |
| `ItemCard` | Price Check results, Stashes, Characters |
| `StatRow` | Price Check |
| `RequirementsLine` | Price Check |
| `SocketDisplay` | Price Check, Characters, Skill editor |
| `CurrencyAmount` | Stashes, Dashboard |
| `PriceRow` | Price Check, Stashes |
| `RarityText` | Price Check, Stashes, Characters |
| `ModeToggle` | Price Check |
| `DeltaChip` | Price Check, Characters upgrades, Calculator |
| `GemTooltip` | Characters, Calculator, Skill editor |
| `SidebarNav` | shell |
| `ScreenScaffold` | ecrãs internos |
| `OverlayWindow` | Price Check |

### NÃO estão em §2.2 — adicionar a `ui/`

| Componente | Porque |
|---|---|
| `CharacterCard` | Dashboard + Characters picker |
| `ClassIcon` | arte/ícone de classe |
| `ValueSparkline` | histórico valor da conta |
| `StatTile` / `KpiTile` | Overview KPIs |
| `ConfigPanel` | bloco Config do Calculator (PoB-like) |
| `SkillRow` / `SkillPin` | lista de skills + pin p/ price-check |
| `PassiveTreeView` | canvas árvore (R4) — ecrã Tree |
| `PowerList` | ranking de nós por power |
| `HotkeyEditor` | captura de combo em Settings |
| `ErrorLogList` | opcional; `Table` pode bastar |

Nada disto bloqueia o scaffold `app-gpui/` (placeholders). Bloqueia a
implementação real de Overview/Tree/Calculator até o crate `ui` os expor.
