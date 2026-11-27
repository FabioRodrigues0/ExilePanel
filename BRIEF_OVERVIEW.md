# Tarefa (ori/overview): polir o ecrã Overview estilo PoB Redux

App GPUI nativo (Rust) em `app-gpui/`. Trabalha **SÓ** em:
- `app-gpui/src/overview_screen.rs` (único ficheiro que mexes)

**NÃO toques** em `items_screen.rs`, `gems_screen.rs`, nem em `core/` nem `main.rs`
(outros agentes mexem lá em paralelo). Overview é ecrã isolado. Reporta no fim:
`hc send t1p "<resumo + estado build>"`.

## Build / verificar (OBRIGATÓRIO, exit 0)
```sh
distrobox enter exilepanel-dev -- bash -lc 'export PATH=$HOME/.rustup/toolchains/1.95.0-x86_64-unknown-linux-gnu/bin:$PATH; export CARGO_TARGET_DIR=/tmp/app-gpui-target-overview; cd /var/home/fabio/Documents/ExilePanel/ExilePanel/app-gpui && cargo build 2>&1 | tail -25'
```
Build TEM de ficar verde. NÃO corras a app (`cargo run`) — o utilizador faz isso.

## Objetivo
`overview_screen.rs` já existe (~438 linhas) e mostra um resumo da build. Melhora-o
para um painel-resumo limpo ESTILO PoB Redux. ESTUDA `reference/pob-redux-src` (procura
o painel de sidebar/overview: DPS, Life/ES/Mana, resistências, defesas) e aproxima o layout.

Painel-resumo deve mostrar, bem organizado em secções/cards:
- **Ofensiva:** DPS da skill principal (Combined/Total), hit, dano por tipo se disponível.
- **Defesas:** Life, Energy Shield, Mana, Armour/Evasion, block/supress se existir.
- **Resistências:** Fire/Cold/Lightning/Chaos (cor por elemento; vermelho se abaixo do cap).

Usa os dados que o read-model já expõe (vê o que `overview_screen.rs` já lê do estado/
`BuildView`/stats). NÃO inventes campos novos no core — se um valor não existir no
read-model, omite-o (não alteres `core/`). Reutiliza o Theme `th`, FONT e cores já no
ficheiro.

## Regras
- SÓ `overview_screen.rs`. Mantém estilo visual existente (teal 0x1ba29b, cores de dano).
- Comentários e nomes em português, como o resto do ficheiro.
- Build verde antes de reportar. Reporta com `hc send t1p "..."`.
