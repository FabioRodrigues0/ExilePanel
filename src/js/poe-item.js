import { t } from "./i18n.js";
// Render de items da API oficial da GGG com o aspeto do jogo (tooltip tipo
// PoE: cabeçalho da cor da raridade, secções separadas, cores dos mods do
// jogo, sockets com links). Estilos em css/poe-item.css. Partilhado — a tab
// Personagens usa-o; Stashes pode passar a usar.
//
// Notas do formato real (confirmado contra uma personagem PoE1 importada):
//   - `frameTypeId` vem capitalizado ("Gem", "Unique", ...); `frameType` é o
//     número antigo (deprecated, PoE1) — aceitamos os dois.
//   - Mods vêm como objeto `{description}` (ou string, noutras respostas).
//   - Properties com `{0}` no nome são templates (`displayMode 3`); valor
//     `[texto, 1]` = valor aumentado (azul no jogo).
//   - Sockets PoE1: `sColour` R/G/B/W/A/DV + `group` (links); PoE2: `type`.

const RARITY_BY_FRAME = { 0: "normal", 1: "magic", 2: "rare", 3: "unique", 4: "gem", 5: "currency", 6: "divination", 9: "unique" };

export function rarityOf(it) {
  const id = String(it.frameTypeId ?? "").toLowerCase();
  if (id === "relic" || id === "foil") return "unique";
  return id || RARITY_BY_FRAME[it.frameType] || "normal";
}

export function esc(s) {
  return String(s ?? "").replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c]);
}

export function modText(m) {
  return typeof m === "string" ? m : m?.description ?? m?.text ?? "";
}

// Valor de uma property de gem/item ("Level" -> "20").
export function propValue(it, name) {
  const p = (it.properties ?? []).find((p) => p.name === name || p.name === `[${name}]`);
  return p?.values?.[0]?.[0] ?? null;
}

// `[Socketed|Socketed]` / `[Crab Totem]` -> texto visível (formato de
// marcação da GGG: `[id|texto]` ou `[texto]`).
function gggText(s) {
  return esc(String(s ?? "").replace(/\[([^\]|]+)\|([^\]]+)\]/g, "$2").replace(/\[([^\]]+)\]/g, "$1")).replace(/\n/g, "<br>");
}

function valueHtml([text, kind]) {
  const cls = kind === 1 ? "augmented" : kind === 4 ? "fire" : kind === 5 ? "cold" : kind === 6 ? "lightning" : kind === 7 ? "chaos" : "value";
  return `<span class="${cls}">${gggText(text)}</span>`;
}

function propertyHtml(p) {
  const values = p.values ?? [];
  if (p.displayMode === 3) {
    // Template: "{0} de {1}" com os valores por ordem.
    return `<div class="poe-prop">${gggText(p.name).replace(/\{(\d+)\}/g, (_, n) => (values[n] ? valueHtml(values[n]) : ""))}</div>`;
  }
  if (!values.length) return `<div class="poe-prop">${gggText(p.name)}</div>`;
  return `<div class="poe-prop">${gggText(p.name)}: ${values.map(valueHtml).join(", ")}</div>`;
}

function requirementsHtml(reqs) {
  if (!reqs?.length) return "";
  const parts = reqs.map((r) => {
    const v = valueHtml(r.values?.[0] ?? ["?", 0]);
    return r.name === "Level" ? `Level ${v}` : `${v} ${gggText(r.name)}`;
  });
  return `<div class="poe-prop">Requires ${parts.join(", ")}</div>`;
}

const SOCKET_COLORS = { R: "red", G: "green", B: "blue", W: "white", A: "abyss", DV: "delve" };

// Sockets em fila com os links (mesmo `group` seguido = ligados).
export function socketsHtml(it) {
  const sockets = it.sockets ?? [];
  if (!sockets.length) return "";
  return `<div class="poe-sockets">${sockets
    .map((s, i) => {
      const colour = SOCKET_COLORS[s.sColour] ?? String(s.type ?? "white").toLowerCase();
      const linked = i > 0 && sockets[i - 1].group === s.group;
      return `${linked ? `<span class="poe-link"></span>` : i > 0 ? `<span class="poe-gap"></span>` : ""}<span class="poe-socket ${esc(colour)}"></span>`;
    })
    .join("")}</div>`;
}

