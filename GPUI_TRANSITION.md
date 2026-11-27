# ExilePanel → GPUI — Plano de transição

> Objetivo: UI nativa (GPU, Rust), component-based, a resolver a lentidão
> pontual do webview WebKitGTK. Autor: planeamento 2026-11-20.
> Estado: **PLANO — não começou execução.** Ver "Decisões a confirmar" no fim
> antes de arrancar.

---

## 0. Porquê & o que muda

**Hoje:** Tauri = backend Rust (`src-tauri/`) + frontend web (`src/js`, `src/css`)
dentro de um webview WebKitGTK. A lentidão vem do webview (layout/paint em DOM,
ponte IPC `invoke` por cada ação, GC do JS), não do Rust.

**GPUI** (lib de UI do team do Zed): retido + acelerado por GPU. macOS=Metal,
Linux/Windows=Blade (Vulkan). Tudo em Rust → **deixa de haver fronteira JS↔Rust**:
a UI chama a lógica (`account`, `calc`, `price_check`, `pob`) por chamada de função
direta, sem IPC, sem serializar JSON por clique. Alinha com a direção já tomada de
embutir o motor PoB em Rust ([[project_pob_engine_embed]]).

**Natureza da mudança:** Tauri **não** hospeda GPUI (Tauri = webview). Isto é
**substituição total do frontend** — passa a ser um binário GPUI nativo que
reutiliza os módulos Rust que já temos. Grande, mas feito aos poucos atrás de um
2º binário (`app-gpui`) sem partir o `app` atual.

---

## 1. Riscos a validar ANTES de comprometer (Fase 0 = spike)

Nenhum código de produto antes de o spike provar isto nesta máquina
(Bazzite, Wayland/X11 — ver [[project_dev_environment]]):

| # | Risco | Porque é crítico | Teste do spike |
|---|-------|------------------|----------------|
| R1 | **Overlay transparente + always-on-top + click-through** sobre o jogo | A price-check é overlay por cima do PoE. Se GPUI não fizer janela borderless transparente com click-through em Linux, mata o caso de uso principal. | Janela GPUI transparente, sempre no topo, por cima do jogo em fullscreen-windowed; rato passa para o jogo quando não está sobre a UI. |
| R2 | **GPUI em Linux/Bazzite** (Blade/Vulkan) estável no hardware do user | GPUI é pré-1.0, dependência via git do repo do Zed (não crates.io estável); API muda. | `cargo run` de uma janela "hello" com os nossos tokens e a fonte Fontin. |
| R3 | **Wayland vs X11** (foco, posição, global shortcut do clipboard-watcher) | O watcher do clipboard + hotkey tem de continuar a funcionar; posicionar a overlay junto ao cursor. | Hotkey global + ler clipboard + abrir a overlay na posição certa nos dois. |
| R4 | **Render da árvore passiva** (canvas enorme, pan/zoom, sprites) | É o ecrã mais pesado; hoje é canvas/SVG. Em GPUI é desenho imediato próprio. | Desenhar ~1500 nós + linhas com pan/zoom fluido. |
| R5 | **Arte de itens/gems** (webp do jogo via `gamedata://`) | Protocolo custom do Tauri desaparece; precisa de loader de imagem próprio. | Carregar um webp de base-item e renderizar. |
| R6 | **Auto-updater** (hoje `tauri-plugin-updater`) | Sem Tauri, perde-se o updater. | Decidir: manter shell Tauri só p/ update? crate próprio? Adiável. |

**Se R1 falhar**, reavaliar: manter a overlay em webview e migrar só os ecrãs
internos (híbrido), ou abandonar GPUI. Decisão de gate no fim da Fase 0.

---

## 2. Arquitetura alvo (component-based)

```
exilepanel/
  core/            (lib crate NOVA) — extraído de src-tauri/src sem Tauri:
                   account, calc*, price_check, pob, db, gamedata, settings,
                   timeless, logs. Zero deps de UI. Testável sozinho.
  app/             (bin Tauri atual) — fica a funcionar durante a transição,
                   passa a depender de `core`.
  app-gpui/        (bin NOVO) — UI GPUI. Depende de `core` + `ui` (componentes).
  ui/              (lib crate NOVA) — design system + componentes reutilizáveis.
```

