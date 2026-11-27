# Tarefa (codex): coluna do meio dos Items + marcar mods craftados

App GPUI nativo (Rust) em `app-gpui/`. NÃO é web. Trabalha SÓ nos ficheiros desta
lista. NÃO toques em `gems_screen.rs` nem na parte de gems de `calc.rs` (outro
agente trata disso em paralelo mais tarde). Reporta no fim com:
`hc send t1p "<resumo do que fizeste + estado do build>"`.

**NÃO MEXAS em `overview_screen.rs`. NÃO mudes as assinaturas de
`pub(crate) fn load_items(...)` nem `pub(crate) fn doll(...)` em `items_screen.rs`**
— o ecrã Overview reutiliza-as e parte se mudarem. Podes acrescentar-lhes
funcionalidade por dentro, mas a assinatura fica igual.

## Build / verificar (OBRIGATÓRIO antes de reportar)
O build corre DENTRO do distrobox `exilepanel-dev`, cada crate no seu dir (não há
workspace root).

```sh
# core (lado estável, rust do container):
distrobox enter exilepanel-dev -- bash -lc 'cd /var/home/fabio/Documents/ExilePanel/ExilePanel/core && cargo check 2>&1 | tail -15'
# app-gpui (precisa toolchain 1.95 + target em tmpfs):
distrobox enter exilepanel-dev -- bash -lc 'export PATH=$HOME/.rustup/toolchains/1.95.0-x86_64-unknown-linux-gnu/bin:$PATH; export CARGO_TARGET_DIR=/tmp/app-gpui-target; cd /var/home/fabio/Documents/ExilePanel/ExilePanel/app-gpui && cargo build 2>&1 | tail -25'
```
O build TEM de ficar verde (exit 0). NÃO relances a app (`cargo run`) — o utilizador
faz isso. Deixa o build a compilar limpo.

## Ficheiros teus
- `app-gpui/src/items_screen.rs` (UI principal)
- `core/src/build_view.rs` (read-model ItemView)
- `core/src/build_edit.rs` (operações de edição do rascunho)
- `app-gpui/src/main.rs` (SÓ: campos de estado no struct ExileApp + init + wiring da render dos Items; não mexas na lógica de gems)
- importer dos items (procura onde `character_items` é escrito no import; provavelmente `core/src/` ou `src-tauri/src/`)

## Convenções que já existem (REUTILIZA, não reinventes)
- Edição = fork-on-first-edit para um rascunho `__draft__<nome>`; já implementado em
  `core::build_edit` (`fork_draft`, `set_gem_level`, `set_item_quality`,
  `set_mod_active`, `duplicate_set`, `switch_set`, `discard_draft`, …).
- Na UI: `app.apply_edit(cx, |conn, ch| core::build_edit::NOVA_FN(conn, &game, ch, ...))`
  faz o fork+aplica+recalcula. Vê `ExileApp::apply_edit` em main.rs (~2035) e usos.
- Read-model: `core::build_view::items(&conn, game, ch) -> Vec<ItemView>`. Cores de
  raridade e tooltip (`ItemTip`) já estão em items_screen.rs — reaproveita.
- Esquema: tabela `character_items` (colunas: game, character, container, slot,
  rarity, data(JSON GGG), item_id, …). Confirma o schema real com:
  `sqlite3 ~/.local/share/com.exilepanel.app/exilepanel.db '.schema character_items'`
  e `.schema character_mod_lines`.

## FUNCIONALIDADE A IMPLEMENTAR

### 1. Coluna do meio = separadores (duas sub-tabs)
Hoje a coluna do meio (`listcol` em items_screen.rs `render`) mostra a lista legível
do equipamento (slot · nome · base). Passa a ter 2 sub-tabs no topo:

- **Tab "Equipar" (principal, default):** por cada slot de equipamento um SELECT
  (dropdown) que lista os items do POOL que servem nesse slot, deixando escolher qual
  fica equipado nesse slot. Mudar o select troca o item equipado (via build_edit).
  Slots: Weapon, Offhand, Helm, BodyArmour, Gloves, Boots, Belt, Amulet, Ring, Ring2
  (+ Flask×N se simples). Um select por slot, com o item atual pré-selecionado.
- **Tab "Disponíveis" (secundária):** a lista que já existe hoje PASSA PARA AQUI — é o
  POOL de items disponíveis da personagem. Aqui o utilizador pode:
  - **Adicionar** um novo item de teste (MVP: botão "Adicionar item" que abre um campo
    de texto onde cola o texto do item do jogo; reutiliza o parser que já existe para
    o price-check — procura `parse` em main.rs, estrutura do item colado — para extrair
    base/raridade/mods e inserir em `character_items` como item ADICIONADO).
  - **Apagar** um item — MAS só os adicionados pelo utilizador. Os que vieram da API
    (os que a personagem tem no jogo) NÃO podem ser apagados: mostra-os bloqueados
    (sem botão de apagar, ou ícone de cadeado).

Para distinguir API vs adicionado: acrescenta uma marca de origem. Opções (escolhe a
mais limpa): coluna nova `source TEXT` em character_items ('api' | 'user'), ou um
prefixo no item_id (ex. `user:<uuid>`). Items sem marca = 'api' (legado). SÓ os 'user'
são apagáveis. O pool/selects só devem mexer no rascunho (build_edit), nunca apagar
dados 'api' do set original.

### 2. Marcar mods craftados no hover do item
No tooltip do item (`ItemTip::render` em items_screen.rs) os mods aparecem todos como
normais (azul). Os mods CRAFTADOS devem ter cor distinta (no jogo é um tom diferente;
usa um azul-claro/ciano ~0x9fa8ff ou o tom crafted do PoB). PROBLEMA DE DADOS: os dados
atuais NÃO têm `craftedMods` (a API guardou tudo em explicitMods; `character_mod_lines`
não tem kind='crafted', e o JSON tem craftedMods=0). Portanto:
  - No IMPORTER: quando o JSON GGG do item traz `craftedMods` (array separado),
    guarda essas linhas com `kind='crafted'` em `character_mod_lines`. (Procura onde
    explicitMods/implicitMods são lidos no import e acrescenta craftedMods + fracturedMods.)
  - No build_view: já lê `kind` para cada ModLineView; nada a mudar além de garantir
    que 'crafted' chega.
  - No tooltip: se `kind=="crafted"` usa a cor crafted; senão mantém.
  - NOTA: só se vê depois de RE-IMPORTAR a personagem (dados atuais não têm craft).
    Deixa funcional para o próximo import; não precisas re-importar tu.

## Prioridade (faz por ordem; mantém build verde a cada passo)
1. Scaffold das 2 sub-tabs (estado em ExileApp: ex. `items_subtab: u8` ou enum) +
   mover a lista atual para a tab "Disponíveis". BUILD VERDE.
2. Tab "Equipar": selects por slot que trocam o item (build_edit `set_slot_item`). BUILD VERDE.
3. Apagar items adicionados + marca de origem (api/user). BUILD VERDE.
4. Adicionar item por texto colado (reutiliza parser). BUILD VERDE.
5. Mods craftados (importer + cor no tooltip). BUILD VERDE.
Se ficares sem tempo, para num passo com BUILD VERDE e reporta o que falta.

## Regras
- Mantém o estilo visual existente (Theme `th`, FONT, cores de raridade já definidas).
- Comentários e nomes em português, como o resto do ficheiro.
- NÃO toques em gems_screen.rs nem na lógica de gems.
- Testa o build (core + app-gpui) ANTES de reportar. Reporta com `hc send t1p "..."`.
