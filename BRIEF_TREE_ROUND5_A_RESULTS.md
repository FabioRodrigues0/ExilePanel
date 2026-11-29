# BRIEF_TREE_ROUND5 — resultados Agente A (t10h)

## Ficheiros
- **novo** `core/src/select_preview.rs` — chave de cache, `compare_mod_lines`, `sort_preview_deltas`, `preview_header` + 4 testes
- **novo** `gpui-spike/ui/src/option_preview.rs` — painel «Se trocares…» + deltas + mods lado-a-lado
- **novo** `app-gpui/src/select_preview_ui.rs` — cache async, debounce 120 ms, `schedule_select_preview` / debug hook
- `gpui-spike/ui/src/select.rs` — `SelectEvent::Hovered`, `set_option_preview`, preview ao lado do menu, `debug_open_preview`
- `core/src/gem_edit.rs` — `preview_swap_deltas` / `preview_add_deltas`
- `core/src/account/jewel_edit.rs` — `preview_socket_swap` (SAVEPOINT + calc)
- `app-gpui/src/items_screen.rs` — preview nos Selects de slots + jewels
- `app-gpui/src/gems_screen.rs` — preview nos Selects de swap de support
- `app-gpui/src/main.rs` — campos `select_preview_*`, invalidação no `start_calc`, gancho debug

## API Select
`Select::set_option_preview(host, Arc<Fn(&str, &App) -> Option<AnyElement>>)` + evento
`SelectEvent::Hovered(Option<String>)`. O pai faz debounce + calc; o callback lê a cache
(padrão ItemTip). Liga/idioma/tema ficam sem preview.

## Debug captura
`EXILEPANEL_DEBUG_SELECT_PREVIEW=<contexto>:<option_index>`  
ex. `jewel:1`, `slot:0`, `gem_swap:0` — abre o 1º select do contexto e simula hover na opção N.

## Verificação
- `cargo test --lib` (core) — 158 ok / 8 ignored
- `cargo build` + `cargo build --release` (app-gpui) — ok

## Commit
`feat(ui): select option preview with delta (BRIEF_TREE_ROUND5 A)`