**Regra component-base:** cada peça visual é um componente em `ui/` usado em
vários ecrãs. Alterar o componente = altera em todo o lado de uma vez. Nada de
markup duplicado por ecrã.

### 2.1 Design tokens → `ui::theme`
Já temos tokens limpos em `src/css/theme.css` (oklch) — portar 1:1 para uma
struct `Theme` em Rust (cores `bg_0..3`, `line_*`, `ramp_*`, rarity
`c_unique/rare/magic/normal`, elementos `c_fire/cold/lightning/chaos/life/mana/es`,
`ok/warn/bad`, foco). Fonte **Fontin SmallCaps** (`src/fonts/`) carregada no GPUI.
Um só sítio para a paleta → troca de tema trivial.

### 2.2 Biblioteca de componentes (inventário inicial)
Derivados dos ecrãs atuais + designs de referência (secção 5):

- **Primitivos:** `Panel` (moldura dourada do jogo), `Button`, `IconButton`,
  `Checkbox`, `Toggle`/`ModeButton` (MIN/MAX), `Slider` (range de roll),
  `Badge` (Hunter/Elder, "NOT CORRUPTED", tier S2/P3), `Tabs`, `Collapsible`,
  `Table`, `Tooltip`, `TextInput`, `Dropdown`, `Spinner`.
- **Domínio PoE:** `ItemHeader` (nome por raridade + base + classe),
  `ItemCard` (item completo do jogo c/ mods coloridos por tier — ver img. trade
  results), `StatRow` (checkbox + texto + valor + delta inline + MIN/MAX),
  `RequirementsLine` (bloco "Requirements:" numa linha), `SocketDisplay`
  (W-B-R links), `CurrencyAmount` (ícone + nº), `PriceRow` (preço/iLvl/Q%/conta/listado),
  `RarityText`, `ModeToggle`, `DeltaChip` (verde/vermelho vs equipado),
  `GemTooltip` (já desenhado no JS, portar — [[project_next_steps]]).
- **Layout:** `SidebarNav`, `ScreenScaffold`, `OverlayWindow` (transparente).

---

## 3. Fases

### Fase 0 — Spike (gate) — **bloqueia tudo**
Provar R1–R5 (secção 1). Entregável: branch `spike/gpui` com uma janela
transparente overlay + hello na fonte/tokens certos + um nó de árvore + um webp.
**Decisão go/no-go** com o user no fim.

### Fase 1 — Fundação
1. Extrair `core/` de `src-tauri/src` (mover módulos, tirar `#[tauri::command]`
   para wrappers finos; o `app` Tauri passa a chamar `core`). Testes passam.
2. `ui/` com `Theme` + primitivos + 3-4 componentes de domínio.
3. `app-gpui/` arranca uma janela com `SidebarNav` + ecrã vazio.

### Fase 2 — Price-check overlay primeiro (menor + mais pedido)
É o ecrã com maior ganho de perf e onde o user pediu melhorias concretas
(secção 5). Porta `OverlayWindow` + `ItemCard` + `StatRow` + resultados trade.
Valida o fluxo clipboard-watcher → parse (`core::price_check`) → render → search.

### Fase 3 — Ecrãs internos
Ordem por dificuldade crescente: **Stashes** (sell-finder) → **Personagens** →
**Overview/Dashboard** → **Calculator** → **Árvore passiva** (R4, a mais dura) →
**Settings** → **Skill editor**.
Cada um atrás de navegação própria; `app` Tauri continua a servir o resto até o
par estar pronto.

### Fase 4 — Corte & limpeza
i18n (todo em `ui`, chaves partilhadas — ver [[project_i18n]]), auto-updater
(R6), remover `src/js`, `src/css`, Tauri. `app-gpui` passa a `app`.

---

## 4. Reutilização de lógica (o que NÃO se reescreve)
Fica tudo em `core/` e é chamado direto (sem IPC):
`account` (sell-finder, valuation, stash, pricing), `calc*` (DPS/stats),
`price_check` (parser, stats_db, trade, focus), `pob` (motor embutido),
`db`, `gamedata`, `settings`, `timeless`. Só muda a **camada de apresentação**.

---

