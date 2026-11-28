# BRIEF_TREE_JEWELS — resultados

## Ficheiros
- **novo** `core/src/tree_jewels.rs` — raio, sockets, «also grant», agregação de stats, precedência GGG > manual > calculado, `timeless_user_overrides`, `compute_tree_jewels`
- `core/src/lib.rs` — `pub mod tree_jewels`
- `core/src/timeless.rs` — `Clone`/`Deserialize` em tipos públicos; `parse_conquest_pub` / `conqueror_pub`; teste Undying Hate vs BD
- `app-gpui/src/passive_tree.rs` — campos `socket_jewel` / `conquered` / `stats_summary`; `attach_jewels` no load; bloco `// --- jewels ---` no render (ícone no socket, anéis de raio, anéis conquistados)
- `app-gpui/src/main.rs` — ramos de hover (socket jewel / conquistado); painel colapsável «Resumo de stats»
- **novo** `gpui-spike/ui/src/jewel_tip.rs` + registo em `lib.rs` — cor de raridade partilhada

## Testes
```
cargo test --lib tree_jewels   # 7 ok, 1 ignored (LUT PoE1)
cargo test --lib timeless      # parse + rolls + poe2_undying_hate_keystone_and_small ok
```
- Raio com coordenadas conhecidas
- Undying Hate small: atributo → `+3 to Tribute`; não-atributo → replace `abyss_small_tribute`
- Precedência GGG > manual > calculado
- Parse Heroic Tragedy / Undying Hate (PoE2)
- Agregação de linhas iguais
- «also grant» em smalls; transforms listados como unhandled
- PoE1 Militant Faith / Glorious Vanity LUT: `#[ignore]` — `timeless_luts` vazio no gamedata do pacote

## Commit
Ordem pedida (sem push): jewels UI **depois** de `05846c7` (core), **antes** do PHASE2 do t9c.

- **`05846c7`** — core jewels + timeless
- **(este commit)** — UI jewels: `attach_jewels` / hover / stats / anéis em `passive_tree`+`main` (sem tree_scan/click_allocate/heatmap/Pontos)
- PHASE2 — t9c em cima

Sem push.

## Build
`app-gpui` `cargo build` verde (distrobox `exilepanel-dev`, toolchain 1.95.0). App **não** lançada.

## Exacto vs aproximado
| Parte | Exacto? |
|---|---|
| Parse conquista PoE1/PoE2 | Exacto (ModParser) |
| Keystone Timeless PoE2 (facção+líder) | Exacto (LegionPassives / timeless_legion) |
| Small Undying Hate (atributo / abyss_small_tribute) | Exacto (PassiveSpec.lua PoE2) |
| Small Heroic Tragedy (kalguur) PoE2 | N/A — PoB2 também não aplica (comentado) |
| Notables PoE2 por seed | **Impossível** fora do jogo; UI mostra «pending» + pool |
| Overrides GGG `skill_overrides` | Exacto (aplicados primeiro) |
| Overrides manuais `timeless_user_overrides` | Tabela + load prontos; UI de edição **não** feita |
| LUT PoE1 notables | Exacto **se** LUT na BD; pacote offline sem LUTs |
| Anel de raio / ícone no socket | Exacto (coords + `jewel_data.radius` / default 1800) |
| «Passive Skills in Radius also grant X» | Exacto (trivial) |
| «Transformed…» / cluster subgraph | **Não aplicado** (em `radius_unhandled`) |
| Resumo de stats | Aproximado (soma por template; sem calc PoB) |

## De fora / follow-ups
- UI para gravar notable manual (seed×socket×node) — core pronto
- Cluster jewels / subgraph expansion
- Aplicar automaticamente mods «Transformed» de raio
- Prefetch async de ícones (hoje `download_all` no load da árvore)
- ItemTip como `Entity` no hover do socket (hoje painel com o mesmo visual/raridade)

## O que o Fábio deve testar na UI
1. Personagem com jewels (ex. Crabsboy / ChillieBlock): ícones nos sockets; socket vazio com frame.
2. Hover no socket → nome na cor da raridade + mods; anel de raio ténue.
3. Militant Faith / Glorious Vanity: anel laranja nos conquistados; keystones/smalls se LUT existir na BD Admin; senão warning no compute.
4. PoE2 com Undying Hate (se tiver): keystone substituído; smalls +3 Tribute / Tribute; notables «pending» + pool no hover.
5. Painel «Resumo de stats» (canto inferior direito) — expandir e ver soma.
6. Confirmar que clique/alocação (PHASE2) continua a funcionar nos nós não-socket.
