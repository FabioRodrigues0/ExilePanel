# Tarefa (agy): Gems — corrupted, edição (gems/supports) e ordenação por dano

App GPUI nativo (Rust) em `app-gpui/`. Trabalha SÓ nestes ficheiros:
- `app-gpui/src/gems_screen.rs` (UI das gems)
- `core/src/build_view.rs` (SÓ a parte das GEMS: struct GemView + fn `gems()`)
- `core/src/build_edit.rs` (acrescenta funções de edição de gems NO FIM do ficheiro)
- `core/src/calc.rs` (para o delta de dano por gem; reutiliza `calculate_ex`, `top_skill`, `StatDelta`)
- `app-gpui/src/main.rs` (SÓ: campos de estado de gems no ExileApp + wiring da render das gems)

NÃO toques em `items_screen.rs`. Reporta no fim: `hc send t1p "<resumo + estado do build>"`.

## Build / verificar (OBRIGATÓRIO, build TEM de ficar verde, exit 0)
```sh
distrobox enter exilepanel-dev -- bash -lc 'cd /var/home/fabio/Documents/ExilePanel/ExilePanel/core && cargo check 2>&1 | tail -15'
distrobox enter exilepanel-dev -- bash -lc 'export PATH=$HOME/.rustup/toolchains/1.95.0-x86_64-unknown-linux-gnu/bin:$PATH; export CARGO_TARGET_DIR=/tmp/app-gpui-target; cd /var/home/fabio/Documents/ExilePanel/ExilePanel/app-gpui && cargo build 2>&1 | tail -25'
```
NÃO corras a app (`cargo run`) — o utilizador faz isso.

## Infra que já existe (REUTILIZA)
- `core::build_view::GemView { group, position, name, support, level, quality, granted_effect_id, host_item_id }`
  e `fn gems(conn, game, ch) -> Vec<GemGroup>`. Os dados crus estão em
  `character_items` (rarity='gem'), coluna `data` (JSON GGG) — tem a chave booleana
  `corrupted` (44 gems corrupted nos dados). Confirma o schema:
  `sqlite3 ~/.local/share/com.exilepanel.app/exilepanel.db '.schema character_items'`.
- Edição: `app.apply_edit(cx, |conn,ch| core::build_edit::FN(conn,&game,ch,...))` faz
  fork-do-rascunho + aplica + recalcula. Já há `set_gem_level`, `set_gem_quality`,
  `remove_gem` em build_edit.rs — segue o mesmo padrão para as novas.
- Tooltip da gem: `GemTip` + `GemTip::load` + `with_gem_tip` em gems_screen.rs; o header
  teal e as linhas de stat já lá estão.
- Delta/contribuição: `core::calc::calculate_ex(conn, game_db, game, ch, weapon_set, &[extra_ops])`
  e `StatDelta`/`top_skill` já existem (o hover "+X% por support" já usa contribuição).
  Vê como o hover calcula a contribuição de um support e replica para ORDENAR.

## FUNCIONALIDADE

### 1. Marcar gem corrupted
- Acrescenta `pub corrupted: bool` a `GemView` e preenche-o em `gems()` lendo a chave
  `corrupted` do JSON `data` do item-gem (ou da tabela, confirma de onde `gems()` lê).
- No tooltip (`GemTip`): se corrupted, mostra "Corrompida" a vermelho (cor jogo
  CORRUPT 0xd20000) no fundo do card, como no jogo.
- Na lista de gems (linha do nome), marca corrupted (ex. nome a vermelho-escuro ou um
  "⊗"/badge). Mantém o estilo atual.

### 2. Editar gems: adicionar gems novas + trocar supports
Os SELECTS ficam ENTRE a linha do título (nome da gem) e a linha do dano, no card da
gem. Em cada grupo de socket:
- Um select por SUPPORT para o TROCAR por outro support disponível (lista de supports
  do jogo; usa a BD de jogo `gamedata.db` tabela `gems` WHERE gem_type='support' ou
  tags contém 'support', do mesmo jogo).
- Um botão/select "＋ adicionar support" para acrescentar um support ao grupo.
- Opção de adicionar uma gem ATIVA nova (novo grupo ou no grupo).
Implementa em build_edit.rs: `add_gem`, `set_support`/`swap_gem`, (reusa `remove_gem`).
Trabalha sempre no rascunho (fork). Recalcula via apply_edit.
MVP aceitável: trocar support existente por outro (select) + remover. Adicionar gem
nova pode ser fase 2 se faltar tempo — para com BUILD VERDE e reporta.

### 3. Ordenar gems pelo dano que dão (delta) + modos de comparação
- Calcula, por gem/support, o delta de dano que ela dá (= cálculo com ela − sem ela),
  reutilizando o mecanismo de contribuição que o hover já usa (`calculate_ex` com uma
  op que desliga a gem, e diferença do stat de dano).
- Mostra o delta e permite ORDENAR as gems por esse valor.
- Modos de comparação (como no PoB Redux — ESTUDA `reference/pob-redux-src`, procura
  "CombinedDPS"/"FullDPS"/"AverageDamage"/"TotalDPS" e como eles deixam escolher a
  métrica): pelo menos **Combined DPS**, **Full DPS / Total**, **Average Damage**.
  Mete um select para escolher a métrica usada na ordenação/delta. Guarda o modo
  escolhido em estado no ExileApp (ex. `gem_metric: u8`/enum).
- Estado de ordenação também no ExileApp.

## Prioridade (build verde a cada passo)
1. Corrupted (GemView + tooltip + lista). BUILD VERDE.
2. Select para trocar/remover support (entre título e linha de dano). BUILD VERDE.
3. Delta por gem + select de métrica + ordenação. BUILD VERDE.
4. Adicionar gem/support novos. BUILD VERDE.
Se faltar tempo, para num passo com BUILD VERDE e reporta o que falta.

## Regras
- Estilo visual existente (Theme `th`, FONT, teal 0x1ba29b, cores de dano já no ficheiro).
- Comentários/nomes em português.
- NÃO toques em items_screen.rs. Testa core + app-gpui antes de reportar.
- Reporta com `hc send t1p "..."`.
