# BRIEF_TREE_ROUND2 — resultados Agente B (t103)

## Ficheiros
- **novo** `core/src/account/jewel_edit.rs` — `set_tree_jewel` / `set_tree_jewel_by_id`, `list_jewel_sockets`, candidatas stash, `apply_jewel_to_data` + 6 testes
- `core/src/account/mod.rs` — `pub mod jewel_edit`
- `app-gpui/src/items_screen.rs` — secção «Jewels da árvore» (Select por socket, Vazio, ItemTip, cinzento se não alocado)
- `app-gpui/src/main.rs` — hunks: `jewel_selects` / `stash_jewel_cands`, `apply_jewel_edit` (relink + `tree_for_char=None`), recolha de jewels no scan de stash, sync no Items

## Commits
- Core + main hunks entraram em `a021a5a` (commit docs do Agente A que apanhou o index)
- UI Items: este commit

## Verificação
- `cargo test --lib account::jewel_edit` — 6 ok
- `cargo build` (app-gpui) — ok

## Notas
- Persistência: muta `characters.data.jewels[]` (`x` = índice do socket) + `link_saved_character`.
- Candidatas: jewels já socketadas + jewels vistas no scan de stashes (mesmo fetch dos upgrades).
- Árvore: `tree_for_char = None` após edit força `attach_jewels` no próximo abrir.