## 5. Requisitos da price-check overlay (deste pedido + imagens de referência)
Imagens do user: ExilePanel atual, Exiled Exchange 2, Sidekick, PoE Overlay II.
Estes requisitos valem já como spec do `app-gpui`; os que são baratos também se
fazem no JS atual entretanto (ver secção 7):

1. **Mais espaço vertical** — overlay mais alta, linhas com mais respiro
   (hoje está apertada — img. 1).
2. **Delta vs equipado inline** — o ganho/perda aparece **à frente do stat do
   item** (como a coluna SCORING do PoE Overlay II), não num bloco no fundo. Os
   stats que não existem como linha do item (DPS, EHP, totais) ficam num bloco
   "Efeito na build" em baixo. *(Feito no JS — ver secção 7.)*
3. **Requirements numa linha** — "Requirements:" e depois uma só linha
   "Level 42 · Str 40 · Dex 40", não uma linha por requisito. *(Feito no JS.)*
4. **Pesquisa por nº de sockets e nº de links** — item com sockets não dá preço
   real sem isto. *(Backend + JS já feitos; `StatRow` seletável de sockets/links,
   como o "Sockets: 1" do Sidekick.)*
5. **Mods +Level seletáveis** — ex. "+1 to Level of all Spell Skills",
   "+3 to Level of all Minion Skills" (ee2 e Sidekick mostram-nos seletáveis).
   *(Fallback de wording PoE1 "Skill Gems"→"Skills" feito no `stats_db`.)*
6. **Design de referência a imitar:** header do item com moldura; badges
   (raridade, corrupção, influência); `ItemCard` nos resultados com mods
   coloridos por tier (P/S + nº); Collapse/Hidden de grupos; "N of M stats";
   valor estimado + fiabilidade (PoE Overlay II); botão trade.

---

## 6. Paralelização por bots (quando o user aprovar a execução)
Depois do go da Fase 0, dividir por crates/componentes independentes:
- Bot A: extrair `core/` + fazer `app` Tauri compilar contra ele (mecânico).
- Bot B: `ui/theme` + primitivos.
- Bot C: `ui` componentes de domínio PoE.
- Bot D: `app-gpui` overlay price-check (depende de B, C).
Coordenar por crate para não colidirem. Cada bot entrega com testes/compila.

---

## 7. Já feito no JS atual (alívio imediato, surface que será reescrita)
Feito hoje (2026-11-20) no app vivo enquanto o GPUI não existe:
- Delta vs equipado **inline** na linha do stat + sobras no bloco de baixo
  (`quick-check.js`).
- **Requirements numa linha** (`quick-check.js`).
- **+Level mods PoE1** seletáveis (`stats_db.rs` fallback "Skill Gems"→"Skills").
- (Já antes) pesquisa por sockets/links.

---

## 8. Decisões a confirmar com o user antes de arrancar
1. **Fase 0 primeiro?** (Recomendado) Provar o overlay transparente antes de
   investir — ou saltar direto para a fundação assumindo o risco?
2. **Overlay transparente é gate?** Se GPUI não fizer click-through em Linux,
   aceitamos híbrido (overlay fica em webview, resto nativo) ou é no-go?
3. **Manter shell Tauri só para auto-update**, ou crate de update próprio?
4. **Liberdade de design:** manter o visual atual 1:1 ou aproximar dos refs
   (ee2/Sidekick/PoE Overlay II)? O user deu liberdade — proponho aproximar nos
   componentes novos e rever contigo.

---

## 9. ESTADO DE EXECUÇÃO — 2026-11-20 (sessão de execução)

