# GEM BLOCK — price-check de gems (e viscera)

Estado: **parse estruturado + render + pesquisa FEITOS (2026-11-22, compila
verde, 52 testes core). POR VALIDAR LIVE pelo user.** Falta só: checkbox "imbued"
na pesquisa (nome do filtro na API por confirmar) + afinar design com o user.

## FEITO 2026-11-22 (esta sessão)
- **Parser estruturado** (`core/src/price_check/parser.rs`): `ParsedItem` ganhou
  `gem_properties: Vec<(String,String)>` (Cost/Attack Speed/Cast Time/Cooldown…),
  `gem_description: Option<String>` (frase prosa), `gem_stat_lines: Vec<String>`
  ("Fires 6 Projectiles"…). Roteamento POR SECÇÃO: props (tags/Level/Quality/
  extras) → campos próprios; requirements → requirements; descrição (1 linha ≥8
  palavras) → gem_description; restantes gameplay → gem_stat_lines; NOISE
  (Experience/Supported by/Place into/Note:/This is a Support Gem/Right click) →
  descartado. Gems NÃO poluem mais `mods` (fica vazio). Teste
  `parses_gem_into_structured_fields` (Barrage real) passa.
- **Theme** `rarity()` trata "Gem" → `c_gem` (#1ba29b).
- **Card de gem** (`gem_hover_card` em app-gpui/src/main.rs): chrome = tooltip do
  jogo (card_frame+card_header partilhados), nome cor-gem, tags no subtítulo,
  Level/Quality/props (prop_row), descrição itálico cinza, stat lines AZUIS (sem
  checkbox), Imbued/Corrupted. Router em `item_hover_body`: `is_gem` → gem_card.
- **seller_card REDESENHADO = mesmo chrome do card do item** (pedido do user:
  "o hover do item da pesquisa do trade tem o mesmo design"): card_frame+
  card_header (borda/header cor-da-raridade), props via prop_row, mods AZUIS
  (c_magic). item_hover_card e seller_card agora partilham `card_frame`/
  `card_header`/`prop_row` → aspeto garantido igual.
- **Pesquisa de gem** (`core/src/price_check/trade.rs`): `MiscFilterFields`
  (gem_level/quality min + corrupted true/false) em `QueryFilters.misc_filters`;
  `GemFilterInput` + `search_gem_price(name, gem)` (type=nome da gem, sem stats).
  **Viscera/base-inválida**: `search_by_name` (query.name em vez de type).
  `start_trade_search` (app-gpui) despacha: gem → search_gem_price; sem base →
  search_by_name; resto → search_item_price_with_stats (como antes).
- Binário: `/tmp/app-gpui-target/debug/app-gpui`.

## FEITO 2026-11-22 (2ª fatia — feedback do user c/ screenshots)
- **Viscera search 400 "Unknown item name" CORRIGIDO**: o `type` do trade é a base
  SEM o prefixo de tier do nome ("Lesser Spider Queen's Head" → type "Spider
  Queen's Head"; confirmado via /api/trade/data/items categoria "Viscera").
  `search_by_name`→**`search_by_type_fuzzy`** (corta a 1ª palavra e repete enquanto
  der "Unknown item base type/name"). Dispatch: sem base → fuzzy.
- **Hover do resultado trade = estilo gem** quando pesquiso gem: `trade_results`/
  `SellerTooltip`/`seller_card` ganharam flag `gem` (= `is_gem(pc.item)`); seller
  usa `c_gem`. Mesmo chrome partilhado do card do item.
- **Layout do card** (pedido "exatamente": base stats em cima centrados, sep,
  requirements sep, sockets sep, mods à esquerda): `item_hover_card` divide `mods`
  em **base_rows** (DPS/Armour/Evasion/ES/Quality/dano-arma → `base_stat_row`
  CENTRADO, checkbox pequena só se filtrável) vs **mod_rows** (explícitos → à
  esquerda, `mod_row`). Header subtitle agora inclui a RARIDADE (base·classe·
  rarity·iLvl). `is_base_stat()` classifica. `dps_row` removido.
- Parser filtra fluff universal dos mods ("Take this to…"/"Right click"/"Place
  into an item socket").

## FEITO 2026-11-22 (3ª fatia — subsistema de pesquisa, compila verde, 55 testes core)
- **Min/max por stat DENTRO DO TIER**: cada mod filtrável tem botões `min`/`max`
  (ativo realçado `[min]`). Estado por-mod `stat_modes: HashMap<usize, StatMode>`
  (presente=incluído, Min|Max) substitui `excluded_mods`. O valor enviado é a
  **banda do tier** do roll (não cross-tier): `core::gamedata::tier_range_for_stat
  (game_db, game, stat_id, roll)` (feito por subagent; heurística = maior cluster
  por `mod_group`, exclui Unique/Jewel/Graft/Corrupted/Essence/…; via
  `mod_trade_hashes.hash` ↔ `mod_stat_lines.roll_min/max`). Min→`min=tier_lo`,
  Max→`max=tier_hi`. Fallback sem banda = roll cru. Resolvido no worker (abre game
  DB). `trade.rs`: `StatRangeInput{id,min,max}` + `search_item_price_with_ranges`.
  NOTA: a banda é a mesma nos 2 jogos; a inversão poe1 tier1=alto/poe2 tier1=baixo
  só afeta o NÚMERO do tier (não mostramos nº de tier, só a banda) → não precisa
  tratamento especial por agora.
- **Gem: checkboxes** Level / Quality / Corrupted (toggle_row, filtram a pesquisa;
  `gem_level_on`/`gem_quality_on`/`gem_corrupted_on`, defaults: level on, corrupted
  = item.corrupted). Search usa GemFilterInput conforme os toggles.
- **Item: toggle_row** "Pesquisar N sockets" / "N links" / "qualidade +Q%"
  (`sockets_on`/`links_on`/`quality_on`) no fim do card → SocketFilterInput.
- Qualquer mudança de filtro re-pesquisa se já tinha pesquisado (`research_if_searched`).

## FEITO 2026-11-22 (4ª fatia — bugs + refinos do feedback c/ screenshots)
- **BUG CRÍTICO 400 "Socket min must be an integer" CORRIGIDO** (bloqueava toda a
  pesquisa com sockets E o gem level): `RangeValue.min/max` serializava `1.0`
  (float), a trade API quer inteiro. Fix em `trade.rs`: `serialize_with = ser_num_opt`
  → número redondo vira i64 (1.0→1), decimais ficam (crit 0.68). Confirmado live
  (curl socket min:1 → 200). Afeta sockets/links/gem_level/quality/ilvl/stats.
- **Min/max com CAIXA DE VALOR**: cada stat filtrável = `[min] [valor] [max]`
  (`minmax_control`/`value_box`). Valor arranca no roll; clicar [min]/[max] troca
  a direção E põe o valor na banda do tier (fundo/topo). Estado por-mod
  `StatSel{bound,value}` + `tier_bands` (resolvido da game DB no LOAD, não no
  worker). **FALTA: edição por teclado da caixa** (gpui input = FocusHandle por
  linha, render fns são livres sem cx → trabalho isolado ~100 linhas; bom p/ agy).
- **Sockets/links com min/max na zona dos sockets** (`socket_filter_row`): checkbox
  + [min][nº][max], logo abaixo do desenho dos sockets. `sockets_sel`/`links_sel`
  = Option<(StatMode,u32)>.
- **Gem Corrupted SEMPRE visível** (antes só se item.corrupted): toggle
  "Corrupted"/"Não corrupted" conforme o item; default ligado (filtra pela
  corrupção do item). Gem level/quality já filtram (o 400 era o int bug).
- **Overlay empurrado p/ a ESQUERDA** (SHIFT_X 100→-140).

## FEITO 2026-11-22 (5ª fatia — refinos de layout)
- **"% increased Armour/Evasion/ES" saíram do bloco base** → vão p/ os mods (à
  esquerda). Base = só os TOTAIS calculados (property.* / Quality / dano-arma).
  `is_base_stat` já NÃO usa `is_local_defence` (apanhava os "increased").
- **"(augmented)" removido do texto** (parser: `line.replace(" (augmented)","")`;
  o match usa a linha crua, display fica limpo).
- **Sockets/links = `[x] Sockets  [min] [6] [max]`** (control sempre visível, label
  curto "Sockets"/"Links"; antes "Pesquisar N sockets").
- **Overlay SHIFT_X -140 → -70** (−140 foi longe demais p/ a esquerda).

## FEITO 2026-11-22 (6ª fatia — layout + agrupamento)
- **Mods multi-linha do mesmo affix = UM checkbox**: parser agora põe `group:
  Option<usize>` em cada ModLine (cabeçalho `{ … Modifier … }` começa grupo;
  linhas seguintes partilham). UI: `mod_group_block` (um checkbox p/ o grupo via
  `toggle_group`, cada linha com texto + min/max). Grupos de 1 = `mod_row` normal.
- **"% increased Armour…" já estavam a sair** (5ª fatia); agora também agrupam.
- **Qualidade filtrável no bloco base** (`quality_filter_row`, checkbox centrado
  "Quality: +20%"); REMOVIDO o "Pesquisar qualidade" do fundo. Ligada à pesquisa
  via misc_filters.quality (reusa GemFilterInput no item; confirmado 200 live).
- **Trade POR BAIXO do card** (não lado-a-lado): render vertical nos 2 sites +
  `trade_search_button` partilhado. Card **alargado** CARD_W 380→460. Overlay
  window 700×620 → (CARD_W+40)×820.
- **Word-wrap** nos mods (texto flex_1, controlo flex_shrink_0, row w_full) →
  uniques com texto grande já não saem do card.
- **Requirements + círculos de sockets CENTRADOS** (wrap em justify_center); os
  filtros sockets/links ficam à largura toda.
- **Sockets = `[x] Sockets  [min] [6] [max]`** (control sempre visível).
- **Overlay SHIFT_X -70 → -50** (+20 à direita).

## FEITO 2026-11-22 (7ª fatia — alinhamento + DPS + fluff)
- **Control [min][nº][max] é o ÚLTIMO elemento à direita em TODAS as linhas**
  (delta passou p/ antes). Nas base stats (texto centrado) o control fica
  ABSOLUTO à direita (`.absolute().right(px(8))`) → alinhados com os dos mods.
- **Linhas de ajuda "(...)" removidas** no parser (ex. texto do leech, só aparece
  com Alt no jogo) — `line.starts_with('(')`.
- **DPS desduplicado**: sem dano elemental mostra só "DPS" (== pDPS antes);
  com phys+elem mostra DPS(total)+pDPS+eDPS. (pDPS=phys×aps, eDPS=elem×aps.)

## FEITO 2026-11-22 (8ª fatia — weapon filters + matchers PoE1)
- **WEAPON FILTERS** (igual ao painel do jogo): bloco pesquisável DPS / Physical
  DPS / Elemental DPS / Attacks per Second / Critical Chance, cada `[x] Label
  [min][valor][max]`. `trade.rs`: `WeaponFilterFields`+`WeaponFilterInput`
  (damage/aps/crit/pdps/edps/dps) em `weapon_filters`; confirmado live 200. UI:
  `weapon_filter_row` + estado `weapon_filters: HashMap<&str,(StatMode,f64)>` +
  toggle_weapon/set_weapon_mode; wired no search. Crit/APS saíram do display cru.
- **MATCHERS PoE1** (resolve "sem checkbox" dos mods PoE1): asset
  `stat_matchers_poe1_en.json` (8706 entradas, gerado da `/api/trade/data/stats`
  PoE1 por subagent). `match_mod_line(line, game)` + `parse_item_text(text, game)`
  game-aware. **BUG do subagent corrigido por mim**: asset guardava padrões com
  `+#` mas o `normalize` consome o sinal → troquei `+#`/`-#` → `#` (1005 padrões).
  Agora leech/global-crit/level-gems PoE1 batem (verificado parse_dbg). Callers do
  `game` cablados (app-gpui set_item_from_text=auth::game(), src-tauri, examples).

## FALTA
- **Delta/impacto da build p/ ARMAS mal contado**: mostra tudo positivo; os stats
  GLOBAIS (DoT, etc) da arma equipada deviam ser sempre contados (pedido do user).
  É do `item_delta_from_parsed` (recalc) — tarefa de calc.
- **Edição por teclado da caixa de valor** min/max (agent `ui`-crate a decorrer).
- Checkbox "imbued"; flavour text de uniques ainda aparece como mod.
  (pode ser misc_filter próprio ou stat.*). Hoje só mando corrupted (sim/não).
  Testar com curl contra a liga real (ver secção de teste em baixo).
- Validar live (gem Barrage + viscera) com o user; afinar o design do card.
- `looks_like_gem_description` é heurística (1 linha ≥8 palavras) — support gems
  sem descrição podem pôr a 1ª linha de stat como descrição; rever com clipboards
  reais de support gems.

---
(Histórico do plano original abaixo.)

## Contexto rápido
Price-check nativo GPUI (`app-gpui/src/main.rs`) + core (`core/src/price_check/`).
Card do item = `item_hover_card`. Já se faz: delta local inline, trade lado-a-lado,
hover→item do seller, checkboxes de mod, card estilo tooltip do jogo. Falta o
tratamento ESPECÍFICO de gems (e a pesquisa de items tipo viscera).

## JÁ FEITO (parse)
`core/src/price_check/parser.rs` — `ParsedItem` tem, para gems (`parser::is_gem(class)`):
- `gem_tags: Vec<String>` (ex. `["Attack","Projectile","Bow"]`)
- `gem_level: Option<u32>` (linha "Level: N" FORA de requirements)
- `quality: Option<f64>` (já existia; bug "+11% (augmented)" corrigido)
- `corrupted: bool`, `imbued: bool` (linhas "Corrupted"/"Imbued")
Confirmado com a Barrage real: tags/level/quality/corrupted/imbued todos certos.
Viscera já é CAPTURADA (watcher dispara com "Item Class:", Rarity opcional no parser).

## BUG ATUAL (a razão de "não está na cor da gem")
No `item_hover_card` (app-gpui/src/main.rs) a cor do header vem de
`th.rarity(&item.rarity)`. Para uma gem `item.rarity == "Gem"`, e
`Theme::rarity` (gpui-spike/ui/src/theme.rs) só trata unique/rare/magic → cai em
`c_normal` (cinza). **Fix:** quando `parser::is_gem(&item.item_class)` (ou
`rarity=="Gem"`), usar `th.c_gem` (#1ba29b) para nome + moldura, em vez de
`th.rarity`. Idealmente um ramo de render próprio para gems (ver abaixo).

## POR FAZER

### 1. Render do card de gem (estilo hover de gem do Tauri)
Referência: `src/css/poe-item.css` (`.poe-tooltip.gem`, `.poe-gem`, `.calc-gemtip`)
e `src/js/poe-item.js`. O card de gem mostra, por ordem:
- **Nome** na cor da gem (`c_gem`), moldura `c_gem`.
- **Tags** (`gem_tags`) numa linha, cor `c_gem` (ex. "Attack, Projectile, Bow").
- **Nível / Qualidade** (gem_level, quality) — propriedades.
- **Descrição** (a frase longa) em itálico cinza (`.poe-descr`).
- **Stat lines** da gem ("Fires 6 Projectiles", "Golems grant 15%...") — azul,
  **SEM checkbox** (user: nas gems não se filtram linhas individuais).
- **Corrupted** (vermelho `#d20000`) e **Imbued** se presentes.
Implementar um `gem_hover_card(th, item, ...)` separado e, em `item_hover_card`
(ou `item_hover_body`), desviar para ele quando `is_gem`.

### 2. Pesquisa de gem (trade API)
User: só se pesquisa **nível + qualidade + corrupted (sim/não)** — sempre, não por
checkbox por linha — e **"imbued"** que SIM tem checkbox (muda muito o preço).
Na trade API (poe1 `/api/trade/search/<league>`) isto vai em `query.filters.misc_filters`:
```json
"misc_filters": { "filters": {
  "gem_level": { "min": N },
  "quality":   { "min": Q },
  "corrupted": { "option": "true" | "false" }
}}
```
("imbued": confirmar o nome do filtro na API — pode ser um stat `stat.*` ou um
misc_filter próprio; testar com curl contra a liga real, ver exemplo abaixo.)
`core/src/price_check/trade.rs`: adicionar `MiscFilters`/`MiscFilterFields` ao
`QueryFilters` (análogo a EquipmentFilters) + um input de gem. A UI (app-gpui)
manda gem_level/quality/corrupted da ParsedItem + a checkbox "imbued".
NOTA: para gems NÃO mandar `type` = base nem os stat-filters dos mods (o fallback
"sem stats" já existe, mas o certo é mandar misc_filters em vez de stats).

### 3. Viscera (e items cujo base não é `type` válido)
"Unknown item base type" no search → a base da viscera ("Lower Limb") não é um
`type` aceite. Opções: (a) pesquisar por NOME (`query.name`) quando o `type`
falha; (b) tabela de mapeamento base→type. A viscera não tem Rarity e a base vem
na 2ª secção (hoje `base_type=None`, "Lower Limb" cai em `mods`). Para pesquisar,
provavelmente `name="Lesser Pocked Leg"` ou o `type` correto da liga.
Testar com curl o que o site usa para estes items.

## Formato do clipboard (exemplos reais do user, 2026-11-21)
GEM (corrupted+imbued+quality):
```
Item Class: Skill Gems
Rarity: Gem
Barrage
--------
Attack, Projectile, Bow
Level: 1
Cost: 5 Mana
Attack Speed: 115% of base
Quality: +11% (augmented)
--------
Requirements:
Level: 12
Dex: 33
--------
After a short preparation time, you fire individual projectiles...
--------
Fires 6 Projectiles
Fires Projectiles sequentially
--------
Experience: 1/15,249
--------
Supported by Level 1 Taxation
--------
Place into an item socket...
--------
Corrupted
--------
Imbued
--------
Note: ~b/o 1 chaos
```
VISCERA (sem Rarity):
```
Item Class: Viscera
Lesser Pocked Leg
--------
Lower Limb
--------
Item Level: 34
--------
{ Implicit Modifier }
23(20-30)% increased Armour from Equipped Helmet and Gloves
--------
Take this to the Wickerman in a town or hideout to attach it.
```

## Teste rápido do search (curl, liga "Covens", poe1)
```sh
curl -s -X POST "https://www.pathofexile.com/api/trade/search/Covens" \
  -H "User-Agent: ExilePanel/0.1 (contact: ...)" -H "Content-Type: application/json" \
  --data '{"query":{"status":{"option":"any"},"stats":[{"type":"and","filters":[]}],"type":"Barrage","filters":{"misc_filters":{"filters":{"gem_level":{"min":1},"corrupted":{"option":"true"}}}}},"sort":{"price":"asc"}}'
```
(trocar p/ o nome/base da gem e inspecionar o id/result; depois fetch como o resto.)
