// Tab Personagens (2026-10-18, ver SPEC.md) — importa personagens pela
// character API oficial (OAuth, account/character.rs) e mostra o que a
// personagem tem: equipamento, skills + supports, passive tree. O snapshot
// fica guardado na BD local (tabela `characters`) — o Calculator calcula os
// stats a partir dele depois; esta tab só mostra, não calcula.
//
// Shapes diferentes por jogo (doc oficial da GGG):
//   - PoE2: skills em `character.skills` (cada uma com `socketedItems` = supports),
//     passives com `specialisations` (weapon sets) e `quest_stats`.
//   - PoE1: gems dentro de `socketedItems` dos items equipados, agrupadas
//     pelo `group` do socket (links); passives com `hashes_ex` (cluster
//     jewels), `mastery_effects`, bandit/pantheon.
// Mods podem vir como string ou como objeto `{description}` — `modText` trata dos dois.
import { logError } from "../../log.js";
import { t } from "../../i18n.js";
import { contributionHtml, esc, itemTooltipHtml, placeTip, propValue, rarityOf, socketsHtml } from "../../poe-item.js";
import { mountPassiveTree } from "../../passive-tree-view.js";
import { classArtUrl as buildClassArtUrl, classIcon, spriteBase } from "../../class-icon.js";
import { renderItemsPanel } from "../items/ui.js";
import { renderGemsPanel } from "../gems/ui.js";
import { renderOverviewPanel } from "../overview/ui.js";

// Árvore por jogo/variante — o pacote não muda durante a sessão.
const treeCache = new Map();

const invoke = (...a) => window.__TAURI__.core.invoke(...a);
const btnStyle =
  "padding:6px 14px; background:var(--surface-hover); border:1px solid var(--border); color:var(--text); border-radius:6px; cursor:pointer;";

// Ícone de classe (arte real + fallback de letra) vem de ../../class-icon.js.

const SLOT_LABELS = {
  Weapon: "Weapon", Offhand: "Offhand", Weapon2: "Weapon (swap)", Offhand2: "Offhand (swap)",
  Helm: "Helmet", BodyArmour: "Body armour", Gloves: "Gloves", Boots: "Boots", Amulet: "Amulet",
  Ring: "Left ring", Ring2: "Right ring", Ring3: "Ring 3", Belt: "Belt", Flask: "Flask", Charm: "Charm",
  Trinket: "Trinket", BrequelGrafts: "Graft", PassiveJewels: "Jewel",
};
const SLOT_ORDER = Object.keys(SLOT_LABELS);

// Posição no inventário (grelha de 8 colunas), copiada do layout do jogo:
// arma à esquerda, mão secundária à direita, capacete/armadura ao centro,
// anéis dos lados da armadura, luvas/cinto/botas em baixo, flasks por baixo.
// [coluna, linha, largura, altura] em células.
const DOLL = {
  Weapon: [1, 1, 2, 4], Offhand: [7, 1, 2, 4], Helm: [4, 1, 2, 2], Amulet: [6, 2, 1, 1],
  BodyArmour: [4, 3, 2, 3], Ring: [3, 4, 1, 1], Ring2: [6, 4, 1, 1], Ring3: [3, 3, 1, 1],
  Gloves: [2, 6, 2, 2], Belt: [4, 6, 2, 1], Boots: [6, 6, 2, 2],
};
const FLASK_ROW = 8;

// Registo dos items desenhados (índice -> item) pra hover/clique abrirem a
// tooltip sem reserializar JSON no HTML. Recriado a cada render.
let itemRegistry = [];
function reg(it) {
  itemRegistry.push(it);
  return itemRegistry.length - 1;
}

function slotLabel(it) {
  const base = t(SLOT_LABELS[it.inventoryId] ?? it.inventoryId ?? "?");
  return it.inventoryId === "Flask" || it.inventoryId === "Charm" ? `${base} ${(it.x ?? 0) + 1}` : base;
}

function sortedEquipment(items) {
  const rank = (it) => {
    const i = SLOT_ORDER.indexOf(it.inventoryId);
    return (i < 0 ? 999 : i) * 100 + (it.x ?? 0);
  };
  return [...items].sort((a, b) => rank(a) - rank(b));
}

// Conteúdo dum slot: a arte do item; sem arte (builds importadas do PoB não
// trazem `icon`) mostra o nome/base no slot, na cor da raridade — antes ficava
// um quadrado vazio e o inventário parecia sem items.
// Jogo da arte offline (`gamedata://…/item-art/<jogo>/<base>`), definido ao
// carregar as settings.
let artGame = "poe2";
/** URL da arte da base tirada dos ficheiros do jogo (Admin `item_art`). */
function itemArtUrl(base) {
  return `${spriteBase()}item-art/${artGame}/${encodeURIComponent(base)}`;
}
// Sem `icon` (builds do PoB): arte da BASE vinda dos ficheiros do jogo; se não
// houver, o nome/base no slot (a <img> some-se no onerror).
function artOrText(base, textHtml) {
  if (!base) return textHtml;
  return `<img src="${esc(itemArtUrl(base))}" alt="" onerror="this.nextElementSibling.style.display='';this.remove()" />${textHtml.replace('class="poe-slot-text"', 'class="poe-slot-text" style="display:none"')}`;
}

function slotInner(it, big = true) {
  if (it.icon) return `<img src="${esc(it.icon)}" alt="" />`;
  const name = it.name || it.typeLine || it.baseType || "?";
  const base = it.name ? it.typeLine || it.baseType || "" : "";
  return artOrText(it.baseType || (it.name ? it.typeLine : null), `<div class="poe-slot-text">${esc(name)}${big && base ? `<span>${esc(base)}</span>` : ""}</div>`);
}

function slotHtml(it, [col, row, w, h], label) {
  const pos = `grid-column:${col} / span ${w}; grid-row:${row} / span ${h};`;
  if (!it) return `<div class="poe-slot empty" data-label="${esc(label)}" style="${pos}"></div>`;
  return `<div class="poe-slot ${rarityOf(it)}${it.icon ? "" : " no-art"}" data-item="${reg(it)}" style="${pos}" title="">
    ${slotInner(it, w * h > 1)}${socketsHtml(it)}</div>`;
}

// Lista de items ao lado do boneco: aproveita o espaço à direita e serve de
// índice legível (sobretudo sem arte). Hover = mesmo tooltip do boneco.
function equipListHtml(groups) {
  return `<div class="equip-list">${groups
    .filter(([, items]) => items.length)
    .map(
      ([title, items]) => `<div class="equip-list-group">${esc(title)}</div>${items
        .map(
          (it) => `<div class="equip-row ${rarityOf(it)}" data-item="${reg(it)}"><span class="equip-slot">${esc(it.__host ?? slotLabel(it))}</span><span class="equip-name">${esc(it.name || it.typeLine || it.baseType || "?")}</span>${it.name && (it.typeLine || it.baseType) ? `<span class="equip-base">${esc(it.typeLine || it.baseType)}</span>` : ""}</div>`,
        )
        .join("")}`,
    )
    .join("")}</div>`;
}

// Inventário tipo jogo. `weaponSet` 1/2 = troca de armas (Weapon/Offhand vs
// Weapon2/Offhand2), como o I/II do jogo.
function renderEquipment(c, weaponSet) {
  const eq = c.equipment ?? [];
  const by = (id, x) => eq.find((it) => it.inventoryId === id && (x === undefined || (it.x ?? 0) === x));
  const swap = weaponSet === 2;
  const cells = [];
  for (const [slot, place] of Object.entries(DOLL)) {
    if (slot === "Ring3" && !by("Ring3")) continue;
    const id = swap && (slot === "Weapon" || slot === "Offhand") ? `${slot}2` : slot;
    cells.push(slotHtml(by(id), place, t(SLOT_LABELS[slot])));
  }
  const flasks = eq.filter((it) => it.inventoryId === "Flask");
  for (let x = 0; x < 5; x++) cells.push(slotHtml(by("Flask", x), [2 + x, FLASK_ROW, 1, 2], "Flask"));
  const charms = eq.filter((it) => it.inventoryId === "Charm");
  const charmCount = Math.max(charms.length, ...charms.map((it) => (it.x ?? 0) + 1));
  for (let x = 0; x < charmCount; x++) cells.push(slotHtml(by("Charm", x), [3 + x, FLASK_ROW + 2, 1, 1], "Charm"));

  // Slots sem lugar no boneco (trinket, grafts, ...) + jewels.
  const placed = new Set(["Weapon", "Offhand", "Weapon2", "Offhand2", "Flask", "Charm", ...Object.keys(DOLL)]);
  const extra = sortedEquipment(eq.filter((it) => !placed.has(it.inventoryId)));
  const jewels = c.jewels ?? [];
  const abyss = eq.flatMap((it) => (it.socketedItems ?? []).filter((g) => rarityOf(g) !== "gem").map((g) => ({ ...g, __host: slotLabel(it), __hostId: it.id })));
  const strip = (title, items) =>
    items.length
      ? `<div style="margin-top:14px;"><div style="color:var(--fg-2); font-family:var(--font-display); margin-bottom:6px;">${title} (${items.length})</div>
         <div style="display:flex; flex-wrap:wrap; gap:4px;">${items
           .map((it) => `<div class="poe-slot ${rarityOf(it)}${it.icon ? "" : " no-art"}" data-item="${reg(it)}" style="width:46px; height:46px;">${slotInner(it, false)}</div>`)
           .join("")}</div></div>`
      : "";
  const inSet = (it) => !(swap ? ["Weapon", "Offhand"] : ["Weapon2", "Offhand2"]).includes(it.inventoryId);
  const gear = sortedEquipment(eq.filter((it) => placed.has(it.inventoryId) && inSet(it) && !["Flask", "Charm"].includes(it.inventoryId)));
  return `
    <div class="equip-layout">
      <div>
        <div class="poe-inventory">${cells.join("")}</div>
        ${strip(t("Other"), extra)}${strip(t("Jewels in the tree"), jewels)}${strip(t("Socketed in items (runes, abyss…)"), abyss)}
      </div>
      ${equipListHtml([[t("Equipment"), gear], [t("Flasks and charms"), sortedEquipment([...flasks, ...charms])], [t("Other"), extra], [t("Jewels in the tree"), jewels], [t("Socketed in items"), abyss]])}
    </div>`;
}

