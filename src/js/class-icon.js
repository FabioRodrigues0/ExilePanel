// Ícone de classe/ascendência, partilhado pela tab Personagens e o Dashboard.
// A arte real é o crop `asset:Classes<Nome>` do atlas da passive tree, extraído
// pelo Admin para `tree_sprites` e servido por gamedata:// (ver
// reference_class_icon). Cai numa letra tintada pelo atributo quando a arte
// não existe/não carrega.
import { esc } from "./poe-item.js";

// Nome da classe/ascendência -> atributo principal (cor do tile de fallback).
const CLASS_ATTR = {
  warrior: "str", titan: "str", warbringer: "str", marauder: "str", juggernaut: "str", berserker: "str", chieftain: "str", smith: "str", warden: "str",
  ranger: "dex", deadeye: "dex", pathfinder: "dex", huntress: "dex", amazon: "dex", ritualist: "dex", gladiator: "dex", raider: "dex", assassin: "dex",
  witch: "int", sorceress: "int", infernalist: "int", "blood mage": "int", lich: "int", oracle: "int", occultist: "int", necromancer: "int", elementalist: "int", chronomancer: "int", stormweaver: "int", liche: "int",
  monk: "dex", invoker: "dex", acolyte: "int",
  mercenary: "str", gemling: "int", witchhunter: "str", tactician: "str", trickster: "dex",
  druid: "str", templar: "str", shadow: "dex", scion: "int", duelist: "str",
};
export function classAttr(cls) {
  const s = (cls || "").toLowerCase();
  for (const k in CLASS_ATTR) if (s.includes(k)) return CLASS_ATTR[k];
  return "";
}
export function classInit(cls) {
  return (cls || "?").split(/\s+/).map((w) => w[0]).join("").slice(0, 2).toUpperCase();
}

// Protocolo gamedata:// (igual ao da passive-tree-view).
export function spriteBase() {
  return /Windows|Android/.test(navigator.userAgent) ? "http://gamedata.localhost/" : "gamedata://localhost/";
}

// URL da arte da classe, dado o jogo + a fonte/versão da árvore (de
// get_passive_tree). `null` se não houver nome ou meta.
export function classArtUrl(c, game, source, version) {
  const name = (c.ascendancy || c.class || "").replace(/\s+/g, "");
  if (!name || !source || !version) return null;
  return `${spriteBase()}sprite/${source}/${game}/${version}/${encodeURIComponent(`asset:Classes${name}`)}`;
}

// Tile do ícone. `artUrl` (opcional) vai por cima da letra; onerror remove-a
// e a letra reaparece.
export function classIcon(c, artUrl) {
  const cls = c.ascendancy || c.class || "";
  const img = artUrl ? `<img src="${esc(artUrl)}" alt="" loading="lazy" onerror="this.remove()" />` : "";
  return `<span class="char-class-icon attr-${classAttr(cls)}" title="${esc(cls)}">${esc(classInit(cls))}${img}</span>`;
}
