# BRIEF_GEM_EDITING — resultados

**Commit:** `9d666c2019beb55950485d7a8d282d01246438cb`  
`feat(gems): edição de supports + ordenação por delta (BRIEF_GEM_EDITING)`  
(sem push)

## Ficheiros (só este brief)

| Ficheiro | Alteração |
|----------|-----------|
| `core/src/gem_edit.rs` | **novo** — listar supports, filtro de compatibilidade, score add/swap (SAVEPOINT), ordenação por delta |
| `core/src/build_edit.rs` | `add_support`, `swap_support`, `snapshot_skills`, `restore_skills` + 2 testes |
| `core/src/lib.rs` | `pub mod gem_edit` |
| `app-gpui/src/gems_screen.rs` | card inteiro clicável; painel Supports (Trocar/Remover/＋/Repor); lista de candidatos com delta |
| `app-gpui/src/main.rs` | wiring: `imported_skills`, `support_cand*`, `ensure_skills_snapshot`, `reset_skills_to_imported`, `start_support_cand` |

Não tocados (outro agente): `passive_tree.rs`, `items_screen.rs`, `stash_screen.rs`, `upgrades_panel.rs`, `pricing.rs`.

## Testes

```
cargo test build_edit  → 7 passed (5 antigos + add_swap_remove + restore_skills)
cargo test gem_edit    → 2 passed (sort_by_delta + delta_from_stats)
```

Nenhum dos 5 testes originais de `build_edit` partiu. Sem teste de integração com calc/`gamedata.db` (SKIP implícito — o score usa a BD real só em runtime na UI).

## Build

`app-gpui` `cargo build` (distrobox `exilepanel-dev`, `CARGO_TARGET_DIR=$HOME/.cache/exilepanel-target`): **verde** no momento da verificação (houve um erro transitório em `items_screen.rs` do agente paralelo — `.tooltip` sem `.id` — que ficou resolvido antes do commit). App **não** foi lançada.

## Defaults / decisões

- **Nível do support novo/trocado:** `min(nível da skill activa do grupo, natural_max_level da gem)`; qualidade `0`.
- **`item_id` sintético:** `edit:<millis>` — chave de contribuição `support:<id>`.
- **Snapshot «Repor»:** só em memória (`imported_skills: Option<(char, json)>`), na 1ª abertura do ecrã Gems dessa personagem — espelha a árvore. Sem tabela.
- **Candidatos:** compatíveis (filtro `can_support` em `skills.data`) primeiro; até 40 «resto» no fim. Scan em background (lotes de 4, gen atómica). Calc falhado → candidato saltado.
- **Delta:** headline CombinedDPS → EffectiveDPS → DPS → AverageDamage; `with − base` (ganho positivo). Score via SAVEPOINT (INSERT/UPDATE + `calculate` + ROLLBACK).
- **MVP fora de âmbito:** adicionar skill **activa** nova.

## Checkpoints Cline (`1795886332446_es0wn/{1,2}`)

Diff em `gems_screen.rs`: **+113 / −16** — bloco de **contribuição no tooltip dos supports** (`contrib_block`, `ContribState`, `start_contrib` no `mouse_move`, `item_id` na tupla, `host: Entity<ExileApp>` no `GemTip`, sem ler o host no render do ExileApp). **Não restaurado** (outra feature; working tree já não o tinha). `GemView.item_id` no HEAD basta se se reimplementar no futuro.

## Limitações

- Motor de dano imperfeito → deltas são orientativos.
- Filtro de compatibilidade conservador (sem loop `addSkillTypes` do PoB); supports só compatíveis via tipos “depois de outros supports” podem cair no «resto» ou ser omitidos além dos 40.
- Scan de ~centenas de supports demora (throttled); progresso mostrado na UI.
- Steppers/botões dentro do card partilham o `on_click` do card no GPUI — seleccionar a skill ao editar Nv/Q é aceitável; o select não duplica (on_click do nome removido).

## O que o Fábio deve testar na UI

1. Abrir **Gems** com uma build importada.
2. Clicar no **card inteiro** (não só o nome) → detalhe à direita + painel Supports.
3. Steppers Nv/Q ainda editam; ícones de support ainda têm tooltip.
4. **＋ adicionar support** → lista a preencher com progresso; clicar num candidato aplica e recalcula.
5. **Trocar** / **Remover** num support existente.
6. Confirmar ordenação (ganhos no topo, negativos no fim) e deltas assinados.
7. **Repor** → volta às gems importadas após add/swap/remove/nível.
8. Mudar de personagem → snapshot novo; tema/idioma intactos.
9. Confirmar que a tab Árvore / Items (trabalho paralelo) não regrediu de forma óbvia.
