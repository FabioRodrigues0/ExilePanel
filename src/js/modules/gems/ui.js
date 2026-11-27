// Screen "Gems" (2026-11-24) — as skills da personagem em pilha de cards, ao
// estilo dos socket groups do jogo / PoB: skill principal em cima (ícone
// grande + nome + nível/qualidade) e TODOS os supports numa só linha de
// ícones pequenos, SEM nome (como no jogo). Clicar no card abre o Calculator
// (os "damage calculations" da build). Lê só o snapshot da personagem — o
// cálculo em si vive no Calculator.
import { esc, rarityOf, propValue } from "../../poe-item.js";
import { spriteBase } from "../../class-icon.js";
import { t } from "../../i18n.js";

// Ícone de gem: `icon` já é URL (GGG) → usa tal e qual; se for caminho PoB
// (.dds) → poe2db webp; sem `icon` → arte da base (ficheiros do jogo) e, em
// último caso, monograma com as iniciais.
function gemIcoHtml(g, cls, game) {
  const ic = g.icon;
  let src = null;
  if (ic) {
    src = /^https?:\/\//.test(ic) ? ic : `https://cdn.poe2db.tw/image/${ic.replace(/\.dds$/i, ".webp")}`;
  }
  const base = g.baseType || g.typeLine;
  const art = base ? `${spriteBase()}item-art/${game}/${encodeURIComponent(base)}` : null;
  const name = g.typeLine || g.baseType || "?";
  const mono = name.split(/\s+/).map((w) => w[0]).join("").slice(0, 2).toUpperCase();
  if (src) {
    return `<span class="gem-ico ${cls} ${rarityOf(g)}"><img src="${esc(src)}" alt="" onerror="this.parentElement.classList.add('mono');this.parentElement.textContent='${esc(mono)}'" /></span>`;
  }
  if (art) {
    return `<span class="gem-ico ${cls} ${rarityOf(g)}"><img src="${esc(art)}" alt="" onerror="this.parentElement.classList.add('mono');this.parentElement.textContent='${esc(mono)}'" /></span>`;
  }
  return `<span class="gem-ico ${cls} mono ${rarityOf(g)}">${esc(mono)}</span>`;
}

function gemMeta(g) {
  const level = propValue(g, "Level");
  const quality = propValue(g, "Quality");
  return [level && t("lvl {n}", { n: level }), quality && `q ${quality}`, g.corrupted && "⊘"].filter(Boolean).join(" · ");
}

// Grupos de skills: PoE2 → cada `c.skills` traz os supports em `socketedItems`;
// PoE1 → gems nos sockets dos items, agrupadas pelo `group` do socket (links).
function skillGroups(c, game) {
  if (game === "poe2") {
    return (c.skills ?? []).map((s) => ({ gems: [{ ...s, support: !!s.support }, ...(s.socketedItems ?? [])] }));
  }
  const slotLabel = (it) => it.inventoryId ?? "?";
  const sorted = [...(c.equipment ?? [])];
  const groups = [];
  for (const it of sorted) {
    const gems = (it.socketedItems ?? []).filter((g) => rarityOf(g) === "gem");
    if (!gems.length) continue;
    const byGroup = new Map();
    for (const g of gems) {
      const group = it.sockets?.[g.socket]?.group ?? 0;
      if (!byGroup.has(group)) byGroup.set(group, []);
      byGroup.get(group).push(g);
    }
    for (const [, list] of byGroup) groups.push({ host: slotLabel(it), gems: list });
  }
  return groups;
}

function cardHtml(group, game) {
  const mains = group.gems.filter((g) => !g.support);
  const supports = group.gems.filter((g) => g.support);
  const main = mains[0];
  // Skills ativas extra (raro) entram na linha de baixo como ícones também.
  const extras = mains.slice(1);
  const strip = [...extras, ...supports];
  if (!main) return "";
  const meta = gemMeta(main);
  return `<div class="gem-card" tabindex="0" role="button">
    <div class="gem-main">
      ${gemIcoHtml(main, "big", game)}
      <div class="gem-main-txt">
        <div class="nm">${esc(main.typeLine || main.baseType || "?")}</div>
        ${meta ? `<div class="meta">${esc(meta)}</div>` : ""}
      </div>
    </div>
    ${strip.length ? `<div class="gem-supports">${strip
      .map((g) => gemIcoHtml(g, g.support ? "sm" : "sm active", game).replace('class="gem-ico', `title="${esc((g.typeLine || g.baseType || "") + gemMetaTitle(g))}" class="gem-ico`))
      .join("")}</div>` : ""}
  </div>`;
}
function gemMetaTitle(g) {
  const m = gemMeta(g);
  return m ? ` (${m})` : "";
}

function injectStyle() {
  if (document.getElementById("gems-style")) return;
  const s = document.createElement("style");
  s.id = "gems-style";
  s.textContent = `
  .gems-panel { display:grid; grid-template-columns:repeat(auto-fill, minmax(260px, 1fr)); gap:10px; align-content:start; }
  .gem-card { background:var(--surface); border:1px solid var(--border-subtle); border-radius:8px; padding:10px 12px; cursor:pointer; transition:border-color .12s, background .12s; }
  .gem-card:hover, .gem-card:focus-visible { border-color:var(--c-currency, #c8aa6e); background:var(--surface-hover, var(--bg)); outline:none; }
  .gem-main { display:flex; align-items:center; gap:10px; }
  .gem-main-txt { min-width:0; }
  .gem-main-txt .nm { font-family:var(--font-display, inherit); font-size:.98rem; color:var(--text); white-space:nowrap; overflow:hidden; text-overflow:ellipsis; }
  .gem-main-txt .meta { font-size:.72rem; color:var(--text-dim); margin-top:1px; }
  .gem-supports { display:flex; flex-wrap:wrap; gap:4px; margin-top:9px; padding-top:9px; border-top:1px solid var(--border-subtle); }
  .gem-ico { display:inline-flex; align-items:center; justify-content:center; border-radius:5px; overflow:hidden; background:var(--bg); border:1px solid var(--border-subtle); flex:0 0 auto; }
  .gem-ico img { width:100%; height:100%; object-fit:contain; display:block; }
  .gem-ico.big { width:46px; height:46px; }
  .gem-ico.sm { width:28px; height:28px; }
  .gem-ico.sm.active { border-color:var(--c-currency, #c8aa6e); }
  .gem-ico.mono { font-size:.7rem; font-weight:600; color:var(--text-dim); }
  .gem-ico.big.mono { font-size:1rem; }
  .gems-empty { color:var(--text-dim); font-size:.88rem; }
  .gems-hint { color:var(--text-dim); font-size:.76rem; margin:0 0 8px; }
  `;
  document.head.appendChild(s);
}

export function renderGemsPanel(container, saved, { game, nav } = {}) {
  injectStyle();
  const c = saved?.data ?? saved;
  const groups = skillGroups(c, game).filter((g) => g.gems?.length);
  if (!groups.length) {
    container.innerHTML = `<p class="gems-empty">${t("No skills imported.")}</p>`;
    return;
  }
  container.innerHTML = `
    <p class="gems-hint">${t("Click a skill to open its damage calculations.")}</p>
    <div class="gems-panel">${groups.map((g) => cardHtml(g, game)).join("")}</div>`;
  container.querySelectorAll(".gem-card").forEach((card) => {
    const go = () => nav?.open("calculator", c.name);
    card.addEventListener("click", go);
    card.addEventListener("keydown", (e) => { if (e.key === "Enter" || e.key === " ") { e.preventDefault(); go(); } });
  });
}