Fases 0, 1, 2 e 3 **feitas e a compilar verde**. R1 (janela+transparência) e R3
(clipboard) **confirmados pelo user ao vivo**; Stashes live confirmado ("apareceu
as tabs"). A app GPUI nativa corre com lógica real, **sem IPC**.

### 9.1 Crates / ficheiros
```
core/                    lib pura (~18k linhas movidas de src-tauri): account, calc*,
                         price_check, pob, db, gamedata, settings, timeless. SEM Tauri.
src-tauri/               app Tauri (continua), depende de core (core = { path="../core" }).
gpui-spike/ui/           design-system: theme.rs (Theme + presets dark/midnight/amber/
                         contrast + presets()/by_name()) + components.rs (22 componentes).
gpui-spike/app/          demo do spike (R4 passive_tree, showcase) — referência.
app-gpui/                A APP NOVA (bin GPUI). Ficheiros:
  Cargo.toml             deps: gpui + gpui_platform (features=["wayland"]!) + ui(path) +
                         core(path) + tokio + reqwest + serde/serde_json.
  src/main.rs            ExileApp: 7 ecrãs + bridge async/auth + overlay close-on-blur.
  src/auth.rs            token OAuth (reusa oauth_tokens.json da app Tauri) + refresh +
                         league()/game()/settings()/account_name()/user_db_path()/
                         game_db_path()/theme_name()/save_theme_name().
  src/passive_tree.rs    R4 canvas (copiado do spike; dados FAKE — ligar à árvore real).
```

### 9.2 Como compilar e correr (container distrobox `exilepanel-dev`)
```sh
distrobox enter exilepanel-dev -- bash -lc '
  export PATH="$HOME/.rustup/toolchains/1.95.0-x86_64-unknown-linux-gnu/bin:$PATH"
  export CARGO_TARGET_DIR=/tmp/app-gpui-target     # disco /var/home ~cheio
  cd .../app-gpui && cargo build'
# correr:
distrobox enter exilepanel-dev -- bash -lc '
  export PATH="$HOME/.rustup/toolchains/1.95.0-x86_64-unknown-linux-gnu/bin:$PATH"
  /tmp/app-gpui-target/debug/app-gpui'
```

### 9.3 Gotchas (CUSTARAM TEMPO — não repetir)
- **`gpui_platform` precisa `features=["wayland"]`** (default não traz) senão corre
  HEADLESS (sem janela, WAYLAND_DEBUG vazio). `x11` falha link (falta libxkbcommon-x11).
- Toolchain **rustup 1.95.0** no PATH (o 1.91 do Fedora não compila gpui/oo7).
- `App::spawn(async |cx: &mut AsyncApp|)`; `AsyncApp::update(|app|..)` devolve **R direto
  (não Result)**. `Context::spawn(async |this: WeakEntity, cx|)`. Clipboard:
  `app.read_from_clipboard().text()`. Timer: `cx.background_executor().timer(Duration)`.
- Agents em background PRECISAM `< /dev/null` (senão bloqueiam em "reading stdin").

### 9.4 Ecrãs (app-gpui/src/main.rs) — 7/7 reais
0 Price Check (core::parser + R3 clipboard + 🔍 trade live sem auth) · 1 Stashes (live
GGG) · 2 Personagens (live) · 3 Overview (local) · 4 Calculator (core::calc + 2 DBs
numa thread) · 5 Árvore (R4, dados fake) · 6 Settings (toggles gravam settings.json +
seletor de TEMAS ao vivo).

### 9.5 Overlay / janela
Janela PRINCIPAL = persistente (Server decorations/barra, transparente, Normal). **O
close-on-blur foi REVERTIDO** porque a app é 1 janela só → fechava a app toda no alt-tab
para o jogo. O overlay transitório do price-check (borderless + fecha-ao-clicar-fora) tem
de ser uma **JANELA SEPARADA** (2º `open_window`), para a principal não morrer. GNOME não
faz always-on-top (sem wlr-layer-shell). Padrão a implementar (9.6).

### 9.6 FALTA (continua amanhã)
- **Árvore real**: carregar layout (nós+ligações+posições) da game DB + nós alocados do
  char, em vez do demo fake.
- **Calculator**: seleção de skill/config/weapon-set (hoje ws=0), breakdown/hover das stats.
- **Price Check**: delta vs equipado (precisa calc do char + item do slot); tier dos mods;
  afinar moeda/tempo nos resultados trade.
- **Settings**: edição de TEXTO p/ Liga/Hotkey (precisa input stateful no gpui — captura
  de teclas; hoje só toggles + temas).
- **Overlay**: posicionar junto ao cursor; separar "app persistente" vs "overlay price-check".
- **Fase 4**: i18n (strings PT hardcoded no ui/app), auto-updater, cortar o frontend JS/Tauri.
- Rever visual da Árvore (user: "meio estranha" — é o demo).
