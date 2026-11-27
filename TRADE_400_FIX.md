# Fix: Trade search 400 "Invalid query" (botas rare)

## (a) O campo exato que causava o 400 e porquê

NÃO era um campo do corpo da query — o corpo estava bem formado. A causa é um
**desacerto jogo ↔ liga** vindo das Settings:

- `~/.config/com.exilepanel.app/settings.json` tinha `game: "poe2"` e
  `league: "Covens"`.
- `"Covens"` é uma liga **PoE1**; não existe em PoE2 (ligas PoE2 atuais:
  `Forbidden Rites`, `Runes of Aldur`, `Standard`, `Hardcore`).
- Com `game="poe2"`, o código faz `POST .../api/trade2/search/poe2/Covens`
  (endpoint do PoE2) com uma liga que só existe no PoE1.

A trade API, nesse caso, responde com um 400 **opaco**:
`{"error":{"code":2,"message":"Invalid query"}}` — sem dizer que o problema é a
liga. Por isso tanto a query com stats como o "retry sem stats" davam 400: o
corpo nunca foi o problema, foi sempre o endpoint/liga.

Bisseção (contra a API real, mesmo corpo):

| Caso | Resultado |
|------|-----------|
| Endpoint **poe1** + liga `Covens` + `armour_filters` (ar/ev) | **200** com resultados |
| Endpoint **poe2** + liga `Covens` (PoE1) | **400 `Invalid query`** (o bug) |
| Endpoint **poe2** + liga `Forbidden Rites` (válida) | **200** |
| Grupo de filtro vazio `"filters":{}` | 200 (não é causa) |
| Grupo desconhecido (`armour_filters` em poe2) | 400, mas mensagem **diferente**: `Unknown filter group: armour_filters` |
| poe1 `type_filters.ilvl` (onde o código mete o ilvl) | 200 (tolerado, não é bug) |

Ou seja: o `code:2 / "Invalid query"` **genérico** (sem "Unknown filter group")
é especificamente o sintoma de liga que não pertence ao jogo do endpoint.

## (b) curl mínimo que reproduz + o que passou a dar 200

Reproduz o 400 (corpo mínimo, sem stats):

```bash
curl -s -w "\nHTTP %{http_code}\n" \
  -H 'User-Agent: ExilePanel/0.1 (contact: app)' \
  -H 'Content-Type: application/json' -X POST \
  --data '{"query":{"status":{"option":"securable"},"stats":[{"type":"and","filters":[]}],"type":"Serpentscale Boots","filters":{"equipment_filters":{"filters":{"ar":{"min":139},"ev":{"min":139}}}}},"sort":{"price":"asc"}}' \
  'https://www.pathofexile.com/api/trade2/search/poe2/Covens'
# -> {"error":{"code":2,"message":"Invalid query"}}  HTTP 400
```

Passa a 200 usando o endpoint/grupo do PoE1 (o jogo certo da liga `Covens`):

```bash
curl -s -w "\nHTTP %{http_code}\n" \
  -H 'User-Agent: ExilePanel/0.1 (contact: app)' \
  -H 'Content-Type: application/json' -X POST \
  --data '{"query":{"status":{"option":"securable"},"stats":[{"type":"and","filters":[]}],"type":"Serpentscale Boots","filters":{"armour_filters":{"filters":{"ar":{"min":139},"ev":{"min":139}}}}},"sort":{"price":"asc"}}' \
  'https://www.pathofexile.com/api/trade/search/Covens'
# -> {"id":"...","complexity":9,"result":[... 1417 ids ...]}  HTTP 200
```

(O mesmo corpo poe2 numa liga PoE2 válida — ex. `Forbidden%20Rites` — também dá
200, confirmando que o corpo nunca foi o problema.)

## (c) O que mudou em `core/src/price_check/trade.rs`

1. **Auto-correção jogo ↔ liga.** A `search()` passou a envolver a lógica antiga
   (renomeada `search_with_stat_fallback`). Quando a 1ª tentativa falha com o 400
   opaco `"Invalid query"` (e **só** esse — `is_invalid_query_error` exclui o
   `Unknown filter group`), chama `detect_game_for_league()`, que consulta as
   listas de ligas dos dois jogos (`list_leagues`) e descobre a que jogo a liga
   pertence; se for diferente do das Settings, **repete a pesquisa no endpoint
   certo** (que também troca `equipment_filters`↔`armour_filters` conforme o
   jogo). Se não conseguir resolver, devolve o erro original. As chamadas extra
   só acontecem no caminho de erro, não no caso normal.

2. **`build_search_body()` extraída** de `search_once` (função pura, sem rede)
   para o corpo da query ser testável. `search_once` agora só a invoca e faz o
   HTTP.

3. **Testes** (novo `mod tests`):
   - `poe1_boots_query_is_well_formed`: serializa a query das botas em poe1 e
     garante `armour_filters` (e NÃO `equipment_filters`), `ar`/`ev` com `min`,
     `type` certo, stats com `min` inteiro (sem `86.0`), sem grupos vazios
     `"filters":{}` e sem `null`.
   - `poe2_boots_uses_equipment_filters`: o mesmo item em poe2 usa
     `equipment_filters`.
   - `no_filters_means_no_filters_object`: sem filtros não há objeto `filters`.
   - `invalid_query_detector_is_precise`: o detetor dispara no `Invalid query`
     mas não no `Unknown filter group`.
   - `live_game_league_mismatch_is_auto_corrected` (`#[ignore]`, só com
     `EXILEPANEL_TRADE_LIVE=1`): reproduz game="poe2"+league="Covens" e confirma
     que a `search()` auto-corrige e devolve `Ok`. **Passou live.**

4. `core/Cargo.toml`: adicionado `tokio` em `[dev-dependencies]` (só p/ o teste
   live async).

`cargo test` verde: 65 passed, 5 ignored. Teste live passou com
`EXILEPANEL_TRADE_LIVE=1`.

## Nota (fora do âmbito deste bug)

Em PoE2 os grupos `weapon_filters` e `socket_filters` **não existem** (armas e
defesas vivem em `equipment_filters`; sockets de gem em `misc_filters.gem_sockets`).
O código ainda emite `weapon_filters`/`socket_filters` para poe2 — não afeta estas
botas PoE1, mas dará `Unknown filter group` ao pesquisar armas/sockets em PoE2.
Fica assinalado para corrigir à parte.
