# RESEARCH_BIG_TASKS — 3 features (READ-ONLY, 2026-11-26)

Spec de preparação (sem editar código). Alvo = app GPUI (`app-gpui`), calc em
`core`. Caminhos absolutos a partir de `/var/home/fabio/Documents/ExilePanel/`.

Referências PoB2 locais: `reference/pathofbuilding-2-src-0.23.1/src/` (vanilla,
tem labels/powerStatList) e `reference/pob-redux-src/` (Tauri+Lua; o nosso
Cargo.lock `gpui 0.2.2 @ 0a514d7`). O nosso calc Rust NÃO corre o motor Lua —
só o HOVER poe2 usa o motor via `core/src/pob.rs` (ver MEMORY).

---

## FEATURE 1 — Métricas de DPS do PoB / PoB-Redux

### 1.1 Definições exatas (fonte: `CalcOffence.lua`, `BuildDisplayStats.lua`, `Data.lua`)

Fonte do agregado por-skill: `reference/pathofbuilding-2-src-0.23.1/src/Modules/CalcOffence.lua`.

- **Average Damage / Average Hit** (`output.AverageDamage`, L4571):
  `AverageHit * HitChance/100`. "Average Hit" = dano médio de 1 golpe
  (crit+não-crit já ponderados); "Average Damage" multiplica pela chance de
  acertar. É o headline quando `skillData.showAverage` (skills de 1 disparo:
  traps, mines, totems de 1 hit, etc.).
- **Hit DPS / Total DPS** (`output.TotalDPS`, L4576):
  `AverageDamage * (HitSpeed or Speed) * DpsMultiplier * quantityMultiplier`.
  Só o dano de GOLPE por segundo. Label na UI = "Hit DPS"
  (`BuildDisplayStats.lua` L73). `WithImpaleDPS = TotalDPS + ImpaleDPS` (L6373).
- **DoT DPS** (`output.TotalDot`, L6139):
  `TotalDotInstance * speed * Duration * DpsMultiplier * qty`, com cap
  `data.misc.DotDpsCap`. Label "DoT DPS" (L76). `TotalDotDPS` (L6450-6459) =
  soma de TODAS as fontes de DoT da skill (poison+ignite+bleed+caustic/burning
  ground+corrupting blood+decay), também com cap.
- **Combined DPS** (`output.CombinedDPS`, montado L6266→6471) — a métrica
  "tudo somado para ESTA skill":
  1. `baseDPS = showAverage ? AverageDamage : TotalDPS` (L6265).
  2. `+ TotalDotDPS` (se não showAverage, L6463-6465).
  3. `+ ImpaleDPS` (L6378), `+ MirageDPS` (mirages/ancestrais, L6416+),
     `+ ailments` (bleed/poison/ignite via `CombinedAvg`, L6272-6283).
  4. No fim: `* bestCull * ReservationDpsMultiplier` (L6471).
  → É o DPS "honesto" de uma única skill (golpe + ailments + DoT + impale +
  mirage, com cull/reservation). **É o que usamos como headline** (ver 1.4).
- **Full DPS** (`output.FullDPS`, `Modules/Calcs.lua` `calcs.calcFullDPS`
  L251-): soma do `TotalDPS*count` (+ DoT) de **TODAS as skills marcadas
  `socketGroup.includeInFullDPS`** — vários socket groups ao mesmo tempo
  (skill principal + heralds que batem + totens + minions + skills por
  trigger). Merge em `mergeFullDPSPass` (L170): `combinedDPS += out.TotalDPS *
  actor.count`; ailments/impale/DoT agregados por `mergeStatsSpec` (max p/
  ground effects, add p/ impale/decay, cull=max). É a métrica para builds que
  espalham dano por várias skills. (A versão 0.23.1 aqui é a "Redux" com
  `fullDPSCache`/`fastCalcOptions.fullDPSOnly` p/ reuso de env — ver L95-140.)
