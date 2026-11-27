# Task: Stage B — Weapon DPS no delta do price-check

**Para:** codex / agy (agente externo)
**Owner dos ficheiros:** só `core/` (`parser.rs` + `gamedata.rs`). **NÃO tocar** `app-gpui/`
nem `src-tauri/` — essas estão a ser editadas noutra sessão em paralelo.

## Contexto
ExilePanel. Delta do price-check compara um item copiado do jogo vs o equipado da
personagem. Já está feito para **defesa local** (armour/evasion/ES): compara os
**totais locais** do item, não recalcula a build. Ver
`core/src/gamedata.rs::equipped_compare` (struct `EquippedCompare`, mapa
`stat_id -> (value, text)`; propriedades viram `property.ar/ev/es`).

Falta o equivalente para **armas**: comparar **DPS físico (pDPS)** e **DPS elemental
(eDPS)**, como o PoB. Hoje as linhas de propriedade de arma do clipboard
("Physical Damage: 39-72", "Elemental Damage: 17-26 (fire), 7-13 (cold)",
"Attacks per Second: 1.10", "Critical Hit Chance: 5.00%", "Quality: +20%") caem em
`ParsedItem.mods` como linhas sem `stat_id` → não comparam.

## O que fazer

### 1. `core/src/price_check/parser.rs` — extrair stats de arma
Adicionar campos a `ParsedItem` (todos `#[serde(default)]`, manter compat):
- `physical_damage: Option<(f64, f64)>` — min,max de "Physical Damage: X-Y".
- `elemental_damage: Vec<(f64, f64)>` — cada par de "Elemental Damage: a-b (fire), c-d (cold), ...".
- `attacks_per_second: Option<f64>` — de "Attacks per Second: N".
- `crit_chance: Option<f64>` — de "Critical Hit Chance: N%" (ou "Critical Strike Chance").
- `quality: Option<f64>` — de "Quality: +N%".

Parsear essas linhas no loop de secções de `parse_item_text` (onde hoje caem em `mods`).
Continuar a pô-las em `mods` TAMBÉM não é obrigatório — mas se saírem de `mods`, a UI
deixa de as mostrar; **mantém-nas em `mods`** (a UI do card mostra o texto cru) E preenche
os campos estruturados. Os valores mostrados no clipboard já incluem quality + mods locais
(é o dano final da arma).

Testes: um item de arma real (há exemplos em `#[cfg(test)] mod tests` no fim do ficheiro,
ex. `parses_real_item_captured_from_game_2026_09_07` com "Physical Damage: 39-72").
Afirmar que os campos saem certos.

### 2. `core/src/gamedata.rs::equipped_compare` — DPS no mapa de comparação
pDPS = média(physical) × attacks_per_second. eDPS = média(soma de todos os elementais) × aps.
- Para o **item novo**: calcular dos campos novos do `ParsedItem`.
- Para o **equipado**: ler das `properties` do JSON GGG (nomes "Physical Damage",
  "Elemental Damage", "Attacks per Second"; valores em `values[0][0]` como "39-72" ou
  "17-26 (fire)"; a cor/elemento vem num int em `values[0][1]` mas podes ignorar e somar
  todos os elementais). Já há helper `prop_value` para número único — vais precisar de um
  que parseie ranges "X-Y".
- Adicionar ao `EquippedCompare.stats` (e o item novo expõe o mesmo via a UI) os pseudo-stats:
  `property.pdps`, `property.edps` (e opcional `property.dps` = pDPS+eDPS), com `value` = o DPS
  e `text` = ex. "pDPS: 123.4". Assim o delta sai como os de armour/evasion (novo − equipado).

**Nota:** a UI (app-gpui, outra sessão) é que mostra o inline; tu só tens de pôr os
`property.pdps/edps` no mapa e garantir que o item novo também os produz (ver como
`equipped_compare` faz para o equipado — o lado do item novo lê de `ParsedItem.mods`
no app-gpui, por isso convém expor um helper público `fn weapon_dps(parsed: &ParsedItem)
-> Option<(f64 pdps, f64 edps)>` em `gamedata.rs` ou `parser.rs` que o app-gpui pode chamar).

### 3. Quality (nice-to-have, não bloqueia)
Idealmente normalizar os dois ao MESMO quality (PoB põe ambos a 20%). Os valores mostrados
já incluem o quality de cada um, por isso uma arma com 0% parece pior. Se der, calcular o
dano físico a quality 20% para ambos (quality só afeta o físico). Se for complexo, deixa
os valores mostrados como estão e **adiciona um `text` a dizer o quality de cada lado** —
a normalização fina fica para depois.

## Build / check (DENTRO do container distrobox — o rust do host está errado)
```sh
distrobox enter exilepanel-dev -- bash -lc 'cd /var/home/fabio/Documents/ExilePanel/ExilePanel/core && cargo test 2>&1 | tail -30'
```
Tem de passar (warnings OK). `core/examples/delta_test.rs` já corre `equipped_compare` para um
item de boots — podes adicionar um exemplo/caso de arma para validar o pDPS/eDPS.

## Entregar
Relatar: campos adicionados, como calculas pDPS/eDPS dos dois lados, o helper público exposto
para o app-gpui, e o comando de build + resultado. Edits mínimos, só em `core/`.