// Linha de stat de gem -> classe de cor por tipo de dano (só cosmético; as
// linhas sem tipo ficam azuis). Pedido do user 2026-10-31.
export function dmgClassOf(text) {
  const s = String(text).toLowerCase();
  if (/chaos|poison/.test(s)) return "dmg-chaos";
  if (/fire|ignite|burn/.test(s)) return "dmg-fire";
  if (/cold|freeze|chill/.test(s)) return "dmg-cold";
  if (/lightning|shock/.test(s)) return "dmg-lightning";
  if (/physical|bleed/.test(s)) return "dmg-phys";
  return "";
}

const MOD_SECTIONS = [
  // [campo, classe css, secção própria?]
  ["enchantMods", "enchant", true],
  ["scourgeMods", "scourge", true],
  ["implicitMods", "implicit", true],
  ["runeMods", "enchant", false],
  ["fracturedMods", "fractured", false],
  ["explicitMods", "explicit", false],
  ["craftedMods", "crafted", false],
  ["desecratedMods", "desecrated", false],
  ["veiledMods", "veiled", false],
  ["utilityMods", "explicit", false],
];

// Tooltip completa estilo jogo.
// Contribuição por fonte (item 4): render partilhado do bloco verde/vermelho
// no fim do tooltip (items, nós da tree, …). `deltas` = StatDelta[] do backend
// `source_contribution`; `null`/`"pending"` = ainda a calcular.
export const CONTRIB_LABEL = {
  CombinedDPS: "DPS", EffectiveDPS: "DPS", DPS: "DPS", AverageDamage: "Average damage", TotalDot: "DoT",
  Life: "Life", EnergyShield: "Energy Shield", Mana: "Mana", Spirit: "Spirit", Ward: "Ward",
  Armour: "Armour", Evasion: "Evasion", Block: "Block",
  Str: "Strength", Dex: "Dexterity", Int: "Intelligence", Accuracy: "Accuracy",
  FireResistTotal: "Fire res.", ColdResistTotal: "Cold res.", LightningResistTotal: "Lightning res.", ChaosResistTotal: "Chaos res.",
  LifeRegen: "Life regen", ManaRegen: "Mana regen",
  DeflectionRating: "Deflection", MovementSpeedInc: "Movement speed", SpellDamageInc: "Spell damage",
  CastSpeedInc: "Cast speed", StunThreshold: "Stun threshold", AilmentThreshold: "Ailment threshold",
  MaximumRage: "Max. rage", ThornsMax: "Thorns",
};
// Mostra TODOS os stats que mudam (pedido do user 2026-11-07), ordenados pelo
// backend (maiores primeiro). `d.base` 0 → mostra o delta absoluto (não %).
/** Nome legível (traduzido) de um stat da contribuição. */
export function statLabel(stat) {
  return t(CONTRIB_LABEL[stat] || stat);
}

export function contributionHtml(deltas, header = t("If you remove this source you lose:")) {
  if (deltas == null || deltas === "pending") return `<div class="poe-sep"></div><div class="contrib-head">${t("Contribution… ⏳")}</div>`;
  if (!deltas.length) return `<div class="poe-sep"></div><div class="contrib-none">${t("no measurable effect")}</div>`;
  // Valor exato + percentagem (pedido do user 2026-11-08). `base` 0 → só valor.
  const num = (v) => (Math.abs(v) >= 100 ? Math.round(v) : Math.round(v * 10) / 10).toLocaleString("pt-PT");
  const val = (d) => {
    const abs = `${d.delta >= 0 ? "+" : ""}${num(d.delta)}`;
    return Math.abs(d.base) > 1e-9 ? `${abs} <span class="contrib-pct">(${d.pct >= 0 ? "+" : ""}${d.pct.toFixed(1)}%)</span>` : abs;
  };
  const rows = deltas
    .map((d) => `<div class="contrib-row ${d.delta >= 0 ? "pos" : "neg"}"><span>${esc(statLabel(d.stat))}</span><span>${val(d)}</span></div>`)
    .join("");
  return `<div class="poe-sep"></div><div class="contrib-head">${esc(header)}</div><div class="contrib-list">${rows}</div>`;
}

