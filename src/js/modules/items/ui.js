// Screen "Items" (2026-11-24) — o boneco de equipamento + lista legível dos
// nomes dos items (estilo PoB Redux). Portado do antigo tab Equipamento da
// tab Personagens, sem o tooltip/pin (fica simples; o detalhe do item vê-se
// no jogo/PoB). Troca de armas I/II re-renderiza.
import { esc, rarityOf, socketsHtml } from "../../poe-item.js";
import { spriteBase } from "../../class-icon.js";
import { t } from "../../i18n.js";

const SLOT_LABELS = {
  Weapon: "Weapon", Offhand: "Offhand", Weapon2: "Weapon (swap)", Offhand2: "Offhand (swap)",
  Helm: "Helmet", BodyArmour: "Body armour", Gloves: "Gloves", Boots: "Boots", Amulet: "Amulet",
  Ring: "Left ring", Ring2: "Right ring", Ring3: "Ring 3", Belt: "Belt", Flask: "Flask", Charm: "Charm",
  Trinket: "Trinket", BrequelGrafts: "Graft", PassiveJewels: "Jewel",
};
const SLOT_ORDER = Object.keys(SLOT_LABELS);
const DOLL = {
  Weapon: [1, 1, 2, 4], Offhand: [7, 1, 2, 4], Helm: [4, 1, 2, 2], Amulet: [6, 2, 1, 1],
  BodyArmour: [4, 3, 2, 3], Ring: [3, 4, 1, 1], Ring2: [6, 4, 1, 1], Ring3: [3, 3, 1, 1],
  Gloves: [2, 6, 2, 2], Belt: [4, 6, 2, 1], Boots: [6, 6, 2, 2],
};
const FLASK_ROW = 8;
let artGame = "poe2";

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
function itemArtUrl(base) {
  return `${spriteBase()}item-art/${artGame}/${encodeURIComponent(base)}`;
}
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
  return `<div class="poe-slot ${rarityOf(it)}${it.icon ? "" : " no-art"}" style="${pos}">
    ${slotInner(it, w * h > 1)}${socketsHtml(it)}</div>`;
}
function equipListHtml(groups) {
  return `<div class="equip-list">${groups
    .filter(([, items]) => items.length)
    .map(
      ([title, items]) => `<div class="equip-list-group">${esc(title)}</div>${items
        .map(
          (it) => `<div class="equip-row ${rarityOf(it)}"><span class="equip-slot">${esc(it.__host ?? slotLabel(it))}</span><span class="equip-name">${esc(it.name || it.typeLine || it.baseType || "?")}</span>${it.name && (it.typeLine || it.baseType) ? `<span class="equip-base">${esc(it.typeLine || it.baseType)}</span>` : ""}</div>`,
        )
        .join("")}`,
    )
    .join("")}</div>`;
}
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

  const placed = new Set(["Weapon", "Offhand", "Weapon2", "Offhand2", "Flask", "Charm", ...Object.keys(DOLL)]);
  const extra = sortedEquipment(eq.filter((it) => !placed.has(it.inventoryId)));
  const jewels = c.jewels ?? [];
  const abyss = eq.flatMap((it) => (it.socketedItems ?? []).filter((g) => rarityOf(g) !== "gem").map((g) => ({ ...g, __host: slotLabel(it), __hostId: it.id })));
  const strip = (title, items) =>
    items.length
      ? `<div style="margin-top:14px;"><div style="color:var(--fg-2); font-family:var(--font-display); margin-bottom:6px;">${title} (${items.length})</div>
         <div style="display:flex; flex-wrap:wrap; gap:4px;">${items
           .map((it) => `<div class="poe-slot ${rarityOf(it)}${it.icon ? "" : " no-art"}" style="width:46px; height:46px;">${slotInner(it, false)}</div>`)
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
function swapHtml(c, weaponSet) {
  const eq = c.equipment ?? [];
  if (!eq.some((it) => it.inventoryId === "Weapon2" || it.inventoryId === "Offhand2")) return "";
  const swap = weaponSet === 2;
  return `<div class="poe-swap" title="${t("Weapon set")}"><button data-iswap="1" class="${swap ? "" : "active"}">I</button><button data-iswap="2" class="${swap ? "active" : ""}">II</button></div>`;
}

function injectStyle() {
  if (document.getElementById("items-style")) return;
  const s = document.createElement("style");
  s.id = "items-style";
  s.textContent = `
  .items-panel .items-bar { display:flex; align-items:center; gap:10px; margin-bottom:10px; }
  .items-panel .items-bar .ttl { font-family:var(--font-display, inherit); color:var(--text); }
  `;
  document.head.appendChild(s);
}

export function renderItemsPanel(container, saved, { game, weaponSet, nav } = {}) {
  injectStyle();
  const c = saved?.data ?? saved;
  if (game) artGame = game;
  let ws = weaponSet || 1;
  if (!c.equipment?.length) {
    container.innerHTML = `<p style="color:var(--text-dim); font-size:.88rem;">${t("No equipment.")}</p>`;
    return;
  }
  function draw() {
    container.innerHTML = `<div class="items-panel">
      <div class="items-bar">${swapHtml(c, ws) || `<span class="ttl">${t("Equipment")}</span>`}</div>
      ${renderEquipment(c, ws)}
    </div>`;
    container.querySelectorAll("[data-iswap]").forEach((b) =>
      b.addEventListener("click", (e) => { e.stopPropagation(); ws = Number(b.dataset.iswap); draw(); }));
  }
  draw();
}