- **Skill DPS** (`output.SkillDPS`, `Calcs.lua` L99): a lista por-skill que
  alimenta o Full DPS (`{name, dps, count, trigger, skillPart}` por actor).

Hierarquia conceptual: `AverageDamage` → (×rate) `TotalDPS`/Hit DPS →
(+DoT+ailments+impale+mirage, ×cull/reserv) `CombinedDPS` → (Σ skills)
`FullDPS`.

### 1.2 Qual mostra por omissão

- A **caixa grande de DPS** no painel principal segue a skill/socket-group
  ativo e usa `CombinedDPS` (via `output.DisplayDamage`, CalcOffence L4853-4855:
  `showAverage ? "<AverageDamage> average damage" : "<TotalDPS> DPS"`, mas o
  resumo lateral mostra Combined/Full). O **Full DPS** só aparece quando há ≥1
  grupo com `includeInFullDPS` e difere do CombinedDPS (`usedFullDPS`,
  `Calcs.lua` L97-101) — PoB mostra então uma linha "Full DPS" separada.
- A lista de stats do lado (sidebar) vem de `displayStats` em
  `reference/pathofbuilding-2-src-0.23.1/src/Modules/BuildDisplayStats.lua`
  (L43+): cada entrada tem `stat`, `label`, `flag`/`condFunc` que decidem se é
  mostrada (ex. "Hit DPS" só com flag `notAverage`; "DoT DPS" sempre que há DoT;
  "Total DPS inc. DoT" só se difere e não há ailments).

### 1.3 Como o utilizador troca o "output stat" mostrado

Mecanismo = `CalcsTab.powerStat` + `data.powerStatList`.

- Lista de opções: `reference/pathofbuilding-2-src-0.23.1/src/Modules/Data.lua`
  L131 `data.powerStatList = { {stat="FullDPS",label="Full DPS"},
  {stat="CombinedDPS",label="Combined DPS"}, {stat="TotalDPS",label="Hit DPS"},
  {stat="WithImpaleDPS",...}, {stat="AverageDamage",label="Average Hit"},
  {stat="TotalDot",label="DoT DPS"}, {stat="PoisonDPS"}, ... defesas, atributos,
  EHP, resistências, etc. }`. É um **dropdown** na Calcs tab ("Stat:") +
  reutilizado no sort de items/gems e no "node power" da árvore.
- `CalcsTabClass:CalculatePowerStat(selection, original, modified)`
  (`Classes/CalcsTab.lua` L701) usa `data.powerStatList.GetFromOutput(output,
  selection)` (`Data.lua` L190) p/ extrair o valor da métrica escolhida de um
  `output`. `GetFromOutput` aplica `transform`/`combinedOffDef` se existir.
- Trocar a opção muda: a cor/peso dos nós da árvore, a ordenação de items
  (`ItemDBControl.lua` L250) e gems, e as comparações de hover.

### 1.4 O nosso lado (`core`) e gaps

- `core/src/calc.rs`: `CalcResult{ stats: HashMap<String,Stat>, skills:
  Vec<SkillOut> }` (L463-477). Por-skill temos `CombinedDPS`, `EffectiveDPS`,
  `DPS`, `AverageDamage`, `TotalDot`, `PoisonDPS`, etc. em `SkillOut.stats`.
- `core/src/calc.rs::top_skill` (L921) já escolhe a skill headline pela ordem
  `CombinedDPS → EffectiveDPS → DPS → AverageDamage` — espelha o
  `CombinedDPS`-first do PoB. `app-gpui/src/gems_screen.rs::headline` (L393) e
  `overview_screen.rs::find_headline_dps` (L55) fazem o mesmo.
- **GAP 1**: NÃO temos `FullDPS` (soma cross-group `includeInFullDPS`). Para
  mostrar "Full DPS" como o PoB, seria `Σ_skills (CombinedDPS_ou_TotalDPS ×
  count)` sobre os grupos marcados — hoje só mostramos a melhor skill. Precisa
  de flag `include_in_full_dps` por grupo (importar de `character_skills`) +
  rollup novo em `core`.
