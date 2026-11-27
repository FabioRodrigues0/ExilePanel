# Tarefa (ollama/qwen2.5-coder:3b): polir VISUAL do Overview p/ ficar como PoB Redux

App GPUI nativo (Rust). Trabalha **SÓ** em **UM** ficheiro:
`app-gpui/src/overview_screen.rs`

**PROIBIDO** tocar em: `main.rs`, `items_screen.rs`, `gems_screen.rs`, `core/`,
a assinatura de `pub fn render(...)`, e as fns `unique_skills`, `resolve_main_group`,
`main_skill`, `card_wrap`. NÃO mudes tipos, assinaturas nem a lógica. SÓ estilo
(cores, tamanhos de texto, padding, gaps, disposição dos cards).

## O que mexer (fns PURAS, só layout/estilo)
- `header_card` — aproximar do header do PoB Redux: nome grande, DPS gigante da
  skill principal, badge da skill ao lado, sub-linha cinzenta (ritmo/crit/hit).
- `top_stat_row` — 4 tiles lado a lado: Effective HP · Life · Energy Shield · Mana.
- `resist_row` — 4 resistências numa fila.
- `defences_card` — grelha das stats defensivas (armour/evasão/bloqueio/etc).
- `stat_tile`, `resist_tile` — afinar o tile base (tamanhos, cor, espaçamento).

Referência visual: painel direito do PoB Redux (fonte: `reference/pob-redux-src`,
UM nível ACIMA do working dir — procura o componente de Overview/sidebar). Objetivo:
cards limpos, tipografia hierárquica, números grandes a destaque.

## REGRA DE OURO — build TEM de ficar VERDE (exit 0) a cada passo
Corre ISTO depois de CADA edição; se der erro, DESFAZ a edição antes de continuar:
```sh
distrobox enter exilepanel-dev -- bash -lc 'export PATH=$HOME/.rustup/toolchains/1.95.0-x86_64-unknown-linux-gnu/bin:$PATH; export CARGO_TARGET_DIR=/tmp/app-gpui-target; cd /var/home/fabio/Documents/ExilePanel/ExilePanel/app-gpui && cargo build 2>&1 | tail -20'
```
Só helpers de estilo que JÁ existem no ficheiro/código são permitidos (ex.:
`.px_3() .py_2() .gap_2() .rounded_sm() .text_size(px(16.0)) .bg(th.bg_1)
.border_1() .border_color(th.line_1) .text_color(th.c_rare)`). NÃO inventes métodos.
NÃO corras a app (`cargo run`) — o user faz isso.

## Report
No fim: `hc send t1p "<o que mudaste + build verde? sim/não>"`.
Se encravares ou o build não ficar verde, reverte e reporta o estado.
