# Cores de Tipos de Dano de Gems (GPUI Spike)

## Problema
No ecrã Gems, as cores dos tipos de dano estavam trocadas: o laranja aparecia no chaos, fire estava vermelho em vez de laranja, e chaos devia ser roxo. Além disso, physical, cold e lightning deviam usar as cores habituais do PoE.

## Mudanças Realizadas

### 1. Corrigida função `line_color` (app-gpui/src/gems_screen.rs)
- **Antes:** Usava valores hexadecimais hardcoded com mapeamento incorreto:
  - chaos/poison: 0xd02090 (pink/red)
  - fire/ignite/burn: 0xd35f4a (red-orange)
  - cold/freeze/chill: 0x5b9bd5 (blue)
  - lightning/shock: 0xe6c84a (yellow-green)
  - physical/bleed: 0xcfc6b8 (light gray)
- **Depois:** Usa cores do tema gpui-spike/ui com mapeamento PoE correto:
  - chaos/poison → `th.c_chaos` (purple)
  - fire/ignite/burn → `th.c_fire` (orange)
  - cold/freeze/chill → `th.c_cold` (light blue)
  - lightning/shock → `th.c_lightning` (yellow/gold)
  - physical/bleed → `th.c_physical` (gold/bronze)
  - fallback → `th.c_magic`

### 2. Corrigida função `dmg_color` (app-gpui/src/gems_screen.rs)
- **Antes:** Usava cores do tema incorretas:
  - Fire => th.bad (red)
  - Cold => th.c_magic (blue)
  - Lightning => th.c_rare (yellow-brown)
  - Chaos => th.c_unique (brown-orange)
  - Physical => th.fg_0 (default)
- **Depois:** Usa cores temáticas consistentes:
  - Fire => `th.c_fire` (orange, 0xe08a4a)
  - Cold => `th.c_cold` (light blue, 0x7fb8e0)
  - Lightning => `th.c_lightning` (yellow/gold, 0xf2e04a)
  - Chaos => `th.c_chaos` (purple, 0xc06fd0)
  - Physical => `th.c_physical` (gold/bronze, 0xd4a574) — **nova cor**

### 3. Adicionada cor `c_physical` ao tema gpui-spike/ui (gpui-spike/ui/src/theme.rs)
- Nova constante: `c_physical: c(0xd4a574)` — gold/bronze, cor hábil do PoE para damage physical
- Adicionada na função `dark()` do Theme

### 4. Organizado dados do detalhe de dano em colunas (app-gpui/src/gems_screen.rs)
- Função `row()`: Alterou de `justify_between()` + `gap_3()` para `items_baseline()` + `gap_1()`
- Resultado: Rótulo e valor ficam na mesma linha com espaçamento reduzido, mais fácil de ler
- Menor sobreposição visual entre etiquetas e valores numéricos

## Cores PoE Finalizadas
| Tipo de Dano | Cor | Código Hex |
|---|---|---|
| Physical | Gold/Bronze | #d4a574 |
| Fire | Orange | #e08a4a |
| Cold | Light Blue | #7fb8e0 |
| Lightning | Yellow/Gold | #f2e04a |
| Chaos | Purple | #c06fd0 |

## Build
Build com: `CARGO_TARGET_DIR=$HOME/.cache/exilepanel-target-cline cargo build -p app-gpui`