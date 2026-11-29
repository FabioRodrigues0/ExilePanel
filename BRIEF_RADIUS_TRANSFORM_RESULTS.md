# Radius jewels «Transformed…» — RESULTS

Branch `feat/radius-transform` (worktree `../ExilePanel-radius`, base `main` 0494bc8).
Porquê worktree: o checkout principal está num `git rebase -i` de `main` parado em conflitos desde 16:28 (não mexido).

## O que faz
Novo `core/src/radius_transform.rs`, chamado como pós-passo de `timeless::compute`
→ tooltips da árvore, delta/node power (`merged_overrides_for_character`) e link da
Calculator (`link_character`) vêem as mesmas stats. Parte das stats já convertidas
pelo Timeless (se houver). Precedência mantém-se: GGG > manual > (Timeless + raio) > original.

Suportado:
- `X from Passives in Radius is Transformed to Y` (atributos; `+N to A and B`, `all Attributes`)
- `Increases and Reductions to A in Radius are Transformed to apply to B [at N% of their value]`
  (Cold Steel sem loop, Fireborn «other Damage Types», Healthy Mind, Energised Armour, Energy From Within…)
- `Melee and Melee Weapon Type modifiers in Radius are Transformed to Bow Modifiers` (aproximado)
- `[Small|Notable] Passive Skills in Radius are Transformed to instead grant: X` / `… grant nothing`
- Unnatural Instinct (small alocados = nada; small não alocados → linhas `radius`/`<jewel>@radius`)
- `Passives granting A or B in Radius also grant X` (X fixo)
- `X per N Attr on Allocated|Unallocated Passives in Radius` (Tempered/Transcendent…)
- raio: `jewel_data.radius`/`radiusMin` (anéis) ou propriedade «Radius: X»
- Já existentes e mantidos: Timeless, also grant, increased Effect, leaps (Thread of Hope/Intuitive Leap/Impossible Escape/From Nothing/Controlled Metamorphosis)

UI: nós transformados aparecem como «Transformado por <jewel>» (ou «Conquistado por GV + <jewel>»).
Linhas «in Radius» não percebidas → `radius_unhandled`.

## Também corrigido
- Rodapé «sem cálculo — abre o Overview primeiro» preso: o scan agora arranca o cálculo se faltar e relança no fim.
- `EXILEPANEL_DEBUG_TREE_HOVER`: centra com o tamanho real do canvas (antes viewport 0 → canto), re-tenta até pintar e prende o hover (rato real não troca para o vizinho).

## Limitações
- GGG `skill_overrides` / manual ganham por cima do raio (não se transforma por cima delas).
- Unnatural Instinct: adicionar um small no raio dá delta ~0 (devia ser negativo).
- «equal chance» / «at N% of its value» (Dreams/Nightmares), thresholds «With at least N Attr in Radius», Split Personality: não aplicados (listados como unhandled quando têm «in Radius»).
- Lioneye's Fall é reescrita de texto aproximada.
- `node_power` de adicionar um nó ainda não inclui «also grant»/«increased Effect» das Time-Lost (pré-existente).

## Testes
- 14 unitários novos (`radius_transform::tests`) + integração `#[ignore]` `chillieblock_injected_transform_jewel` (9 nós reais transformados, GV no EE intacto).
- `cargo test --lib` core: 173 ok. `cargo build` app-gpui: verde.
- Screenshot (HOME sandbox com cópia da user DB, sem input): radius-transform-hover.png.
- Nota: `main` só compila com a alteração não commitada de `pricing.rs` (Clone em PricedItem) — aplicada no worktree só p/ build, não commitada.
