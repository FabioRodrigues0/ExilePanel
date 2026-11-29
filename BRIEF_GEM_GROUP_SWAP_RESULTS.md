# BRIEF_GEM_GROUP_SWAP — resultados

## Causas (confirmadas)

1. **Trocar:** o painel tinha botão «Trocar» que abria a lista de candidatos.
   O pedido era clicar no próprio support → `ui::Select` ordenado por delta.
   «Remover» estava correcto.

2. **Agrupamento:** no JSON real (ChillieBlock / PoE1) várias skills activas
   partilham o mesmo `sockets[].group`. O import mete-as no mesmo
   `group_index`. `GemGroup::main()` escolhia a primeira não-support; a UI
   filtrava `position != main` e tratava as outras activas como supports.
   PoE2 (Spellslinger etc.): o import metia **todas** as `socketedItems`
   (incluindo activas) no grupo do host — mesmo sintoma.

## O que mudou

### Read-model (`core/src/build_view.rs`)
- `gems()` parte cada grupo cru com N activas em N cards de vista.
- Supports (`support=true`) do grupo cru ligam-se a **cada** active (PoE1:
  Enlighten nas 3 skills) **sem re-import**.
- `GemGroup` ganhou `active_position`. Selecção UI = `(group_index, active_position)`.
  Edits / swap / remove continuam a usar `group`+`position` reais da BD.
- `supports()` filtra só `support=true`.

### Import (`core/src/account/character_link.rs`)
- **PoE2 `data.skills[]`:** host = 1 grupo; só `support=true` são supports;
  cada active aninhada vira grupo próprio (+ os seus `socketedItems`).
- **PoE1:** mantém um `group_index` por socket-group na BD (o calc já aplica
  supports a cada active). O split é só no read-model — **não** se duplicam
  linhas de support (evita partir edit/calc).

### UI (`app-gpui/src/gems_screen.rs` + hunks em `main.rs`)
- Botão «Trocar» removido. Clicar no support (select no painel ou ícone no
  card) abre `ui::Select` e dispara o scan `SupportCandMode::Swap` se
  necessário. Placeholder «A pontuar… N/M» enquanto corre.
- Remover inalterado. «＋ adicionar support» mantém a lista (não select).
- Faixa de ícones / painel filtram `gem.support` — nunca `position != main`.

## Ficheiros
- `core/src/build_view.rs`
- `core/src/account/character_link.rs`
- `app-gpui/src/gems_screen.rs`
- `app-gpui/src/main.rs` (só hunks gems: selecção, selects de swap, leftover
  de comentários do scan; **sem** hunks jewels/árvore)

## Testes
- `build_view::gems_group_and_order`
- `build_view::gems_split_poe1_multi_active_like_chillieblock`
- `build_view::gems_split_poe2_meta_gem_actives_not_supports`
- `character_link::poe1_linked_gems_split_in_build_view`
- `character_link::poe2_spellslinger_nested_actives_own_groups`
- `build_edit::*`, `gem_edit::*` (regressão)
- `cargo build` (app-gpui) verde — app **não** lançada

## Commit
`d01363401de46a8e618b856ab8fcc15074669d76`

## Limitações
- Personagens PoE2 **já importadas** antes deste fix ainda têm activas
  aninhadas no mesmo `group_index`. O read-model corrige a UI (split +
  supports partilhados por card). Para grupos BD “limpos” (Despair/Flame Wall
  sem os supports do Spellslinger), é preciso **re-importar / religar**.
- No split sem re-import, supports do grupo cru aparecem em **todas** as
  activas do mesmo group (correcto PoE1; em meta-gems PoE2 antigas, Despair
  também mostra os supports do host até re-link).
- Motor de dano / meta-gems não foi remodelado — só agrupamento + UI.

## O que o Fábio deve testar
1. Abrir **ChillieBlock** (PoE1) → Gems: 3 cards (Petrified Blood, Vaal Haste,
   Herald of Agony); Enlighten em cada; **sem** Vaal Haste/Herald como support
   do Petrified Blood. (O mesmo padrão noutros grupos multi-activa, ex.
   Herald of Ice + Purity of Elements.)
2. Clicar num support (ícone ou select no painel) → abre select com candidatos
   por delta; «A pontuar…» enquanto o scan corre; escolher aplica swap.
3. **Remover** continua a funcionar; «＋ adicionar support» mantém a lista.
4. Char PoE2 com Spellslinger / Blasphemy / Cast on Dodge: após **re-link**,
   o host só tem supports reais; as skills socketadas são cards próprios.
   Sem re-link, a UI já não as mostra como supports do host.
