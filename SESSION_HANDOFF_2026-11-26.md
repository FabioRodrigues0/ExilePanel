# Handoff da sessão — 2026-11-26

Documentação completa do que foi feito hoje e como continuar amanhã.
Alvo: **app-gpui** (frontend GPUI nativo; o Tauri/webview é legado). Objetivo da sessão:
**coluna do meio dos Items** + melhorias nas **Gems** + **Overview**, delegando a agents.

---

## 1. FEITO (código) — build app-gpui VERDE ✅

Build verificado verde (1m43s, só warnings). Ficheiros são **untracked** (git `??`), em disco.

### 1.1 Fix crítico — `gems_screen.rs` não compilava
- O struct `GemTip` tinha o campo `corrupted: bool` mas `GemTip::load` nunca o inicializava
  → erro "missing field". **O app-gpui não buildava de todo** antes disto.
- Liguei `corrupted` por `with_gem_tip(...)` → `GemTip::load(...)`. Fonte do dado:
  `core::build_view::gems()` → `GemView.corrupted` (já existia; vem de
  `character_items.corrupted` com `rarity='gem'` via LEFT JOIN).

### 1.2 Gem corrupted marcada (queixa do user: "no hover não está marcado")
- `app-gpui/src/gems_screen.rs`:
  - Hover (`GemTip::render`): mostra **"Corrompida"** a vermelho (0xd20000) no cabeçalho.
  - Card: nome da gem a vermelho (`th.bad`) quando corrupted.
  - Ícones de supports corrompidos: borda vermelha.
  - Threading: `with_gem_tip` e `supports: Vec<(String,bool,i64,i64,bool)>` levam `corrupted`.

### 1.3 Crafted-mods no hover de item (queixa: "mods craftados aparecem como normais")
- `app-gpui/src/items_screen.rs` (`ItemTip::render`, loop dos `expls`):
  - `kind=='crafted'` → azul-claro `0xb4c9ff`; `kind=='fractured'` → tan `0xa29162`; resto azul normal.
  - **NOTA:** os dados atuais têm tudo como `explicit` (sem craftedMods). Só aparece **após
    re-importar** a personagem COM o importer a gravar `craftedMods`/`fracturedMods` com
    `kind='crafted'`/`'fractured'` em `character_mod_lines`. **Importer POR FAZER.**

---

## 2. INFRA (resolvido hoje)

- **DISCO era crise:** `/var/home` estava a **100%** (2.3G livre) → builds falhavam (ENOSPC).
  Raiz = `target/`. Apaguei `src-tauri/target` (54G) + `app-gpui/target` (5.2G), **ambos
  gitignored** → **60G livre**. tmpfs `/tmp` estava cheio pelos 4 target dirs (~12.6G) → apaguei.
- **NÃO apagar `src-tauri` (source):** `core/Cargo.toml` tem
  `pob-engine = { path = "../src-tauri/pob-engine" }` (o gpui depende via core). Além disso
  `src-tauri/src` tem alterações NÃO commitadas (fora do GitHub origin FabioRodrigues0/ExilePanel).
  Só se apaga `target/` (cache regenerável).

- **OLLAMA LOCAL instalado** (motor ilimitado/offline, GPU):
  - Bazzite root imutável → via **linuxbrew**, não o install script.
  - `brew install --cask ollama-binary` (0.40.18) = backend **GPU/CUDA**. Deteta GTX 1660 SUPER
    (CUDA 7.5, 5.6G VRAM, 4.9 livre).
  - **`qwen2.5-coder:3b` = 83 tok/s na GPU** (cabe todo; RÁPIDO, usável como agente).
  - `qwen2.5-coder:7b` NÃO cabe (4.7G > 4.9 livre) → offload = 1 tok/s (inútil). (Pode remover-se.)
  - Serve: `bash -c 'eval "$(/home/linuxbrew/.linuxbrew/bin/brew shellenv)"; ollama serve'`
    (porta 11434, keep-alive 5min liberta VRAM quando idle).
  - **3B = bom p/ mecânico/boilerplate; FRACO p/ lógica dura** (delta gems, popover GPUI).

- **CLIs de agents (desinstalei a pedido):** `codex` (npm+pnpm) e `pi` (`~/.pi`) removidos.
  `kirocrew` = cota MENSAL gasta (fica instalado). `freebuff` = user já tinha removido.

---

## 3. AGENTS / QUOTAS (tudo esgotado hoje)

| motor | estado hoje | reset |
|-------|-------------|-------|
| ori / OpenRouter free (opencode) | free-models-per-day esgotado; saldo $0 (pagos encravam) | **00:00 UTC (diário)** |
| cursor-agent | weekly limit | ~1 dia |
| agy (Antigravity/Gemini) | sem cota | ~6.7 dias |
| kirocrew | cota mensal gasta | próximo mês |
| pi / junie | sem auth útil (pi desinstalado) | — |
| ollama local 3B | **disponível** (83 tok/s) | ilimitado |

