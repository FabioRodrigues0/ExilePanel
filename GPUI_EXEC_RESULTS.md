# GPUI execution results (append-only)

## 2026-11-20 — agent: screen-map + app-gpui scaffold

### What changed
- Created design doc `GPUI_SCREEN_MAP.md`: per-screen purpose, interactions,
  `ui` components (§2.2), Tauri→`core` command names, screen state; order =
  Fase 2 Price Check then Fase 3 easiest→hardest; consolidated component list
  with gaps vs §2.2 flagged.
- Scaffolded independent `app-gpui/` bin: window + local SidebarNav (7 items)
  switching placeholders via `cx.listener`; local theme tokens (hex from
  `gpui-spike/ui/src/theme.rs`); Fontin SmallCaps embedded from
  `../src/fonts/fontin-smallcaps.ttf`. No deps on `ui`/`core`.

### Files touched
- `GPUI_SCREEN_MAP.md` (new)
- `app-gpui/Cargo.toml` (new)
- `app-gpui/Cargo.lock` (new, cargo-generated)
- `app-gpui/src/main.rs` (new)
- `app-gpui/src/theme.rs` (new)
- `GPUI_EXEC_RESULTS.md` (this section)

### Build
```sh
distrobox enter exilepanel-dev -- bash -lc '
  export PATH="$HOME/.rustup/toolchains/1.95.0-x86_64-unknown-linux-gnu/bin:$PATH"
  export CARGO_TARGET_DIR=/tmp/app-gpui-target
  cd /var/home/fabio/Documents/ExilePanel/ExilePanel/app-gpui && cargo build'
```
**Result:** `Finished \`dev\` profile` — green (0 errors, 0 warnings).
Note: disk was full on `/var/home` (~11MB free); first build failed writing
`app-gpui/target`. Used `CARGO_TARGET_DIR=/tmp/app-gpui-target` (tmpfs) and
removed the partial on-disk `target/`. Host still ~2G free after cleanup.