// Troca de armas I/II (vai para a linha do cabeçalho).
function swapHtml(c, weaponSet) {
  const eq = c.equipment ?? [];
  if (!eq.some((it) => it.inventoryId === "Weapon2" || it.inventoryId === "Offhand2")) return "";
  const swap = weaponSet === 2;
  return `<div class="poe-swap" title="${t("Weapon set")}"><button data-swap="1" class="${swap ? "" : "active"}">I</button><button data-swap="2" class="${swap ? "active" : ""}">II</button></div>`;
}

function gemHtml(g) {
  const level = propValue(g, "Level");
  const quality = propValue(g, "Quality");
  const meta = [level && t("lvl {n}", { n: level }), quality && `q ${quality}`, g.corrupted && "corrupted"].filter(Boolean).join(" · ");
  return `<div class="poe-gem ${g.support ? "support" : ""}" data-item="${reg(g)}">
    ${g.icon ? `<img src="${esc(g.icon)}" alt="" />` : artOrText(g.baseType || g.typeLine, `<div class="poe-slot-text"></div>`)}
    <div><div class="name">${esc(g.typeLine || g.baseType)}</div>${meta ? `<div class="meta">${esc(meta)}</div>` : ""}</div>
  </div>`;
}

function skillGroupHtml(title, gems) {
  const ordered = [...gems.filter((g) => !g.support), ...gems.filter((g) => g.support)];
  return `<div class="poe-skill-group"><div class="title">${esc(title)}</div>${ordered.map(gemHtml).join("")}</div>`;
}

// PoE2: cada skill traz os supports em `socketedItems`. PoE1: gems nos
// sockets dos items, agrupadas pelo `group` do socket (= links). Abyss
// jewels também vivem em `socketedItems` — não são gems, ficam de fora.
function skillGroups(c, game) {
  if (game === "poe2") {
    return (c.skills ?? []).map((s) => ({ title: "Skill", gems: [{ ...s, support: !!s.support }, ...(s.socketedItems ?? [])] }));
  }
  const groups = [];
  for (const it of sortedEquipment(c.equipment ?? [])) {
    const gems = (it.socketedItems ?? []).filter((g) => rarityOf(g) === "gem");
    if (!gems.length) continue;
    const byGroup = new Map();
    for (const g of gems) {
      const group = it.sockets?.[g.socket]?.group ?? 0;
      if (!byGroup.has(group)) byGroup.set(group, []);
      byGroup.get(group).push(g);
    }
    for (const [, list] of byGroup) groups.push({ title: `${slotLabel(it)} · ${list.length}L`, gems: list });
  }
  return groups;
}

// Nomes das skills ativas (não-support), sem repetir — pro resumo/cards.
function mainSkillNames(c, game) {
  const names = [];
  for (const g of skillGroups(c, game)) {
    for (const gem of g.gems) {
      const n = gem.typeLine || gem.baseType;
      if (!gem.support && n && !names.includes(n)) names.push(n);
    }
  }
  return names;
}

function renderSkills(c, game) {
  const groups = skillGroups(c, game);
  if (!groups.length) return `<p style="color:var(--text-dim);">${t("No skills.")}</p>`;
  return `<div style="display:grid; grid-template-columns:repeat(auto-fill, minmax(230px, 1fr)); gap:8px; align-content:start;">${groups
    .map((g) => skillGroupHtml(g.title, g.gems))
    .join("")}</div>`;
}

// Info + barra de procura + canvas (montado depois do innerHTML, ver
// mountTree). Cluster jewels ainda não são desenhados (os nodes deles vêm em
// `jewel_data`, não na árvore) — só contados.
function renderPassives(c) {
  const p = c.passives ?? {};
  const hashes = p.hashes ?? [];
  const sets = Object.entries(p.specialisations ?? {}).filter(([, ids]) => ids?.length);
  const info = [
    [t("Points"), hashes.length],
    ...sets.map(([set, ids]) => [t("Weapon set {n}", { n: set.replace("set", "") }), ids.length]),
    [t("Cluster jewels"), p.hashes_ex?.length || null],
    [t("Masteries"), Object.keys(p.mastery_effects ?? {}).length || null],
    [t("Alternate ascendancy"), p.alternate_ascendancy],
    ["Bandit", p.bandit_choice],
    ["Pantheon", [p.pantheon_major, p.pantheon_minor].filter(Boolean).join(" / ")],
  ].filter(([, v]) => v !== undefined && v !== null && v !== "");
  const quests = p.quest_stats?.length
    ? `<details style="margin-top:8px; color:var(--text-dim); font-size:.85rem;"><summary>${t("Quest stats ({n})", { n: p.quest_stats.length })}</summary>${p.quest_stats.map((s) => `<div>${esc(s)}</div>`).join("")}</details>`
    : "";
  return `
    <div style="display:flex; gap:24px; flex-wrap:wrap; align-items:flex-end; margin-bottom:8px;">
      ${info.map(([k, v]) => `<div><div style="color:var(--text-dim); font-size:.75rem;">${k}</div><div style="color:var(--text);">${esc(v)}</div></div>`).join("")}
      <div style="flex:1;"></div>
      <input id="tree-search" type="text" placeholder="${t("Search node or stat...")}" style="padding:6px 10px; background:var(--surface); border:1px solid var(--border-subtle); color:var(--text); border-radius:6px; width:240px;" />
      <span id="tree-search-count" style="color:var(--text-dim); font-size:.8rem; min-width:60px;"></span>
      <button data-action="tree-fit" style="${btnStyle}">${t("Fit")}</button>
      <label class="tree-power-pick" title="${t("Power Report (like PoB): colours the nodes by what they give to this stat and lists the best")}">${t("Power")}
        <select id="tree-power"><option value="">${t("off")}</option></select>
      </label>
    </div>
    <div class="tree-row">
      <div id="tree-host" class="scope-dark" style="height:calc(100vh - 200px); min-height:420px;"><p style="color:var(--text-dim);">${t("loading the tree...")}</p></div>
      <div id="tree-power-list" class="tree-power-list" style="display:none;"></div>
    </div>
    ${quests}`;
}