- **Sessões opencode GUARDADAS** (resumíveis com contexto, p/ quando o free resetar):
  - items = `ses_de69e6d27ffeuhQR6tXclBUmUv`
  - gems  = `ses_de69e6c6effedekaZWjhHVVOtk`
  - overview = `ses_de6a20fb4ffeBx30bl5dv5lC2Z`
  - Retomar: `ori opencode --model nvidia/nemotron-3-ultra-550b-a55b:free -- -s <id>` (confirmar flag
    de resume do opencode) OU relançar fresco a partir dos briefs (mais fiável).

---

## 4. RESEARCH (specs prontos)

- `RESEARCH_BIG_TASKS.md` (subagent Claude) — impl dos grandes:
  - **Métricas DPS do PoB:** Average/Hit/Total/DoT/**Combined**/**Full** DPS; default=CombinedDPS;
    troca via `powerStatList`. Gap: o nosso calc Rust não tem FullDPS nem selector.
  - **Delta gem/support:** o **core JÁ TEM** `core::calc::calculate_ex(exclude)` + `contribution_deltas`
    + `top_skill` (usado no hover "+X% por support"). Receita p/ ordenar gems: base 1×, excluir cada
    support, ordenar pelo delta de CombinedDPS. ⇒ ordenação por dano é VIÁVEL sem motor novo.
  - **GPUI select/dropdown:** sem nativo; padrão `deferred(anchored()...) + on_mouse_down_out` + estado
    `open:bool`. Já há `ui::dropdown`/`ui::tabs` no gpui-spike e sub-tabs reais em `main.rs L1815-1842`
    (padrão a copiar). Esboço completo no ficheiro.
  - NOTA: `reference/` está em `ExilePanel/reference/` (um nível ACIMA do working dir app).
- `/var/home/fabio/Downloads/deep-research-report.md` (user) — CLIs de IA grátis/quotas (local Ollama
  = fix sem quota; OpenRouter 50/dia free).

---

## 5. PENDENTE (os "grandes") — por fazer

Briefs no repo: `BRIEF_CODEX_ITEMS.md`, `BRIEF_AGY_GEMS.md`, `BRIEF_OVERVIEW.md`.

### Items (`items_screen.rs`, `core/build_view.rs`, `core/build_edit.rs`, `main.rs`)
- Coluna do meio = **2 sub-tabs**: **"Equipar"** (select por slot, escolhe item do pool) +
  **"Disponíveis"** (a lista atual = pool; **adicionar** item de teste por texto colado;
  **apagar** só os adicionados pelo user — marca `source` api/user; os da API não se apagam).
- **Mods craftados:** importer a gravar `craftedMods`/`fracturedMods` (o tooltip já colore).

### Gems (`gems_screen.rs`, `core/build_view.rs`, `core/build_edit.rs`, `main.rs`)
- **Selects de support ENTRE o título (nome) e a linha do dano**: trocar/adicionar/remover supports;
  adicionar gem nova.
- **Delta por gem + ordenação** por dano (reutilizar `core::calc::calculate_ex`); **modos de métrica**
  (Combined / Full / Average) com select — estado no `ExileApp`.

### Overview (`overview_screen.rs`, ISOLADO)
- Painel resumo estilo PoB Redux: Ofensiva (DPS) / Defesas (Life/ES/Mana/Armour) / Resistências.

---

## 6. COMO CONTINUAR AMANHÃ

1. **Build (distrobox `exilepanel-dev`, sem workspace root):**
   - core: `distrobox enter exilepanel-dev -- bash -lc 'cd .../core && cargo check'`
   - app-gpui: `distrobox enter exilepanel-dev -- bash -lc 'export PATH=$HOME/.rustup/toolchains/1.95.0-x86_64-unknown-linux-gnu/bin:$PATH; export CARGO_TARGET_DIR=/tmp/app-gpui-target; cd .../app-gpui && cargo build'`
2. **Correr a app (precisa env Wayland forwardado — senão sai logo com erro EGL):**
   `distrobox enter exilepanel-dev -- bash -lc 'export WAYLAND_DISPLAY=wayland-0 DISPLAY=:0 XDG_RUNTIME_DIR=/run/user/1000 XDG_SESSION_TYPE=wayland; cd .../app-gpui && /tmp/app-gpui-target/debug/app-gpui'`
3. **Motores (por ordem de preferência p/ os grandes):** free OpenRouter resetado (Nemotron 550B via
   opencode, sessões guardadas) → Claude → ollama local 3B (mecânico).
4. **Delegar via hc (`/hc`):** agents interativos `hc run --bg --name X --cwd <repo> <agent> -i "<task>"`;
   o user confirma trust prompts (o classifier bloqueia-me a mim). opencode: lançar e `hc send` a task.

**Prioridade sugerida:** (1) importer craftedMods (fecha o item já feito); (2) ordenação de gems por
delta (core já pronto); (3) selects de support nas gems; (4) sub-tabs + selects por slot nos items;
(5) overview.