### Left open
- Wire `app-gpui` to real `ui` + `core` when those crates land.
- Replace local SidebarNav/theme with `ui::` components.
- Screen implementations per `GPUI_SCREEN_MAP.md` (Fase 2/3).
- Skill editor not in nav yet (Fase 3 #7; documented in map only).


## 2026-11-20 — agent: Fase 1 `ui` crate + spike risks R4/R5 (`gpui-spike`)

### What changed
- Converted `gpui-spike/` into a cargo workspace with members `["app", "ui"]` using root workspace dependencies for `gpui` and `gpui_platform` (git, sem rev).
- Moved standalone spike bin into `gpui-spike/app` with `app/Cargo.toml` depending on `ui` by path.
- Established `ui` crate (`gpui-spike/ui/`):
  - `ui/src/lib.rs`: exports `pub mod theme; pub mod components;`.
  - `ui/src/theme.rs`: kept existing single source of truth for palette tokens (`Theme::dark()`), rarity color resolver, and font constant `FONT = "Fontin SmallCaps"`.
  - `ui/src/components.rs`: full component-based library (each function returns `impl IntoElement`, takes `&Theme`, zero duplicated markup):
    - **Primitives**: `panel` (gold game frame), `panel_container`, `button`, `icon_button`, `checkbox`, `mode_button` (MIN/MAX, EXACT/RANGE), `badge` (rarity, corruption, tiers), `tabs`, `collapsible`, `table`, `tooltip` / `tooltip_box`, `text_input`, `dropdown`, `spinner`.
    - **PoE domain**: `item_header` (rarity color, base type, item class), `item_card` (assembled frame with dividers), `stat_row` (checkbox, tier badge, text, value, INLINE delta vs equipped, mode button), `requirements_line` (single line format "Requirements: Level 55 · Str 40 · Dex 40"), `socket_display` (W-B-R linked sockets with `SocketColor` enum), `currency_amount`, `price_row` (trade listing row), `delta_chip` (inline +green/-red), `gem_tooltip` (gem header, tags, requirements, description, stats).
    - **Layout**: `sidebar_nav`.
- **R5 (Image loading)**:
  - Sourced authentic game assets (`boots.webp` and `gem.webp`) and bundled them under `gpui-spike/resources/`.
  - Demonstrated decoding and rendering of WebP game assets via GPUI's native `img()` element with `Image::from_bytes(ImageFormat::Webp, ...)` inside both `item_card` and `gem_tooltip`.
- **R4 (Passive skill tree)**:
  - Created `gpui-spike/app/src/passive_tree.rs` rendering ~1,500 nodes (Keystones, Notables, Jewels, Small Passives) and concentric/radial connections on a GPU-accelerated canvas with pan/zoom.
- **Demo app (`gpui-spike/app`)**:
  - Main window renders 3 interactive tabs:
    1. **Price Check**: `item_card` with WebP boots art, single-line requirements, sockets, stat rows with inline deltas vs equipped, valuation panel, and collapsible trade listings.
    2. **Component Library**: full showcase of all primitives and the gem tooltip with WebP gem art.
    3. **Passive Tree (R4)**: interactive canvas drawing 1,500 nodes + connections.

### Files touched
- `gpui-spike/Cargo.toml` (updated to workspace [app, ui])
- `gpui-spike/ui/Cargo.toml` (workspace member)
- `gpui-spike/ui/src/lib.rs` (new)
- `gpui-spike/ui/src/components.rs` (new component library)
- `gpui-spike/ui/src/theme.rs` (preserved as single palette source)
- `gpui-spike/app/Cargo.toml` (new bin crate)
- `gpui-spike/app/src/main.rs` (new demo app composing components)
- `gpui-spike/app/src/passive_tree.rs` (new R4 passive tree demo)
- `gpui-spike/resources/boots.webp` (new sample game asset)
- `gpui-spike/resources/gem.webp` (new sample game asset)
- `gpui-spike/src/` (removed old root bin)
- `GPUI_EXEC_RESULTS.md` (appended this section)

### Build & Verification
```sh
distrobox enter exilepanel-dev -- bash -lc '
  export PATH="$HOME/.rustup/toolchains/1.95.0-x86_64-unknown-linux-gnu/bin:$PATH"
  cd /var/home/fabio/Documents/ExilePanel/ExilePanel/gpui-spike
  cargo build'
```
**Result:** `Finished dev profile [unoptimized + debuginfo] target(s) in 4.02s` — green (0 errors, 0 warnings).
`cargo test` also passes.
Runtime test (`timeout 3s ./target/debug/app`) confirmed clean startup on Wayland/Vulkan (exit code 124 = stayed alive without crashing).
Stable side check (`src-tauri` cargo check) confirmed 100% green without regressions.

### Left open
- Hook `app-gpui` to depend on `ui` directly once `core` extraction allows full integration.
- Connect live clipboard watcher to populate `item_card` with real parsed item data from `core`.

---

## Wave 2 — app-gpui ligado a ui+core + overlay price-check + R3 (orquestrador/Claude, 2026-11-20)

Feito por mim (os 3 agents externos esgotaram tokens: grok=limite semanal,
agy=quota individual ~7d, codex=conta rejeita todos os modelos).

### Mudado
- `app-gpui/Cargo.toml`: deps reais `ui = { path="../gpui-spike/ui" }` +
  `core = { path="../core" }`. gpui/gpui_platform git sem rev — Cargo.lock do
  app-gpui unifica num só gpui (sem conflito).
- `app-gpui/src/theme.rs`: REMOVIDO (usa `ui::theme::Theme`).
- `app-gpui/src/main.rs`: reescrito. SidebarNav 7 ecrãs (Price Check real + 6
  placeholders). Ecrã Price Check renderiza um `ParsedItem` REAL via
  `core::price_check::parser::parse_item_text` → componentes `ui` (item_header,
  requirements_line, socket_display, stat_row). Card composto à mão (evita os
  genéricos Option<impl> do `ui::item_card`). **R3**: `start_clipboard_watch`
  via `cx.spawn` + `background_executor().timer(700ms)` lê o clipboard
  (`app.read_from_clipboard().text()`), e em mudança que contenha "Rarity:"
  re-parseia por `core` e re-renderiza. Zero IPC (chamada direta a `core`).

### Build & runtime (container, toolchain 1.95.0, CARGO_TARGET_DIR=/tmp/app-gpui-target)
- `cargo build` = **Finished em 2.47s, 0 erros**.
- Runtime: `timeout 5 app-gpui` = **exit 124 (ficou vivo, sem crash) em Wayland/Vulkan**.

### Falta
- R1 VISUAL: o user tem de LANÇAR a app e confirmar a olho (overlay transparente
  + always-on-top por cima do jogo) — sem ferramenta de screenshot aqui.
- click-through (rato passa p/ o jogo) ainda não feito (caminho = WindowKind::LayerShell).
- Fase 3: migrar os 6 ecrãs placeholder (ver GPUI_SCREEN_MAP.md), ordem
  Stashes→Personagens→Overview→Calculator→Árvore→Settings.
- Afinar: delta vs equipado real no stat_row (hoje None), tier dos mods, resultados trade.

---

## Wave 3 completa + afinações + overlay (orquestrador/Claude, 2026-11-20)

Agents externos esgotaram tokens (grok semanal, agy quota ~7d, codex modelos rejeitados)
→ daqui em diante feito por mim. Tudo compila verde no container (1.95.0, target /tmp).

- **7/7 ecrãs reais** em app-gpui/src/main.rs: Price Check (core::parser+R3+trade live),
  Stashes (live, user confirmou), Personagens (live), Overview (local), Calculator
  (core::calc+2 DBs numa thread), Árvore (R4 demo), Settings.
- **Ponte async/auth** (src/auth.rs): reusa oauth_tokens.json da app Tauri + refresh sem
  browser; league()/game()/settings()/account_name()/user_db_path()/game_db_path().
- **Settings finalizado**: toggles (gravam settings.json) + **seletor de TEMAS** ao vivo
  (ui::theme presets dark/midnight/amber/contrast; escolha persistida em gpui_theme.txt).
- **Trade live** no Price Check (core::price_check::trade, sem auth).
- **Overlay close-on-blur**: borderless+transparente, fecha ao perder foco (poll is_active).

Detalhe completo + como correr + gotchas + TODO: ver GPUI_TRANSITION.md secção 9.
R1/R3/Stashes confirmados pelo user ao vivo.