- **GAP 2**: não há selector de "output stat". O `powerStatList` do PoB (1.3) é
  o modelo a portar para o dropdown da Feature 3 — a opção escolhida deve
  parametrizar tanto o headline mostrado como a métrica de ordenação da Feature
  2. Mapa de labels pronto a copiar: `Data.lua` L131-182 + `POWER_STATS` em
  `core/src/pob.rs` L46 (já mapeia nomes PoB↔nossos para o hover).

---

## FEATURE 2 — Delta de contribuição de uma GEM/SUPPORT (ordenar por dano)

### 2.1 Como o PoB calcula (toggle + recalc + diff)

- Cada socket group tem `includeInFullDPS` e cada gem um `enabled`
  (`Classes/ImportTab.lua` L1048/1083; a skill desligada não entra na modlist).
- O motor de comparação é `CalcsTabClass:GetMiscCalculator()`
  (`Classes/CalcsTab.lua` L719): devolve `(calcFunc, calcBase)` onde `calcBase`
  = output atual e `calcFunc(override, useFullDPS)` recalcula o build com um
  **override** (addNodes/removeNodes/repItem/toggleFlask/**toggle de gem via
  modList**) e devolve o novo `output`. `useFullDPS` = true quando a métrica
  escolhida é `FullDPS`.
- Sort de items/gems por impacto: `Classes/ItemDBControl.lua` L250-262 —
  para cada candidato corre `calcFunc({repSlotName=slot, repItem=item},
  useFullDPS)` e tira `measuredPower = powerStatList.GetFromOutput(output,
  sortDetail)` (a métrica do dropdown). Ordena por `measuredPower`.
- Tooltip verde/vermelho "+X": `buildMode:CompareStatList`
  (`Modules/Build.lua` L2585) diffa `baseOutput` vs `compareOutput` sobre
  `displayStats`; `FullDPS` tratado à parte (L2592).
- **Algoritmo para ordenar supports de um grupo por dano** (porta direta):
  1. `base = calc()` do build.
  2. Para cada support s do grupo: `without_s = calc(toggle s = disabled)`.
  3. `delta_s = metric(base) − metric(without_s)` com `metric` = a opção do
     dropdown (default `CombinedDPS`; `FullDPS` se o build espalha dano).
  4. Ordena supports por `delta_s` desc. (Opcional %: `delta_s/metric(base)`.)
  Para gems ativas: a "contribuição" é o próprio `CombinedDPS` da skill, ou o
  mesmo toggle-off se partilham buffs.

### 2.2 O nosso lado — JÁ TEMOS o mecanismo (reaproveitar)

O "toggle-off + diff" já existe e é usado no hover "+X% por support":

- **Exclusão de fonte**: `core/src/calc.rs::calculate_ex` (L1030) /
  `calculate_ex_added` (L1041) correm o calc OMITINDO as linhas de uma fonte
  `(owner_type, owner_id)` ao montar a modlist (`exclude: &[(String,String)]`).
  Docstring explícita: "Base da contribuição %, estilo PoB
  `getMiscCalculator(override)`: corre-se com e sem a fonte e faz-se o diff".
- **Diff de stats**: `core/src/calc.rs::contribution_deltas(base, without,
  group, sname, part)` (L941) devolve `Vec<StatDelta{stat,base,delta,pct}>`.
  Headline primeiro (`CombinedDPS → EffectiveDPS → DPS → AverageDamage →
  TotalDot`, L976-983), depois TODOS os stats que mudam na skill + globais, já
  ordenados por `|%|` (ou `|delta|` quando base=0). `StatDelta` em L914.
- **`top_skill`** (L921) = skill de referência default (a de maior headline),
  como o PoB usa a main skill.
- **Comando wired**: `src-tauri/src/gamedata.rs::source_contribution` (L653)
  — já faz base vs `calculate_ex_added(exclude)` e devolve os deltas. Repara no
  caso `owner_type == "support"` sem grupo (L700-706): descobre a própria skill
  do support (`s.supports.iter().any(|x| x.id == owner_id)`) e mede nessa skill,
  não na de maior DPS global — ESSENCIAL p/ supports em skills de DPS baixo
  (Shield Shatter). Reusar esta lógica tal e qual para o ranking.
- CLI equivalente: `src-tauri/src/cli.rs` L199-200, 250-256, 318-326.
- O motor PoB (poe2, hover) tem o espelho: `core/src/pob.rs::deltas_support`
  (L241) + `gem_toggle_dps` Lua (gerado perto de L230) + comando
  `src-tauri/src/pob.rs::pob_source_contribution` (L295, L328). `POWER_STATS`
  (`core/src/pob.rs` L46) = métricas extraídas do motor.

### 2.3 Receita para "ordenar gems/supports pela contribuição de dano"

1. Ler as gems do grupo via `core/src/build_view.rs::gems` →
   `Vec<GemGroup{gems: Vec<GemView>}>` (L45). Cada `GemView` tem
   `granted_effect_id`, `support`, e o id usado como `owner_id` no exclude.
   (O `owner_id` do support vem de `character_skills`/`character_mod_lines`;
   confirmar que é o mesmo `x.id` testado em gamedata.rs L703 — passar o item_id
   do support como em MEMORY "Characters passa item_id do support".)
2. `base = calculate_ex(.., &[])` uma vez.
3. Para cada support/gem `g`: `without = calculate_ex(.., &[("support",
   g.id)])`; `delta = contribution_deltas(&base, &without, Some(group),
   Some(skill_name), part)` → tirar a 1ª entrada (headline) como o valor de
   ordenação, OU escolher a chave da métrica selecionada no dropdown (Feature
   1/3).
4. Ordenar desc. Para gems ativas sem id de support, o valor = `CombinedDPS` da
   própria skill (headline).
5. **Métrica**: default `CombinedDPS` (o que `top_skill`/`contribution_deltas`
   já priorizam). Se/quando houver `FullDPS` (GAP 1), passa a ser a opção p/
   builds multi-skill — é o que o PoB faz com `useFullDPS`.

Custo: 1 recalc por gem (como o PoB). Hoje o calc é SQL-pesado (ver MEMORY
perf) — fazer o ranking on-demand (ao abrir o grupo), não a cada frame.

---

## FEATURE 3 — GPUI: widget SELECT/DROPDOWN + barra de SUB-TABS

GPUI = `gpui 0.2.2` git `0a514d7` (checkout em
`~/.cargo/git/checkouts/zed-a70e2ad075855582/0a514d7/crates/gpui/`). Não tem
`<select>` nativo. Padrão idiomático = **`deferred(anchored(...))`** (camada
flutuante ancorada) + estado `open: bool` no componente + `on_mouse_down_out`
para fechar.

### 3.1 O que já existe no nosso código

- `gpui-spike/ui/src/components.rs`:
  - `dropdown(theme, selected, label)` (L401) — SÓ o VISUAL do botão (texto +
    "▼"), **sem** estado/abrir/on_click. É o "closed state" pronto; falta
    ligar-lhe a lista.
  - `tabs(theme, items, active_idx)` (L206) — row de tabs com sublinhado no
    ativo, mas **sem on_click** (não troca nada). Falta a interação.
- Sub-tabs reais já implementadas à mão em `app-gpui/src/main.rs`:
  - Price-check Item|Trades: closure `tab(label, active, to_trades, th, cx)`
    (L1815-1842) — `div().id(..).on_click(cx.listener(|this,_,_,cx| {
    this.pc_show_trades = to_trades; cx.notify() }))`. Estado = bool/usize no
    `ExileApp`. **Este é o padrão a seguir para sub-tabs** (ex.
    `items_subtab: u8` L102, `active_tab: usize` L90).
- Overlays existentes em main.rs (L624+) são **janelas OS** separadas
  (`open_window`), NÃO popovers in-pane — não servem de modelo p/ dropdown.
- **Nenhum uso de `deferred`/`anchored`/`popover` ainda** (grep vazio) → é
  padrão novo, mas há exemplo oficial pronto.

### 3.2 Padrão idiomático do dropdown (exemplo oficial)

Fonte: `~/.cargo/git/checkouts/.../0a514d7/crates/gpui/examples/popover.rs`.
A `anchored()` ancora o filho na origem do próprio elemento no layout (modo
`Window`, default — `crates/gpui/src/elements/anchored.rs` L340-371:
`anchor_position = bounds.origin`), por isso basta pôr o `deferred` como filho
do botão que o menu abre junto ao botão. `snap_to_window_with_margin` impede
sair do ecrã; `deferred(...).priority(n)` garante render por cima.

Esboço mínimo de um `Select` (componente com estado):

```rust
use gpui::{
    deferred, anchored, div, px, Anchor, Context, Entity,
    IntoElement, SharedString, prelude::*,
};
use ui::theme::{Theme, FONT};

pub struct Select {
    pub options: Vec<SharedString>,
    pub selected: usize,
    open: bool,
}

impl Select {
    pub fn new(options: Vec<SharedString>) -> Self {
        Self { options, selected: 0, open: false }
    }
    pub fn value(&self) -> &SharedString { &self.options[self.selected] }
}

impl Render for Select {
    fn render(&mut self, _w: &mut gpui::Window, cx: &mut Context<Self>) -> impl IntoElement {
        let th = /* Theme a partir do App/estado */ Theme::default();
        let current = self.options[self.selected].clone();

        // Botão fechado (reutiliza o visual de ui::dropdown)
        let mut btn = div()
            .id("select-btn")
            .flex().items_center().justify_between().gap_2()
            .px_2().py_1().rounded_xs().border_1().border_color(th.line_1)
            .bg(th.bg_1).font_family(FONT).text_size(px(12.0)).cursor_pointer()
            .hover(|s| s.border_color(th.line_2))
            .on_click(cx.listener(|this, _, _, cx| { this.open = !this.open; cx.notify(); }))
            .child(div().text_color(th.fg_0).child(current))
            .child(div().text_color(th.ramp_2).text_size(px(10.0)).child("▼"));

        // Lista flutuante (só quando aberta)
        if self.open {
            let menu = self.options.iter().enumerate().fold(
                div().flex().flex_col().min_w(px(160.0)).p_1()
                    .rounded_md().border_1().border_color(th.line_1)
                    .bg(th.bg_2).shadow_lg(),
                |col, (i, opt)| {
                    let opt = opt.clone();
                    col.child(
                        div().id(("opt", i)).px_2().py_1().rounded_xs().cursor_pointer()
                            .text_color(th.fg_0).font_family(FONT).text_size(px(12.0))
                            .hover(|s| s.bg(th.bg_hover))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.selected = i; this.open = false; cx.notify();
                            }))
                            .child(opt),
                    )
                },
            );
            btn = btn.child(
                deferred(
                    anchored()
                        .anchor(Anchor::TopLeft)
                        .snap_to_window_with_margin(px(8.0))
                        .child(
                            menu.on_mouse_down_out(cx.listener(|this, _, _, cx| {
                                this.open = false; cx.notify();
                            })),
                        ),
                ).priority(1),
            );
        }
        btn
    }
}
```

Notas: `Anchor::{TopLeft,BottomLeft,...}` escolhe o canto; `.offset(point(...))`
desloca (ex. abrir por baixo do botão); nested dropdowns suportados (exemplo
`render_secondary_popover`). Emitir evento de seleção: `cx.emit(...)` com
`impl EventEmitter<SelectEvent>` (ver `ui::number_input::NumberInputEvent`).
Se for um componente simples sem entidade própria, a mesma técnica serve dentro
do `render` do `ExileApp` com um campo `select_open: bool` (sem `Entity`),
tal como as sub-tabs já fazem com bools.

### 3.3 Padrão idiomático das SUB-TABS (click-to-switch)

Mais simples — não precisa de overlay. Copiar o `tab` closure de
`app-gpui/src/main.rs` L1815-1842: row de `div`s, estado `usize`/enum no
`ExileApp`, cada um com `.on_click(cx.listener(|this,_,_,cx| { this.subtab = i;
cx.notify() }))`, sublinhado `border_b_2().border_color(ativo ? th.focus :
th.line_0)`. Ou dar `on_click` ao `ui::tabs` existente (hoje é só visual).
Esboço:

```rust
fn sub_tabs(th: &Theme, items: &[&'static str], active: usize, cx: &mut Context<ExileApp>)
    -> impl IntoElement
{
    let mut row = div().flex().gap_1().border_b_1().border_color(th.line_1);
    for (i, name) in items.iter().enumerate() {
        let on = i == active;
        row = row.child(
            div().id(("subtab", i)).px_3().py_1p5().border_b_2()
                .border_color(if on { th.focus } else { th.line_0 })
                .text_color(if on { th.fg_0 } else { th.ramp_2 })
                .font_family(FONT).text_size(px(13.0)).cursor_pointer()
                .hover(|s| s.text_color(th.fg_0))
                .on_click(cx.listener(move |this, _, _, cx| { this.subtab = i; cx.notify(); }))
                .child(name.to_string()),
        );
    }
    row
}
```

### 3.4 Alternativa "click-to-cycle" (sem overlay)

Para poucas opções (ex. trocar a métrica de DPS entre 3-4 valores), pode-se
evitar o popover: botão que faz `self.metric = (self.metric + 1) % N` no
on_click e mostra o label atual. Menos descoberta, zero layout flutuante —
útil como v1 rápida antes do Select completo.

---

## Caminhos-chave (resumo)

| Assunto | Ficheiro:linha |
|---|---|
| Combined/Total/Average/DoT DPS | `reference/pathofbuilding-2-src-0.23.1/src/Modules/CalcOffence.lua` L4571,4576,6139,6266,6450 |
| Full/Skill DPS rollup | `.../Modules/Calcs.lua` L96-140 (`calcFullDPS` L251, `mergeFullDPSPass` L170) |
| Labels dos stats (displayStats) | `.../Modules/BuildDisplayStats.lua` L43-81 |
| Dropdown de output stat (powerStatList) | `.../Modules/Data.lua` L131; uso `Classes/CalcsTab.lua` L701,719 |
| Toggle+diff p/ sort | `.../Classes/ItemDBControl.lua` L250; `Modules/Build.lua` L2585 |
| Nosso toggle-off + diff | `core/src/calc.rs::calculate_ex` L1030, `contribution_deltas` L941, `top_skill` L921, `StatDelta` L914 |
| Comando contribuição wired | `src-tauri/src/gamedata.rs::source_contribution` L653 (support case L700) |
| Motor PoB (hover poe2) | `core/src/pob.rs` `deltas_support` L241, `POWER_STATS` L46; `src-tauri/src/pob.rs::pob_source_contribution` L295 |
| Read-model das gems | `core/src/build_view.rs::gems` L45 (`GemView` L17, `GemGroup` L33) |
| Headline DPS na UI | `app-gpui/src/gems_screen.rs::headline` L393; `overview_screen.rs::find_headline_dps` L55 |
| Sub-tabs à mão (padrão) | `app-gpui/src/main.rs` L1815-1842 (`items_subtab` L102, `active_tab` L90) |
| Dropdown/tabs visuais prontos | `gpui-spike/ui/src/components.rs::dropdown` L401, `tabs` L206 |
| Popover idiomático gpui | `~/.cargo/git/checkouts/zed-.../0a514d7/crates/gpui/examples/popover.rs`; `src/elements/anchored.rs` L39,340 |

URLs: PoB2 upstream <https://github.com/PathOfBuildingCommunity/PathOfBuilding-PoE2> ·
gpui/Zed <https://github.com/zed-industries/zed> (crate `gpui`, exemplo
`crates/gpui/examples/popover.rs`).
