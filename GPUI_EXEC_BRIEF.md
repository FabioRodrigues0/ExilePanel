# GPUI transition — EXECUTION BRIEF (for delegated agents)

Read this fully before doing anything. Full plan: `GPUI_TRANSITION.md`. Spike
state: `gpui-spike/README.md`. You are ONE of several agents working this repo in
parallel. **Stay inside the directories you own. Do not touch other agents' dirs,
never edit files outside your assigned set, never run git, never delete the
backup, never publish/upload anything or send repo data to any external service.**

## Repo layout (cwd = `/var/home/fabio/Documents/ExilePanel/ExilePanel`)
- `src-tauri/`  — current Tauri backend, crate `app` (lib `app_lib`). ~14k lines
  of logic: `account/`, `price_check/`, `calc*.rs`, `pob.rs`, `db.rs`,
  `gamedata.rs`, `settings.rs`, `timeless.rs`, `logs.rs`, `cli.rs`, `bin/`.
- `src/`        — current JS/CSS frontend (reference only; being replaced).
- `gpui-spike/` — Fase 0 GPUI spike. Has `src/main.rs` (window) + `ui/` crate
  seed (`ui/src/theme.rs` = `Theme::dark()` tokens, done).

## Target topology (what we are building toward)
- `core/`      — NEW lib crate: pure logic moved out of `src-tauri`, **zero UI /
  zero Tauri deps**. `src-tauri` then depends on `core` via `path = "../core"`.
- `src-tauri/` — stays the Tauri app, now a thin command layer over `core`.
- `gpui-spike/ui/` — design system + reusable components (component-based).
- `app-gpui/`  — NEW bin crate: native GPUI UI (overlay first). Deps: `ui` +
  `core` by path.

## Toolchains / build (builds run INSIDE the distrobox container)
The container is `exilepanel-dev`. Host rust is wrong; always build in container.

- **Stable side (`core`, `src-tauri`)** — container default rust (1.91.1):
  ```sh
  distrobox enter exilepanel-dev -- bash -lc 'cd /var/home/fabio/Documents/ExilePanel/ExilePanel/<dir> && cargo check'
  ```
- **GPUI side (`gpui-spike`, `ui`, `app-gpui`)** — needs rustup **1.95.0** (gpui
  pulls `oo7` ≥1.92; the Fedora 1.91.1 cargo does NOT work for gpui):
  ```sh
  distrobox enter exilepanel-dev -- bash -lc '
    export PATH="$HOME/.rustup/toolchains/1.95.0-x86_64-unknown-linux-gnu/bin:$PATH"
    cd /var/home/fabio/Documents/ExilePanel/ExilePanel/<dir> && cargo build'
  ```
  gpui deps: `gpui = { git = "https://github.com/zed-industries/zed.git" }` and
  `gpui_platform = { git = ... }` — **no `rev`** (a short rev falls back to
  crates.io gpui 0.46 and conflicts). Entry point is `gpui_platform::application()`.
  `use gpui::prelude::*` for traits.

## Rules of engagement
1. **Compile before you call it done.** Run the build/check command for your
   crate and keep going until it passes. Report the exact final command + result.
2. Keep the existing Tauri `app` building the whole time (stable side).
3. Component-based is mandatory for UI: one definition reused everywhere, no
   duplicated markup per screen.
4. When done, append a dated section to `GPUI_EXEC_RESULTS.md` (create if absent;
   this file is append-only shared scratch — only append your own section, never
   edit others') with: what you changed, files touched, the build command you ran
   and its result, and anything left open.