// Posiciona um tooltip junto ao rato SEMPRE dentro do ecrã: à direita/abaixo
// do cursor, vira para a esquerda/cima quando não cabe, e nunca passa das
// margens (antes só se limitava o fundo → um tooltip alto ficava com o topo
// fora do ecrã). Se mesmo assim for mais alto que a janela, encolhe a lista de
// comparação (`.contrib-list`, a parte variável) até caber. `x`/`y` são coords
// do viewport (clientX/Y); para tooltips `position:absolute` dentro de um
// contentor, passa `origin` = getBoundingClientRect() desse contentor.
export function placeTip(tip, x, y, origin = null) {
  const M = 8;
  const vw = window.innerWidth, vh = window.innerHeight;
  // Pode haver várias listas (nó + caminho): o excesso reparte-se por elas
  // na proporção da altura de cada uma.
  const lists = [...tip.querySelectorAll(".contrib-list")];
  for (const l of lists) {
    l.style.maxHeight = "";
    l.classList.remove("clipped");
  }
  let h = tip.offsetHeight;
  if (lists.length && h > vh - 2 * M) {
    const over = h - (vh - 2 * M);
    const total = lists.reduce((a, l) => a + l.offsetHeight, 0) || 1;
    for (const l of lists) {
      const lh = l.offsetHeight;
      l.style.maxHeight = `${Math.max(40, lh - (over * lh) / total)}px`;
      l.classList.add("clipped");
    }
    h = tip.offsetHeight;
  }
  const w = tip.offsetWidth;
  let left = x + 16;
  if (left + w > vw - M) left = x - w - 16;
  left = Math.max(M, Math.min(left, vw - w - M));
  let top = y + 12;
  if (top + h > vh - M) top = vh - h - M;
  top = Math.max(M, top);
  tip.style.left = `${left - (origin?.left ?? 0)}px`;
  tip.style.top = `${top - (origin?.top ?? 0)}px`;
}

// `extra` (opcional): `{ props, lines }` da gem vindos do backend
// `get_gem_lines` — a gem crua do PoE2 não traz os números (Custo/Cooldown/
// Tempo/Crítico = `props`) nem as linhas da skill (`lines`, azuis). `props`
// como propriedades; `lines` como mods explícitos coloridos por tipo de dano.
export function itemTooltipHtml(it, extra) {
  const rarity = rarityOf(it);
  const doubleHeader = !!it.name && (rarity === "rare" || rarity === "unique");
  const sections = [];

  const props = (it.properties ?? []).map(propertyHtml).join("");
  if (props) sections.push(props);
  const reqs = requirementsHtml(it.requirements);
  if (reqs || it.ilvl) sections.push(`${it.ilvl ? `<div class="poe-prop">Item Level: <span class="value">${it.ilvl}</span></div>` : ""}${reqs}`);

  let explicitBlock = "";
  for (const [field, cls, own] of MOD_SECTIONS) {
    const lines = (it[field] ?? [])
      .map((m) => {
        const t = modText(m);
        // Só nas gems: colore a linha pelo tipo de dano (cosmético).
        const dcls = rarity === "gem" ? dmgClassOf(t) : "";
        return `<div class="poe-mod ${cls} ${dcls}">${gggText(t)}</div>`;
      })
      .join("");
    if (!lines) continue;
    if (own) sections.push(lines);
    else explicitBlock += lines;
  }
  if (extra?.props?.length) {
    sections.push(extra.props.map(([k, v]) => `<div class="poe-prop">${esc(k)}: <span class="value">${esc(v)}</span></div>`).join(""));
  }
  if (explicitBlock) sections.push(explicitBlock);
  if (extra?.lines?.length) {
    sections.push(extra.lines.map((t) => `<div class="poe-mod explicit ${dmgClassOf(t)}">${gggText(t)}</div>`).join(""));
  }
  if (it.additionalProperties?.length) sections.push(it.additionalProperties.map(propertyHtml).join(""));
  if (it.flavourText?.length) sections.push(`<div class="poe-flavour">${(Array.isArray(it.flavourText) ? it.flavourText : [it.flavourText]).map(gggText).join("<br>")}</div>`);
  if (it.descrText) sections.push(`<div class="poe-descr">${gggText(it.descrText)}</div>`);
  const flags = [!it.identified && it.identified !== undefined && "Unidentified", it.mirrored && "Mirrored", it.split && "Split", it.corrupted && "Corrupted"].filter(Boolean);
  if (flags.length) sections.push(flags.map((f) => `<div class="poe-corrupted">${f}</div>`).join(""));

  return `
    <div class="poe-tooltip ${rarity}">
      <div class="poe-header ${doubleHeader ? "double" : ""}">
        ${doubleHeader ? `<div>${esc(it.name)}</div><div>${esc(it.typeLine)}</div>` : `<div>${esc(it.name ? `${it.name} ${it.typeLine}` : it.typeLine || it.baseType)}</div>`}
      </div>
      <div class="poe-body">${sections.join(`<div class="poe-sep"></div>`)}${extra?.tail ?? ""}</div>
      ${socketsHtml(it) ? `<div class="poe-sockets-row">${socketsHtml(it)}</div>` : ""}
    </div>`;
}
