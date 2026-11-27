# gpui-spike — Fase 0 (gate) da transição GPUI

Spike standalone (não toca no build do app Tauri). Prova os riscos R1–R5 do
`../GPUI_TRANSITION.md` antes de investir na migração. Decisão go/no-go no fim.

## Ambiente (verificado 2026-11-20, container `exilepanel-dev`)
- Sessão: **Wayland** (`WAYLAND_DISPLAY=wayland-0`, XWayland em `:0`). GPUI/Blade
  suporta Wayland.
- pkg-config: `vulkan` OK, `xkbcommon` OK, `wayland-client` OK, `xcb` OK.
- ⚠ A confirmar em runtime: `libvulkan.so.1` (loader) presente — Blade usa Vulkan
  em runtime; falta disto rebenta ao criar janela, não no build.

## Como correr
```sh
distrobox enter exilepanel-dev -- bash -lc '
  export PATH="$HOME/.rustup/toolchains/1.95.0-x86_64-unknown-linux-gnu/bin:$PATH"
  cd /var/home/fabio/Documents/ExilePanel/ExilePanel/gpui-spike
  cargo run'   # Esc/fecha p/ sair
```
⚠ **Toolchain:** usar rustup **1.95.0**, NÃO o rustc 1.91.1 do Fedora (`/usr/bin/cargo`).
gpui puxa `oo7` que exige rustc ≥1.92. O `cargo` do sistema ignora `rustup run` →
tem de se pôr o bin da toolchain no PATH (como acima).

## Checklist do gate (resultados 2026-11-20)
- [x] **R2** — `cargo build` do gpui passa no container (com toolchain 1.95.0).
- [x] **R2** — janela abre em Wayland, fica viva (Vulkan via `/dev/dri`, Fontin
      embutida, tokens oklch). Sem crash. `SPIKE_EXIT=124` (timeout=janela aberta).
- [~] **R1** — borderless + transparente (`WindowBackgroundAppearance::Transparent`)
      + always-on-top (`WindowKind::PopUp`) + `WindowDecorations::Client`: config
      **aceite sem crash**. Falta confirmação VISUAL (sem ferramenta de screenshot
      no container/host; o user confirma a olho ao correr).
- [ ] **R1** — **click-through** (rato passa p/ o jogo). Adiado (decisão do user:
      ajustar depois). `WindowKind::LayerShell` (Wayland) é o caminho.
- [ ] **R3** — hotkey global + clipboard + posição junto ao cursor.
- [ ] **R4** — ~1500 nós + pan/zoom (árvore).
- [ ] **R5** — render de `.webp` (arte de base-item).

## Estado
**R2 PROVADO** (gpui compila + corre janela Vulkan nesta máquina Wayland). R1
config aceite, falta olhar. R3-R5 por fazer. → feasibility core = **GO**.

## Fase 1 — RETOMA (user aprovou arrancar "mais logo")
Já começada a semente, **não ligada ao build** ainda:
- `ui/theme.rs` = `Theme::dark()` com os tokens de `src/css/theme.css` + helper
  `rarity()` + const `FONT`. Pronto a usar.

Passos p/ retomar (transformar este dir em workspace):
1. `Cargo.toml` raiz → `[workspace] members=["app","ui"]` + `[workspace.dependencies]`
   (gpui, gpui_platform, `ui = { path="ui" }`).
2. `src/main.rs` → `app/src/main.rs`; `app/Cargo.toml` (bin, depende de `ui`).
3. `ui/Cargo.toml` já existe (dep gpui workspace). Criar `ui/src/lib.rs`
   (`pub mod theme; pub mod components;`) + `ui/src/components.rs`:
   `nav_item`, `panel`, `badge`, `item_header`, `stat_row` (c/ delta inline),
   `button` — reutilizáveis (component-based).
4. `app` render = `SidebarNav` (nav_item do ui) + conteúdo (price-check card
   feito de componentes `ui`). Cliques no nav trocam `active` via `cx.listener`.
5. Depois: extrair crate `core/` de `src-tauri/src` (lógica sem Tauri) e ligar.