export function renderCharacters(container, nav, arg) {
  // Nome a abrir automaticamente (vem do card do Dashboard via nav.open).
  let pendingSelect = arg || null;
  container.innerHTML = `
    <div class="chars-page">
      <div class="chars-head">
        <h2 style="margin:0;">${t("Builds")}</h2>
        <input id="chars-search" type="text" placeholder="${t("Search by name or class...")}" />
        <div class="chars-head-actions">
          <button id="import-account-btn" class="btn">${t("Import from account")}</button>
          <details id="pob-import" class="pob-import">
            <summary class="btn">${t("Import from PoB")}</summary>
            <div class="pob-import-form">
              <label class="label" for="pob-code">${t('Build code (Path of Building → Import/Export Build → "Generate", pobb.in, poe.ninja)')}</label>
              <textarea id="pob-code" rows="4" spellcheck="false" placeholder="eNrtfW1z27ay8OejX8HxzL1f4iQECL7lSc4dv8ZO7dixnbTplwxIghJrilRIyrZy..."></textarea>
              <div class="settings-line">
                <input id="pob-name" type="text" placeholder="${t("Name (e.g. Totem Grim)")}" style="height:26px; padding:0 8px; min-width:220px;" />
                <button id="pob-import-btn" class="btn primary">${t("Import")}</button>
              </div>
            </div>
          </details>
        </div>
      </div>
      <p id="chars-status" style="color:var(--text-dim); font-size:.85rem; min-height:1.2em; margin:0;"></p>
      <div id="chars-picker">
        <div id="chars-list" class="chars-pick-grid"></div>
        <div id="chars-summary"></div>
      </div>
      <div id="chars-detail" style="display:none;"></div>
    </div>`;

  const statusEl = container.querySelector("#chars-status");
  const pickerBox = container.querySelector("#chars-picker");
  const listBox = container.querySelector("#chars-list");
  const summaryBox = container.querySelector("#chars-summary");
  const detailBox = container.querySelector("#chars-detail");
  const searchInput = container.querySelector("#chars-search");
  // "picker" = escolher + resumo; "detail" = ver a personagem (items/tree/skills).
  let view = "picker";
  let query = "";
  let showAllChars = false; // picker: 4 por omissão; "Ver todas" expande.
  let game = "poe1";
  let characters = [];
  let selected = null;
  let activeTab = "overview";
  let currentSaved = null;
  let pinnedItem = null;
  let weaponSet = 1;
  let treeView = null;
  // ---- Upgrades da stash (painel direita na tab Equipamento) ---------------
  // Estado partilhado: lista de tabs, tab escolhida, resultado carregado.
  let upgradeTabs = null;   // null = ainda não carregadas; [] = carregadas (vazio = sem stash)
  let upgradeTabId = null;  // id da tab selecionada
  let upgradeResult = null; // null | "loading" | "error:<msg>" | UpgradeItem[]
  let upgradeTabsErr = null; // null | string (erro ao listar)

  async function loadUpgradeTabs() {
    if (upgradeTabs !== null) return; // já carregadas (ou a carregar)
    upgradeTabs = []; // marca como "a carregar"
    try {
      upgradeTabs = await invoke("list_stash_tabs");
      upgradeTabsErr = null;
    } catch (err) {
      upgradeTabs = [];
      upgradeTabsErr = String(err);
    }
    // Re-renderiza o painel se estamos na tab items.
    if (activeTab === "items" && currentSaved) {
      const panel = detailBox.querySelector("#upgrades-panel");
      if (panel) renderUpgradePanel(panel);
    }
  }

  async function runUpgrades(tabId) {
    if (!tabId || !selected) return;
    upgradeTabId = tabId;
    upgradeResult = "loading";
    const panel = detailBox.querySelector("#upgrades-panel");
    if (panel) renderUpgradePanel(panel);
    try {
      upgradeResult = await invoke("stash_upgrades", { name: selected, tabId, weaponSet });
    } catch (err) {
      upgradeResult = `error:${err}`;
    }
    if (detailBox.querySelector("#upgrades-panel")) renderUpgradePanel(detailBox.querySelector("#upgrades-panel"));
  }

  const FRAME_COLORS_JS = { 0: "var(--c-normal)", 1: "var(--c-magic)", 2: "var(--c-rare)", 3: "var(--c-unique)", 9: "var(--c-unique)" };
  function frameColor(ft) { return FRAME_COLORS_JS[ft] ?? "var(--text)"; }

  // ---- Requisitos por slot (persistidos em localStorage) ------------------
  // Ex.: { Boots: ["MovementSpeedInc"], Ring: ["FireResistTotal"] }
  // O user pode adicionar/remover. Um item que não melhora um stat obrigatório
  // fica marcado com ⚠ mas ainda aparece — porque o user pode querer ignorar
  // para uma build específica.
  const SLOT_REQ_KEY = "upgrades:slotReqs";
  const KNOWN_REQ_STATS = [
    ["MovementSpeedInc","Movement speed"],["Life","Life"],["EnergyShield","Energy Shield"],
    ["FireResistTotal","Fire res."],["ColdResistTotal","Cold res."],
    ["LightningResistTotal","Lightning res."],["ChaosResistTotal","Chaos res."],
    ["Armour","Armour"],["Evasion","Evasion"],["Block","Block"],
    ["Mana","Mana"],["Accuracy","Accuracy"],["CombinedDPS","DPS"],
  ];
  function loadSlotReqs() {
    try { return JSON.parse(localStorage.getItem(SLOT_REQ_KEY) || "{}"); } catch { return {}; }
  }
  function saveSlotReqs(reqs) {
    try { localStorage.setItem(SLOT_REQ_KEY, JSON.stringify(reqs)); } catch {}
  }
  let slotReqs = loadSlotReqs();
  let reqEditorOpen = false;

  function renderReqEditor(container) {
    const dim = "var(--text-dim)";
    const slots = ["Helm","BodyArmour","Gloves","Boots","Weapon","Offhand","Amulet","Ring","Ring2","Belt"];
    const slotNameMap = { Helm:t("Helmet"),BodyArmour:t("Body"),Gloves:t("Gloves"),Boots:t("Boots"),
      Weapon:t("Weapon"),Offhand:t("Off-hand"),Amulet:t("Amulet"),Ring:t("Ring 1"),Ring2:t("Ring 2"),Belt:t("Belt") };
    const rows = slots.map((slot) => {
      const reqs = slotReqs[slot] ?? [];
      const chips = reqs.map((stat) => {
        const label = KNOWN_REQ_STATS.find(([s]) => s === stat)?.[1] ?? stat;
        return `<span style="display:inline-flex;align-items:center;gap:3px;background:var(--surface-hover);border:1px solid var(--border);border-radius:3px;padding:1px 5px;font-size:.72rem;">
          ${esc(label)}<button data-rmreq="${slot}:${stat}" style="background:none;border:none;color:${dim};cursor:pointer;padding:0 1px;font-size:.8rem;">×</button>
        </span>`;
      }).join("");
      const addOpts = KNOWN_REQ_STATS
        .filter(([s]) => !reqs.includes(s))
        .map(([s, l]) => `<option value="${s}">${l}</option>`)
        .join("");
      const addSel = addOpts ? `<select data-addreq="${slot}" style="background:var(--surface);border:1px solid var(--border-subtle);color:${dim};border-radius:3px;padding:1px 4px;font-size:.72rem;">
        <option value="">+ add</option>${addOpts}</select>` : "";
      return `<div style="display:flex;align-items:center;gap:5px;flex-wrap:wrap;padding:3px 0;border-bottom:1px solid var(--border-subtle);">
        <span style="color:${dim};font-size:.72rem;min-width:60px;">${slotNameMap[slot]}</span>
        ${chips}${addSel}
      </div>`;
    }).join("");
    container.innerHTML = `<div style="margin-top:8px;padding:6px 8px;background:var(--bg);border:1px solid var(--border-subtle);border-radius:6px;">
      <div style="color:${dim};font-size:.72rem;text-transform:uppercase;letter-spacing:.04em;margin-bottom:4px;">${t("Required stats per slot")}</div>
      ${rows}
    </div>`;
    // Remover requisito
    container.querySelectorAll("[data-rmreq]").forEach((btn) => {
      btn.addEventListener("click", () => {
        const [slot, stat] = btn.dataset.rmreq.split(":");
        slotReqs = loadSlotReqs();
        slotReqs[slot] = (slotReqs[slot] ?? []).filter((s) => s !== stat);
        if (!slotReqs[slot].length) delete slotReqs[slot];
        saveSlotReqs(slotReqs);
        const panel = detailBox.querySelector("#upgrades-panel");
        if (panel) renderUpgradePanel(panel);
      });
    });
    // Adicionar requisito
    container.querySelectorAll("[data-addreq]").forEach((sel) => {
      sel.addEventListener("change", () => {
        if (!sel.value) return;
        const slot = sel.dataset.addreq;
        slotReqs = loadSlotReqs();
        slotReqs[slot] = [...new Set([...(slotReqs[slot] ?? []), sel.value])];
        saveSlotReqs(slotReqs);
        const panel = detailBox.querySelector("#upgrades-panel");
        if (panel) renderUpgradePanel(panel);
      });
    });
  }
  // ---- fim requisitos ------------------------------------------------------

  function renderUpgradePanel(panel) {
    const gold = "var(--c-currency)";
    const dim = "var(--text-dim)";

    // Tabs ainda a carregar (ou erro de login sem stash)
    if (upgradeTabs === null) {
      panel.innerHTML = `<p style="color:${dim}; font-size:.8rem;">${t("loading stash tabs...")}</p>`;
      return;
    }
    if (upgradeTabsErr) {
      // Provavelmente não está ligado — não é erro fatal, só indica.
      panel.innerHTML = `<p style="color:${dim}; font-size:.78rem;">${t("Upgrades from stash: connect your account in the Stashes tab first.")}<br><span style="color:var(--bad); font-size:.72rem;">${esc(upgradeTabsErr)}</span></p>`;
      return;
    }
    if (!upgradeTabs.length) {
      panel.innerHTML = `<p style="color:${dim}; font-size:.8rem;">${t("No stash tabs found.")}</p>`;
      return;
    }

    // Selector de tab + botão
    const opts = upgradeTabs
      .filter((t) => !["CurrencyStash","FragmentStash","EssenceStash","DivinationCardStash","DeliriumStash","BlightStash","UltimatumStash","BreachStash","ExpeditionStash","RitualStash","DelveStash","GemStash"].includes(t.type_line))
      .map((t) => `<option value="${esc(t.id)}" ${upgradeTabId === t.id ? "selected" : ""}>${esc(t.name)}</option>`)
      .join("");

    if (!opts) {
      panel.innerHTML = `<p style="color:${dim}; font-size:.8rem;">${t("No tabs with equipment found.")}</p>`;
      return;
    }

    const selectHtml = `<select id="upgrade-tab-sel" style="background:var(--surface); border:1px solid var(--border); color:var(--text); border-radius:4px; padding:3px 6px; font-size:.8rem; max-width:140px;">${opts}</select>`;
    const btnHtml = `<button id="upgrade-run-btn" style="${btnStyle} padding:4px 10px; font-size:.8rem;">${t("Find upgrades")}</button>`;
    const reqBtnHtml = `<button id="upgrade-req-btn" title="${t("Required stats per slot")}" style="${btnStyle} padding:4px 8px; font-size:.8rem;">${reqEditorOpen ? "▲" : "⚙"}</button>`;

    // Resultados
    let resultsHtml = "";
    if (upgradeResult === null) {
      resultsHtml = `<p style="color:${dim}; font-size:.78rem; margin-top:8px;">${t("Choose a tab and click to scan.")}</p>`;
    } else if (upgradeResult === "loading") {
      resultsHtml = `<p style="color:${dim}; font-size:.78rem; margin-top:8px;">${t("Scanning… (may take a few seconds)")}</p>`;
    } else if (typeof upgradeResult === "string" && upgradeResult.startsWith("error:")) {
      resultsHtml = `<p style="color:var(--bad); font-size:.78rem; margin-top:8px;">${esc(upgradeResult.slice(6))}</p>`;
    } else if (Array.isArray(upgradeResult)) {
      if (!upgradeResult.length) {
        resultsHtml = `<p style="color:${dim}; font-size:.78rem; margin-top:8px;">${t("No upgrades found in this tab.")}</p>`;
      } else {
        // Magnitude total do upgrade: soma dos ganhos ponderados (DPS conta mais).
        const upgScore = (up) => up.deltas.reduce((s, d) => {
          if (d.delta <= 0) return s;
          const w = ["CombinedDPS","EffectiveDPS","TotalDPS"].includes(d.stat) ? 3 : 1;
          return s + Math.abs(d.pct) * w;
        }, 0);
        // Ordenar por magnitude desc, depois agrupa por slot.
        const sortedResult = [...upgradeResult].sort((a, b) => upgScore(b) - upgScore(a));
        const bySlot = new Map();
        for (const up of sortedResult) {
          const key = up.slot ?? "?";
          if (!bySlot.has(key)) bySlot.set(key, []);
          bySlot.get(key).push(up);
        }
        const slotLabel = (s) => ({ Weapon: t("Weapon"), Offhand: t("Off-hand"), Weapon2: t("Weapon 2"), Offhand2: t("Off-hand 2"), Helm: t("Helmet"), BodyArmour: t("Body"), Gloves: t("Gloves"), Boots: t("Boots"), Amulet: t("Amulet"), Ring: t("Ring 1"), Ring2: t("Ring 2"), Belt: t("Belt") })[s] ?? s;
        const fmtDelta = (d) => {
          const pct = Math.round(d.pct * 10) / 10;
          const sign = d.delta >= 0 ? "+" : "";
          return `${sign}${pct}%`;
        };
        const topDelta = (up) => up.deltas.find((d) => d.stat === "CombinedDPS" && d.delta > 0) ?? up.deltas.find((d) => d.delta > 0);
        const rows = [...bySlot.entries()]
          .map(([slot, items]) => {
            const reqsForSlot = slotReqs[slot] ?? [];
            const itemRows = items.map((up) => {
              const td = topDelta(up);
              // Stats que o item melhora (delta > 0).
              const improvedStats = new Set(up.deltas.filter((d) => d.delta > 0).map((d) => d.stat));
              // Requisitos em falta: stats obrigatórios que este item NÃO melhora.
              const missingReqs = reqsForSlot.filter((s) => !improvedStats.has(s));
              const missingBadge = missingReqs.length
                ? `<span title="${t("Missing required stat: {s}", { s: missingReqs.map((s) => KNOWN_REQ_STATS.find(([k]) => k === s)?.[1] ?? s).join(", ") })}" style="color:var(--warn);font-size:.7rem;">⚠ ${missingReqs.map((s) => KNOWN_REQ_STATS.find(([k]) => k === s)?.[1] ?? s).join(", ")}</span>`
                : "";
              // Registar no itemRegistry como item sintético pra o floatTip
              // apanhar via data-item — os campos que itemTooltipHtml usa.
              // __upgDeltas guarda os deltas para a tail de comparação.
              const regIdx = reg({
                name: up.name,
                typeLine: up.type_line,
                baseType: up.base_type,
                frameType: up.frame_type,
                ilvl: up.ilvl,
                icon: up.icon,
                // Mods e sockets reais do item (da API GGG via StashItem).
                explicitMods: (up.explicit_mods ?? []).map((t) => ({ description: t })),
                implicitMods: (up.implicit_mods ?? []).map((t) => ({ description: t })),
                sockets: up.sockets ?? [],
                identified: true,
                __upgDeltas: up.deltas,
                __replaces: up.replaces_name,
                __slot: up.slot,
                __linesMatched: up.lines_matched,
                __linesTotal: up.lines_total,
              });
              const replaces = up.replaces_name ? `<span style="color:${dim}; font-size:.7rem;"> → ${esc(up.replaces_name)}</span>` : "";
              const deltaLabel = td ? `<span style="color:var(--good); font-size:.75rem; font-weight:600;">${fmtDelta(td)} ${td.stat === "CombinedDPS" ? "DPS" : td.stat}</span>` : "";
              const icon = up.icon ? `<img src="${esc(up.icon)}" alt="" style="width:28px;height:28px;object-fit:contain;vertical-align:middle;border-radius:3px;margin-right:4px;">` : "";
              const extra = up.deltas.filter((d) => d.delta > 0 && d.stat !== "CombinedDPS" && d.stat !== "EffectiveDPS").slice(0, 2).map((d) => `<span style="color:var(--good);font-size:.68rem;">${fmtDelta(d)} ${d.stat}</span>`).join(" ");
              return `<div class="upgrade-row" data-item="${regIdx}" style="display:flex;flex-direction:column;gap:1px;padding:5px 6px;border-bottom:1px solid var(--border-subtle);cursor:default;">
                <div style="display:flex;align-items:center;gap:4px;">
                  ${icon}<span style="color:${frameColor(up.frame_type)};font-size:.82rem;font-weight:500;">${esc(up.name)}</span>${deltaLabel}
                </div>
                <div style="color:${dim};font-size:.7rem;">${esc(up.base_type ?? up.type_line)} · ilvl ${up.ilvl}${replaces} ${extra}</div>
                ${missingBadge ? `<div>${missingBadge}</div>` : ""}
                ${up.lines_matched < up.lines_total ? `<div style="color:${dim};font-size:.65rem;">${up.lines_matched}/${up.lines_total} ${t("mods matched")}</div>` : ""}
              </div>`;
            }).join("");
            return `<div style="margin-top:8px;">
              <div style="color:${dim};font-size:.7rem;text-transform:uppercase;letter-spacing:.04em;padding:2px 6px;background:var(--surface);">${slotLabel(slot)}</div>
              ${itemRows}
            </div>`;
          }).join("");
        resultsHtml = `<div style="margin-top:6px; overflow-y:auto; max-height:calc(100vh - 320px);">${rows}</div>`;
      }
    }

    panel.innerHTML = `
      <div style="font-size:.78rem;color:${dim};font-weight:600;text-transform:uppercase;letter-spacing:.04em;margin-bottom:6px;">${t("Upgrades from stash")}</div>
      <div style="display:flex;gap:6px;align-items:center;flex-wrap:wrap;">${selectHtml}${btnHtml}${reqBtnHtml}</div>
      <div id="upgrade-req-editor"></div>
      ${resultsHtml}`;

    panel.querySelector("#upgrade-tab-sel")?.addEventListener("change", (e) => { upgradeTabId = e.target.value; });
    panel.querySelector("#upgrade-run-btn")?.addEventListener("click", () => {
      const sel = panel.querySelector("#upgrade-tab-sel");
      runUpgrades(sel?.value ?? upgradeTabId);
    });
    panel.querySelector("#upgrade-req-btn")?.addEventListener("click", () => {
      reqEditorOpen = !reqEditorOpen;
      const panel2 = detailBox.querySelector("#upgrades-panel");
      if (panel2) renderUpgradePanel(panel2);
    });
    if (reqEditorOpen) {
      const editorBox = panel.querySelector("#upgrade-req-editor");
      if (editorBox) renderReqEditor(editorBox);
    }
  }
  // ---- fim upgrades --------------------------------------------------------

  // Tooltip das gems (backend `get_gem_lines` → `{props, lines}`), por
  // `nome|nível` — no PoE2 a gem crua não traz os números (Custo/Cooldown/
  // Tempo/Crítico) nem as linhas da skill. Pré-carregado ao abrir a personagem;
  // injetado na tooltip da gem.
  const gemTipCache = new Map();
  const gemTipKey = (it) => `${it.typeLine || it.baseType}|${Number(propValue(it, "Level")) || 1}`;
  function gemExtra(it) {
    if (!(it.typeLine || it.baseType)) return null;
    const v = gemTipCache.get(gemTipKey(it));
    return v && (v.props?.length || v.lines?.length) ? v : null;
  }
  async function prefetchGemLines(c) {
    const gems = skillGroups(c, game).flatMap((g) => g.gems);
    await Promise.all(
      gems.map(async (g) => {
        const name = g.typeLine || g.baseType;
        if (!name) return;
        const key = gemTipKey(g);
        if (gemTipCache.has(key)) return;
        try {
          gemTipCache.set(key, await invoke("get_gem_lines", { game, name, level: Number(propValue(g, "Level")) || 1 }));
        } catch (err) {
          gemTipCache.set(key, null);
          logError("characters.gemlines", err);
        }
      })
    );
    // Se a tab das skills está aberta e a tooltip fixada é uma gem, refresca.
    if (activeTab === "skills" && pinnedItem !== null) showTooltip(pinnedItem);
  }

  function setStatus(text, isError = false) {
    statusEl.textContent = text;
    statusEl.style.color = isError ? "var(--bad)" : "var(--text-dim)";
  }

  // URL da arte da classe. Só devolve algo quando a árvore do jogo já está no
  // treeCache (ensureArt a carrega).
  function classArtUrl(c) {
    const tree = treeCache.get(`${game}:false`);
    return tree ? buildClassArtUrl(c, game, tree.source, tree.art_version) : null;
  }

  // Carrega a árvore do jogo (para o treeCache) só pela arte da classe, uma
  // vez por jogo, e re-renderiza a lista quando chega.
  const artTried = new Set();
  async function ensureArt() {
    const key = `${game}:false`;
    if (treeCache.has(key) || artTried.has(game)) return;
    artTried.add(game);
    try {
      treeCache.set(key, await invoke("get_passive_tree", { game }));
      renderList();
    } catch (err) {
      logError("characters.classart", err);
    }
  }

  // Picker: por omissão as 4 mais recentes; ao pesquisar, todas as que batem.
  function renderList() {
    if (!characters.length) {
      listBox.innerHTML = `<p style="color:var(--text-dim); font-size:.85rem;">${t("No {game} characters.", { game: game === "poe2" ? "PoE2" : "PoE1" })}</p>`;
      return;
    }
    ensureArt();
    const q = query.toLowerCase();
    const matches = q
      ? characters.filter((c) => c.name.toLowerCase().includes(q) || (c.class ?? "").toLowerCase().includes(q))
      : showAllChars
        ? characters
        : characters.slice(0, 4);
    listBox.innerHTML = matches.length
      ? matches
          .map(
            (c) => `
      <button class="char-card${selected === c.name ? " sel" : ""}" data-name="${esc(c.name)}">
        ${classIcon(c, classArtUrl(c))}
        <div class="char-card-main">
          <div style="font-weight:600;">${esc(c.name)}${c.current ? " ●" : ""}</div>
          <div style="color:var(--text-dim); font-size:.75rem;">${t("lvl {n}", { n: c.level })} ${esc(c.class)}</div>
          <div style="color:var(--text-dim); font-size:.7rem;">${esc(c.league ?? "?")}</div>
        </div>
      </button>`
          )
          .join("")
      : `<p style="color:var(--text-dim); font-size:.85rem; grid-column:1/-1;">${t('Nothing found for "{q}".', { q: esc(query) })}</p>`;
    if (!q && characters.length > 4) {
      listBox.insertAdjacentHTML(
        "beforeend",
        `<button class="chars-pick-more" data-action="toggle-all">${showAllChars ? t("Show less") : t("Show all ({n})", { n: characters.length })}</button>`
      );
    }
    // Abrir automaticamente a personagem pedida pelo Dashboard, uma vez só.
    if (pendingSelect && characters.some((c) => c.name === pendingSelect)) {
      const n = pendingSelect;
      pendingSelect = null;
      select(n, true); // vindo do Dashboard → entra logo na vista completa
    }
  }

  // Resumo da personagem escolhida (um pouco mais detalhado que o Dashboard);
  // o botão "Abrir" entra na vista completa (items/tree/skills).
  function renderSummary(saved) {
    const c = saved.data;
    const items = (c.equipment ?? c.items ?? []).length || null;
    const groups = skillGroups(c, game);
    const points = (c.passives?.hashes ?? []).length || null;
    const mainSkills = mainSkillNames(c, game);
    const facts = [
      [t("Level"), c.level],
      [t("Class"), c.class],
      [t("League"), c.league],
      [t("Equipped items"), items],
      [t("Skill groups"), groups.length || null],
      [t("Passive points"), points],
    ].filter(([, v]) => v != null && v !== "");
    const skillsLine = mainSkills.length
      ? `<div class="chars-summary-skills"><span class="label">${t("Main skills")}</span><div>${mainSkills
          .slice(0, 8)
          .map((n) => `<span class="pill">${esc(n)}</span>`)
          .join("")}</div></div>`
      : "";
    summaryBox.innerHTML = `
      <div class="chars-summary">
        <div class="chars-summary-head">
          ${classIcon(c, classArtUrl(c))}
          <div>
            <div class="chars-summary-name">${esc(c.name)}</div>
            <div style="color:var(--text-dim); font-size:.8rem;">${esc(c.class ?? "")}${c.league ? ` · ${esc(c.league)}` : ""} · ${t("imported {date}", { date: esc(saved.imported_at) })}</div>
          </div>
          <button class="btn" data-action="build">${t("View build")}</button>
          <button class="btn primary" data-action="open">${t("Open character →")}</button>
        </div>
        <div class="chars-summary-facts">
          ${facts.map(([k, v]) => `<div><span>${esc(k)}</span><strong>${esc(v)}</strong></div>`).join("")}
        </div>
        ${skillsLine}
      </div>`;
  }

  // Alterna entre o picker e a vista completa da personagem.
  function setView(v) {
    view = v;
    pickerBox.style.display = v === "picker" ? "" : "none";
    detailBox.style.display = v === "detail" ? "" : "none";
    // No detalhe a linha de topo (título/pesquisa/importar) não serve — esconde
    // (a barra da personagem tem o "←" para voltar).
    container.querySelector(".chars-head").style.display = v === "detail" ? "none" : "";
  }

  function renderDetail(saved) {
    const c = saved.data;
    // Screens da personagem: Overview (resumo), Items (equipamento), Gems
    // (skills em pilha → abre o Calculator), Passivas (árvore).
    const tabs = [
      ["overview", t("Overview")],
      ["items", t("Items")],
      ["gems", t("Gems")],
      ["passives", t("Passive tree")],
    ];
    currentSaved = saved;
    pinnedItem = null;
    prefetchGemLines(c); // assíncrono; preenche gemLinesCache p/ a tooltip da gem
    treeView?.destroy();
    treeView = null;
    itemRegistry = [];
    // Overview / Items / Gems são módulos próprios → montados num placeholder
    // depois do innerHTML. Passivas continua inline (precisa do mountTree).
    const mounted = activeTab === "passives";
    const body = mounted ? renderPassives(c) : `<div id="detail-panel" style="min-width:0;"></div>`;
    // Painel de upgrades: só na tab items, coluna direita.
    const upgradePanel = activeTab === "items"
      ? `<div id="upgrades-panel" style="flex:0 0 220px; min-width:180px; max-width:260px; background:var(--surface); border:1px solid var(--border-subtle); border-radius:8px; padding:10px 12px; align-self:flex-start;"></div>`
      : "";
    detailBox.innerHTML = `
      <div class="char-bar">
        <button data-action="back-picker" class="btn" title="${t("Back to the character list")}">←</button>
        <div class="char-bar-id">
          <div class="char-bar-name">${esc(c.name)}</div>
          <div class="char-bar-meta">${t("lvl {n}", { n: c.level })} ${esc(c.class)} · ${esc(c.league ?? "")} · ${esc(saved.imported_at)}</div>
        </div>
        <div class="char-tabs">
          ${tabs.map(([id, label]) => `<button data-tab="${id}" class="${activeTab === id ? "active" : ""}">${label}</button>`).join("")}
        </div>
        <div class="char-bar-actions">
          <button data-action="build" class="btn primary" title="${t("Opens this character's calculations (the build)")}">${t("View build")}</button>
          ${c.source === "pob" ? "" : `<button data-action="reimport" class="btn">${t("Update from GGG")}</button>`}
          <button data-action="relink" class="btn" title="${t("Links the items/passives to the game data again (after updating the Admin)")}">${t("Relink")}</button>
          <button data-action="delete" class="btn">${t("Delete local")}</button>
        </div>
      </div>
      <div style="display:flex; gap:20px; align-items:flex-start;">
        <div style="flex:1; min-width:0;">${body}</div>
        ${upgradePanel}
      </div>`;
    if (activeTab === "passives") mountTree(c);
    const panelEl = detailBox.querySelector("#detail-panel");
    if (panelEl) {
      if (activeTab === "overview") renderOverviewPanel(panelEl, c.name, { nav });
      else if (activeTab === "gems") renderGemsPanel(panelEl, saved, { game, nav });
      else renderItemsPanel(panelEl, saved, { game, weaponSet, nav }); // "items"
    }
    // Painel de upgrades: carregar tabs da stash (lazy, uma vez) e renderizar.
    if (activeTab === "items") {
      const panel = detailBox.querySelector("#upgrades-panel");
      if (panel) {
        renderUpgradePanel(panel); // estado inicial (pode ser "loading tabs")
        loadUpgradeTabs();         // async; re-renderiza quando acabar
      }
    }
  }

  // ---- Power Report (v1) ----
  // Opções = stats que o scan em background já tem; a lista mostra os melhores
  // nós (ganho, ganho por ponto ≈ ganho/distância) e os alocados mais valiosos.
  let powerTimer = 0;
  let lastPowerStats = "";
  function refreshPower(progress) {
    clearTimeout(powerTimer);
    powerTimer = setTimeout(() => {
      if (!treeView) return;
      const sel = detailBox.querySelector("#tree-power");
      if (!sel) return;
      const stats = treeView.powerStats();
      const sig = stats.map((x) => x.stat).join(",");
      if (sig !== lastPowerStats) {
        lastPowerStats = sig;
        const cur = sel.value;
        sel.innerHTML = `<option value="">${t("off")}</option>` + stats.map((x) => `<option value="${esc(x.stat)}">${esc(x.label)}</option>`).join("");
        sel.value = stats.some((x) => x.stat === cur) ? cur : "";
      }
      renderPowerList(progress);
    }, progress?.finished ? 0 : 400);
  }
  function renderPowerList(progress) {
    const box = detailBox.querySelector("#tree-power-list");
    const stat = detailBox.querySelector("#tree-power")?.value;
    if (!box) return;
    if (!stat || !treeView) {
      box.style.display = "none";
      return;
    }
    box.style.display = "";
    const num = (v) => (Math.abs(v) >= 100 ? Math.round(v) : Math.round(v * 10) / 10).toLocaleString("pt-PT");
    const { best, perPoint, allocated } = treeView.topNodes(stat, 10);
    const rows = (list, kind) =>
      list.length
        ? list
            .map(
              (r) => `<div class="pw-row" data-node="${r.id}" title="${t("Centre in the tree")}"><span class="pw-name ${r.type}">${esc(r.name)}</span><span class="pw-val${r.alloc ? " loss" : ""}">${kind === "pt" ? `${num(r.perPt)}/pt` : `${r.alloc ? "−" : "+"}${num(r.power)}`}</span>${kind === "pt" ? `<span class="pw-dist">${t("{n} pts", { n: r.dist })}</span>` : r.dist ? `<span class="pw-dist">${t("{n} pts", { n: r.dist })}</span>` : ""}</div>`,
            )
            .join("")
        : `<div class="pw-empty">—</div>`;
    box.innerHTML = `
      ${progress && !progress.finished ? `<div class="pw-progress">${t("computing {done}/{total}…", progress)}</div>` : ""}
      <div class="pw-head">${t("Most gain")}</div>${rows(best, "best")}
      <div class="pw-head">${t("Per point")} <span title="${t("node gain ÷ points to get there (approximate: ignores what the path nodes give)")}">≈</span></div>${rows(perPoint, "pt")}
      <div class="pw-head">${t("Allocated worth the most")}</div>${rows(allocated, "alloc")}`;
  }

  async function mountTree(c) {
    const host = detailBox.querySelector("#tree-host");
    if (!host) return;
    const ruthless = !!c.ruthless;
    const key = `${game}:${ruthless}`;
    try {
      if (!treeCache.has(key)) treeCache.set(key, await invoke("get_passive_tree", { game, ruthless }));
      const tree = treeCache.get(key);
      if (!detailBox.contains(host)) return; // mudou de tab entretanto
      const p = c.passives ?? {};
      // Timeless Jewels: conversões calculadas no backend (falha não impede a árvore).
      let timeless = null, timelessNote = "";
      try {
        timeless = await invoke("get_character_timeless", { name: c.name });
        const warns = (timeless.jewels ?? []).filter((j) => j.warning).map((j) => `${j.item_name}: ${j.warning}`);
        if (warns.length) timelessNote = warns.join(" · ");
      } catch (err) {
        timelessNote = `Timeless Jewels: ${err}`;
        logError("characters.timeless", err);
      }
      if (!detailBox.contains(host)) return;
      treeView?.destroy();
      treeView = mountPassiveTree(host, tree, {
        hashes: p.hashes,
        set1: p.specialisations?.set1,
        set2: p.specialisations?.set2,
        masteryEffects: p.mastery_effects,
        ascendancy: c.class,
        alternateAscendancy: p.alternate_ascendancy,
        jewelData: p.jewel_data,
        jewels: c.jewels,
        hashesEx: p.hashes_ex,
        timeless,
        // Atributo escolhido nos nodes "+5 to any Attribute" (PoE2): a GGG dá
        // em `skill_overrides` (node_id → {name, stats}); pro tooltip mostrar a
        // escolha e não o node genérico.
        overrides: p.skill_overrides ?? {},
      }, game, {
        // Contribuição % de um nó alocado (item 4): mesmo override-diff dos
        // items, agora owner = ("node", node_id).
        // Diff de alocar (`add`) / tirar (`remove`) um conjunto de nós — o nó
        // em si ou o caminho todo (addNodes/removeNodes do PoB).
        // Motor PoB2 embutido (exato + ~12ms via getMiscCalculator); cai no
        // calc Rust antigo se falhar (sem pobCode, motor em boot, etc.).
        nodePower: async (add, remove) => {
          try {
            return await invoke("pob_node_power", { name: selected, add, remove, weaponSet });
          } catch (e) {
            console.warn("pob_node_power falhou, fallback node_power:", e);
            return invoke("node_power", { name: selected, add, remove, weaponSet });
          }
        },
        // F2: power de todos os nós em background; `onBatch` recebe os
        // resultados à medida que chegam. Devolve a função que cancela.
        nodePowerScan: (add, remove, onBatch) => {
          let scanId = null;
          const early = [];
          const unlisten = window.__TAURI__.event.listen("node-power-scan", (e) => {
            if (scanId === null) early.push(e.payload);
            else if (e.payload.scan === scanId) onBatch(e.payload);
          });
          let cancelled = false;
          const cancel = (id) => invoke("node_power_scan_cancel", { scan: id }).catch(() => {});
          // Motor PoB (pool) com fallback ao scan Rust antigo; ambos emitem o
          // mesmo evento e partilham o cancel (SCAN_GEN).
          invoke("pob_node_power_scan", { name: selected, add, remove, weaponSet })
            .catch((err) => {
              console.warn("pob_node_power_scan falhou, fallback:", err);
              return invoke("node_power_scan", { name: selected, add, remove, weaponSet });
            })
            .then((id) => {
              if (cancelled) return cancel(id);
              scanId = id;
              for (const p of early.splice(0)) if (p.scan === id) onBatch(p);
            })
            .catch((err) => logError("characters.node_power_scan", err));
          return () => {
            cancelled = true;
            if (scanId !== null && scanId >= 0) cancel(scanId);
            scanId = -1;
            unlisten.then((f) => f());
          };
        },
        onPower: (p) => refreshPower(p),
      });
      const jewelsInfo = (timeless?.jewels ?? []).filter((j) => j.jewel_type);
      if (jewelsInfo.length || timelessNote) {
        const info = document.createElement("p");
        info.style.cssText = "color:var(--text-dim); font-size:.8rem; margin:4px 0 0;";
        info.textContent =
          jewelsInfo.map((j) => `${j.item_name} (${j.conqueror} ${j.seed}): ${t("{n} nodes converted", { n: j.nodes_changed })}`).join(" · ") +
          (timelessNote ? ` — ${timelessNote}` : "");
        host.after(info);
      }
      // Dados offline (pacote) podem estar desatualizados — avisa.
      if (tree.source === "pack") {
        const warn = document.createElement("p");
        warn.style.cssText = "color:var(--warn); font-size:.8rem; margin:4px 0 0;";
        warn.textContent = t("Using offline data (exported pack), may be outdated — no connection to the Admin DB: {why}", { why: tree.fallback_reason ?? "?" });
        host.after(warn);
      }
      const search = detailBox.querySelector("#tree-search");
      const count = detailBox.querySelector("#tree-search-count");
      search?.addEventListener("input", () => {
        const n = treeView.search(search.value);
        count.textContent = search.value.trim() ? t("{n} nodes", { n }) : "";
      });
      lastPowerStats = "";
      const powerSel = detailBox.querySelector("#tree-power");
      powerSel?.addEventListener("change", () => {
        treeView?.setPowerStat(powerSel.value);
        renderPowerList();
      });
      detailBox.querySelector("#tree-power-list")?.addEventListener("click", (e) => {
        const row = e.target.closest("[data-node]");
        if (row) treeView?.focus(Number(row.dataset.node));
      });
    } catch (err) {
      host.innerHTML = `<p style="color:var(--bad);">${esc(String(err))}</p>`;
      logError("characters.tree", err);
    }
  }

  // Tooltip do item por baixo do rato; sem rato, a do item fixado (clique).
  function showTooltip(index) {
    const box = detailBox.querySelector("#chars-tooltip");
    const it = index === null ? null : itemRegistry[index];
    if (box && it) box.innerHTML = itemTooltipHtml(it, gemExtra(it));
  }
  detailBox.addEventListener("mouseover", (e) => {
    const el = e.target.closest("[data-item]");
    if (el) showTooltip(Number(el.dataset.item));
  });
  detailBox.addEventListener("mouseout", (e) => {
    const el = e.target.closest("[data-item]");
    if (el && !el.contains(e.relatedTarget) && pinnedItem !== null) showTooltip(pinnedItem);
  });

  // Tooltip flutuante (segue o rato) — usado nas skills (sem barra lateral).
  const floatTip = document.createElement("div");
  floatTip.className = "poe-float-tip";
  floatTip.style.display = "none";
  container.appendChild(floatTip);

  // Contribuição por fonte (item 4): quanto cada item dá ao DPS da skill de
  // referência (top por omissão) + defesas/recursos, via `source_contribution`
  // (base − sem a fonte, estilo hover verde/vermelho do PoB). Lazy + cache por
  // owner (`owner_type:owner_id`; item_id = `it.id` = `character_mod_lines`).
  const contribCache = new Map();
  // Runa/idol socketada: dono "rune" = "<item>|<socket>" (o backend tira as
  // linhas dela do item e mantém as das outras runas).
  const contribOwner = (it) =>
    it?.__hostId != null && it.socket != null
      ? ["rune", `${it.__hostId}|${it.socket}`]
      : it && it.id && rarityOf(it) !== "gem"
        ? ["item", String(it.id)]
        : it?.support && (it.typeLine || it.baseType)
          ? ["support", it.typeLine || it.baseType, it.id ?? null]
          : null;
  // Linhas da runa neste item (tooltip): o item da runa não traz mods.
  const runeCache = new Map();
  function runeExtra(it) {
    if (it?.__hostId == null) return null;
    const rune = it.typeLine || it.baseType;
    const key = `${it.__hostId}|${rune}`;
    const v = runeCache.get(key);
    if (v === undefined) {
      runeCache.set(key, null);
      invoke("rune_lines", { name: selected, itemId: it.__hostId, rune })
        .then((lines) => {
          runeCache.set(key, { lines: lines.map((l) => (l.bonded ? `Bonded: ${l.text}` : l.text)) });
          if (lastFloat?.it === it) renderFloat();
        })
        .catch((err) => logError("characters.rune_lines", err));
    }
    return v || null;
  }
  const contribHtml = (owner) => (owner ? contributionHtml(contribCache.get(`${owner[0]}:${owner[1]}`)) : "");
  let lastFloat = null;
  function renderFloat() {
    if (!lastFloat) {
      floatTip.style.display = "none";
      return;
    }
    const { it, x, y, owner } = lastFloat;
    // Upgrade da stash: tem __upgDeltas → tail com todos os deltas de comparação.
    // Cabeçalho diferente: "Se equipares ganhas:" (positivos) + "perdes:" (negativos).
    let tail = "";
    if (it?.__upgDeltas) {
      const gains = it.__upgDeltas.filter((d) => d.delta > 0);
      const losses = it.__upgDeltas.filter((d) => d.delta < 0);
      tail = contributionHtml(gains, t("If you equip this you gain:"));
      if (losses.length) tail += contributionHtml(losses, t("If you equip this you lose:"));
    } else {
      tail = contribHtml(owner);
    }
    // A comparação vai DENTRO da moldura (.poe-body), senão fica sem fundo.
    floatTip.innerHTML = itemTooltipHtml(it, { ...(gemExtra(it) ?? runeExtra(it) ?? {}), tail });
    floatTip.style.display = "block";
    placeTip(floatTip, x, y);
  }
  async function fetchContrib(owner, it) {
    const key = `${owner[0]}:${owner[1]}`;
    if (contribCache.has(key)) return;
    contribCache.set(key, "pending");
    try {
      // Motor PoB p/ items (via slot) e supports (por nome, enquadramento
      // "remover" = delta negativo); cai no calc antigo p/ o resto (runa, etc.).
      let deltas;
      if (owner[0] === "support") {
        try {
          deltas = await invoke("pob_source_contribution", {
            name: selected, ownerType: "support", supportName: owner[1], weaponSet,
          });
        } catch (e) {
          console.warn("pob_source_contribution (support) falhou:", e);
        }
      } else if (owner[0] === "item" && it?.inventoryId) {
        try {
          deltas = await invoke("pob_source_contribution", {
            name: selected, ownerType: "item", ownerId: owner[1],
            slot: it.inventoryId, slotX: it.x ?? null, weaponSet,
          });
        } catch (e) {
          console.warn("pob_source_contribution (item) fallback:", e);
        }
      }
      // Cai no calc Rust se o motor PoB falhou (não-array) OU devolveu vazio
      // (ex. support numa skill que não é a main → o Rust usa a skill de topo).
      if (!Array.isArray(deltas) || deltas.length === 0) {
        // Support: o Rust exclui pelo item_id da gem (owner[2]), não pelo nome.
        const ownerId = owner[0] === "support" ? (owner[2] ?? owner[1]) : owner[1];
        deltas = await invoke("source_contribution", { name: selected, ownerType: owner[0], ownerId, weaponSet });
      }
      contribCache.set(key, deltas);
    } catch (err) {
      contribCache.set(key, []);
      logError("characters.contrib", err);
    }
    if (lastFloat?.owner && `${lastFloat.owner[0]}:${lastFloat.owner[1]}` === key) renderFloat();
  }
  detailBox.addEventListener("mousemove", (e) => {
    if (activeTab === "passives") {
      lastFloat = null;
      floatTip.style.display = "none";
      return;
    }
    const el = e.target.closest("[data-item]");
    const it = el ? itemRegistry[Number(el.dataset.item)] : null;
    if (!it) {
      lastFloat = null;
      floatTip.style.display = "none";
      return;
    }
    const owner = contribOwner(it);
    lastFloat = { it, x: e.clientX, y: e.clientY, owner };
    renderFloat();
    if (owner) fetchContrib(owner, it);
  });
  detailBox.addEventListener("mouseleave", () => {
    lastFloat = null;
    floatTip.style.display = "none";
  });

  async function importAndShow(name) {
    setStatus(t("importing {name} from GGG...", { name }));
    try {
      const saved = await invoke("import_character", { name });
      const entry = characters.find((c) => c.name === name);
      if (entry) entry.imported_at = saved.imported_at;
      renderList();
      showSaved(saved);
      if (saved.link_error) setStatus(t("{name} imported, but not linked to the game data (the Calculator needs it): {err}", { name, err: saved.link_error }), true);
      else setStatus(t("{name} imported and linked", { name }));
    } catch (err) {
      setStatus(t("import error: {err}", { err }), true);
      logError("characters.import", err);
    }
  }

  container.querySelector("#pob-import-btn").addEventListener("click", async () => {
    const code = container.querySelector("#pob-code").value.trim();
    const name = container.querySelector("#pob-name").value.trim();
    if (!code) return setStatus(t("paste the PoB build code"), true);
    if (!name) return setStatus(t("give the build a name"), true);
    setStatus(t("importing {name} from PoB...", { name }));
    try {
      const r = await invoke("import_pob_build", { code, name });
      if (r.game !== game) {
        setStatus(t("{name} imported as a {game} build — switch the game in Settings to see it.", { name, game: r.game === "poe2" ? "PoE2" : "PoE1" }));
        return;
      }
      if (!characters.some((c) => c.name === name)) {
        characters.push({ name, class: r.saved.data.class, level: r.saved.data.level, league: "PoB", imported_at: r.saved.imported_at });
      }
      selected = name;
      renderList();
      currentSaved = r.saved;
      setView("detail");
      renderDetail(r.saved);
      container.querySelector("#pob-import").open = false;
      const extra = r.notes.length ? ` ${t("Warnings: {list}", { list: r.notes.join("; ") })}` : "";
      if (r.saved.link_error) setStatus(t("{name} imported, but not linked to the game data: {err}", { name, err: r.saved.link_error }), true);
      else setStatus(t("{name} imported from PoB and linked.", { name }) + extra);
    } catch (err) {
      setStatus(t("PoB import error: {err}", { err }), true);
      logError("characters.import_pob", err);
    }
  });

  // Mostra a personagem carregada: resumo no picker, ou vista completa se já
  // estamos nela (reimport). Entrar na vista completa é o botão "Abrir".
  function showSaved(saved) {
    currentSaved = saved;
    if (view === "detail") renderDetail(saved);
    else renderSummary(saved);
  }

  function openDetail() {
    if (!currentSaved) return;
    setView("detail");
    renderDetail(currentSaved);
  }

  async function select(name, enter = false) {
    selected = name;
    renderList();
    try {
      const saved = await invoke("get_saved_character", { name });
      if (saved) showSaved(saved);
      else await importAndShow(name);
      if (enter) openDetail();
    } catch (err) {
      setStatus(t("error: {err}", { err }), true);
      logError("characters.select", err);
    }
  }

  listBox.addEventListener("click", (e) => {
    if (e.target.closest('[data-action="toggle-all"]')) {
      showAllChars = !showAllChars;
      renderList();
      return;
    }
    const btn = e.target.closest("button[data-name]");
    if (btn) select(btn.dataset.name);
  });

  searchInput.addEventListener("input", () => {
    query = searchInput.value.trim();
    renderList();
  });

  summaryBox.addEventListener("click", (e) => {
    if (e.target.closest('[data-action="open"]')) openDetail();
    else if (e.target.closest('[data-action="build"]') && selected) nav?.open("calculator", selected);
  });

  detailBox.addEventListener("click", async (e) => {
    const itemEl = e.target.closest("[data-item]");
    if (itemEl) {
      detailBox.querySelectorAll(".selected").forEach((el) => el.classList.remove("selected"));
      itemEl.classList.add("selected");
      pinnedItem = Number(itemEl.dataset.item);
      showTooltip(pinnedItem);
      return;
    }
    const btn = e.target.closest("button");
    if (!btn || !selected) return;
    if (btn.dataset.tab) {
      activeTab = btn.dataset.tab;
      if (currentSaved) renderDetail(currentSaved);
    } else if (btn.dataset.action === "back-picker") {
      setView("picker");
    } else if (btn.dataset.action === "build") {
      nav?.open("calculator", selected);
    } else if (btn.dataset.action === "tree-fit") {
      treeView?.fit();
    } else if (btn.dataset.swap) {
      weaponSet = Number(btn.dataset.swap);
      if (currentSaved) renderDetail(currentSaved);
    } else if (btn.dataset.action === "reimport") {
      importAndShow(selected);
    } else if (btn.dataset.action === "relink") {
      // Tabelas ligadas pra Calculator (account/character_link.rs).
      try {
        setStatus(t("linking to the game data..."));
        const r = await invoke("relink_character", { name: selected });
        const pct = (a, b) => (b ? Math.round((100 * a) / b) : 0);
        setStatus(
          t("linked: {a}/{b} lines with stat line ({p}%), {c}/{d} item lines with an identified mod ({q}%), {g}/{gt} gems, {n}/{nt} passives", {
            a: r.lines_with_stat, b: r.lines, p: pct(r.lines_with_stat, r.lines),
            c: r.lines_with_mod, d: r.item_lines, q: pct(r.lines_with_mod, r.item_lines),
            g: r.skills - r.skills_unknown, gt: r.skills, n: r.passives - r.passives_unknown, nt: r.passives,
          })
        );
      } catch (err) {
        setStatus(t("link error: {err}", { err }), true);
        logError("characters.relink", err);
      }
    } else if (btn.dataset.action === "delete") {
      try {
        await invoke("delete_saved_character", { name: selected });
        selected = null;
        currentSaved = null;
        summaryBox.innerHTML = "";
        setView("picker");
        await loadSaved();
      } catch (err) {
        setStatus(t("delete error: {err}", { err }), true);
        logError("characters.delete", err);
      }
    }
  });

  // Picker mostra SÓ as já importadas (pedido do user 2026-10-31). Importar
  // novas é explícito: "Importar da conta" (modal) ou "Importar do PoB".
  async function loadSaved() {
    try {
      characters = await invoke("list_saved_characters");
      renderList();
    } catch (err) {
      setStatus(t("error reading saved characters: {err}", { err }), true);
      logError("characters.list_saved", err);
    }
  }

  // Modal: lista as personagens da conta GGG (faz login se preciso) e deixa
  // importar as que faltam. A ligação/estado da conta vive nas Settings.
  async function openAccountImportModal() {
    const wrap = document.createElement("div");
    wrap.className = "modal-backdrop";
    wrap.innerHTML = `
      <div class="modal" role="dialog" aria-label="${t("Import from account")}">
        <div class="modal-head"><strong>${t("Import from account")}</strong><button class="modal-x" data-close>✕</button></div>
        <div class="modal-body"><p class="status" id="acc-status">${t("checking account...")}</p><div id="acc-list" class="chars-pick-grid"></div></div>
      </div>`;
    container.appendChild(wrap);
    const close = () => wrap.remove();
    const accStatus = wrap.querySelector("#acc-status");
    const accList = wrap.querySelector("#acc-list");
    wrap.addEventListener("click", (e) => {
      if (e.target === wrap || e.target.closest("[data-close]")) close();
    });

    let profile = null;
    try {
      profile = await invoke("account_status");
      if (!profile) {
        accStatus.textContent = t("opening the browser to authorise (up to 2 min)...");
        profile = await invoke("account_login");
      }
    } catch (err) {
      accStatus.textContent = t("account error: {err} — connect the account in Settings.", { err });
      accStatus.className = "status bad";
      logError("characters.account", err);
      return;
    }

    try {
      const list = await invoke("list_account_characters");
      list.sort((a, b) => Number(b.current) - Number(a.current) || b.level - a.level);
      const savedNames = new Set(characters.map((c) => c.name));
      accStatus.textContent = `${esc(profile.name)} · ${game === "poe2" ? "PoE2" : "PoE1"} — ${t("{n} in the account", { n: list.length })}`;
      accList.innerHTML = list
        .map((c) => {
          const done = savedNames.has(c.name);
          return `<button class="char-card" data-import="${esc(c.name)}" ${done ? "disabled" : ""}>
            ${classIcon(c, classArtUrl(c))}
            <div class="char-card-main">
              <div style="font-weight:600;">${esc(c.name)}${c.current ? " ●" : ""}</div>
              <div style="color:var(--text-dim); font-size:.75rem;">${t("lvl {n}", { n: c.level })} ${esc(c.class)}</div>
              <div style="color:var(--text-dim); font-size:.7rem;">${done ? t("already imported") : t("click to import")}</div>
            </div>
          </button>`;
        })
        .join("");
    } catch (err) {
      accStatus.textContent = t("list error: {err}", { err });
      accStatus.className = "status bad";
      logError("characters.account_list", err);
      return;
    }

    accList.addEventListener("click", async (e) => {
      const btn = e.target.closest("button[data-import]");
      if (!btn || btn.disabled) return;
      const name = btn.dataset.import;
      btn.disabled = true;
      accStatus.textContent = t("importing {name}...", { name });
      accStatus.className = "status";
      try {
        await invoke("import_character", { name });
        await loadSaved();
        btn.querySelector(".char-card-main div:last-child").textContent = "importada ✓";
        accStatus.textContent = t("{name} imported", { name });
      } catch (err) {
        btn.disabled = false;
        accStatus.textContent = t("error: {err}", { err });
        accStatus.className = "status bad";
        logError("characters.import_account", err);
      }
    });
  }

  container.querySelector("#import-account-btn").addEventListener("click", openAccountImportModal);

  (async () => {
    try {
      game = (await invoke("get_settings")).game ?? "poe1";
      artGame = game;
    } catch (err) {
      logError("characters.settings", err);
    }
    await loadSaved();
  })();
}
