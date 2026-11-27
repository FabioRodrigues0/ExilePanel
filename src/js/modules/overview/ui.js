// Tab Overview (2026-10-30) — resumo da build (skill principal + defesas +
// resistências), estilo painel Overview do PoB Redux. Lê o mesmo
// `calculate_character` do Calculator; só mostra KPIs, não edita config.
import { logError } from "../../log.js";
import { esc } from "../../poe-item.js";

const invoke = (...a) => window.__TAURI__.core.invoke(...a);
let lastCharacter = null;

const fmt = (v, d = 0) =>
  Number.isFinite(v) ? (Math.round(v * 10 ** d) / 10 ** d || 0).toLocaleString("pt-PT", { maximumFractionDigits: d }) : "—";
function fmtShort(v) {
  if (!Number.isFinite(v)) return "—";
  const a = Math.abs(v);
  if (a >= 1e9) return `${(v / 1e9).toFixed(a >= 1e10 ? 0 : 1)}B`;
  if (a >= 1e6) return `${(v / 1e6).toFixed(a >= 1e7 ? 0 : 1)}M`;
  if (a >= 1e3) return `${Math.round(v / 1e3)}k`;
  return fmt(v, 0);
}
const val = (r, k) => r.stats[k]?.value;

const SKILL_EL = { Fire: "fire", Cold: "cold", Lightning: "lightning", Chaos: "chaos", Physical: "phys" };
function skillElement(sk) {
  let best = null, bv = 0;
  for (const t of ["Chaos", "Fire", "Cold", "Lightning", "Physical"]) {
    const v = sk.stats[t]?.value;
    if (v != null && v > bv) { bv = v; best = t; }
  }
  return best ? SKILL_EL[best] : "";
}
function skillHeadline(sk) {
  const g = (k) => sk.stats[k]?.value;
  const avg = g("EffectiveAverageDamage") ?? g("AverageDamage");
  const comb = g("CombinedDPS");
  const eff = g("EffectiveDPS") ?? g("DPS");
  if (avg != null) return { val: avg, avg: true };
  if (comb != null) return { val: comb, avg: false };
  if (eff != null) return { val: eff, avg: false };
  return { val: null, avg: false };
}
function skillIcon(sk) {
  const el = skillElement(sk);
  const init = sk.name.split(/\s+/).map((w) => w[0]).join("").slice(0, 2).toUpperCase();
  const img = sk.icon ? `<img src="https://cdn.poe2db.tw/image/${esc(sk.icon.replace(/\.dds$/i, ".webp"))}" alt="" loading="lazy">` : "";
  return `<span class="calc-skill-icon${el ? ` el-${el}` : ""}">${esc(init)}${img}</span>`;
}

// Tile de KPI: rótulo colorido + valor grande (+ sub opcional).
function tile(cls, label, value, sub = "") {
  return `<div class="ov-tile ${cls}"><div class="k">${esc(label)}</div><div class="v">${value}</div>${sub ? `<div class="s">${sub}</div>` : ""}</div>`;
}
function resChip(r, key, label, cls) {
  const v = val(r, `${key}Resist`);
  const max = val(r, `${key}ResistMax`);
  if (v == null) return "";
  return `<div class="ov-res ${cls}"><span class="k">${esc(label)}</span><span class="v${v < 0 ? " neg" : ""}">${fmt(v)}%${max != null ? ` <small>/${fmt(max)}</small>` : ""}</span></div>`;
}

function dashboard(r) {
  // Skills de dano, maior primeiro; dedup pelo nome real (a mesma skill pode
  // vir de vários triggers — fica a maior). Mostra a skill, não o meta.
  const byName = new Map();
  for (const sk of r.skills) {
    const h = skillHeadline(sk);
    if (h.val == null) continue;
    const cur = byName.get(sk.name);
    if (!cur || h.val > cur.h.val) byName.set(sk.name, { sk, h });
  }
  const ranked = [...byName.values()].sort((a, b) => b.h.val - a.h.val);
  const top = ranked[0];
  const rest = ranked.slice(1, 5);
  const offense = top
    ? `<div class="ov-main">
        ${skillIcon(top.sk)}
        <div class="ov-main-info">
          <div class="ov-main-name">${esc(top.sk.name)}</div>
          <div class="ov-main-dps">${top.h.avg ? `<span class="avg">AVG</span>` : ""}<span class="n">${fmt(top.h.val)}</span><small>${top.h.avg ? "dano médio" : "DPS"}</small></div>
        </div>
      </div>
      ${rest.length ? `<div class="ov-rest">${rest.map((e) => `<div class="ov-rest-row">${skillIcon(e.sk)}<span class="nm">${esc(e.sk.name)}</span><span class="dp">${e.h.avg ? "AVG " : ""}${fmtShort(e.h.val)}</span></div>`).join("")}</div>` : ""}`
    : `<p class="calc-note">Sem skills de dano.</p>`;

  const def = [
    val(r, "Life") != null ? tile("life", "Vida", fmt(val(r, "Life")), val(r, "LifeReserved") > 0 && val(r, "LifeUnreserved") > 0 ? `${fmt(val(r, "LifeUnreserved"))} livre` : "") : "",
    val(r, "EnergyShield") ? tile("es", "Energy Shield", fmt(val(r, "EnergyShield"))) : "",
    val(r, "Mana") != null ? tile("mana", "Mana", fmt(val(r, "Mana")), val(r, "ManaRegen") ? `${fmt(val(r, "ManaRegen"), 1)}/s regen` : "") : "",
    val(r, "Spirit") ? tile("spirit", "Spirit", fmt(val(r, "Spirit")), val(r, "SpiritReserved") > 0 && val(r, "SpiritUnreserved") > 0 ? `${fmt(val(r, "SpiritUnreserved"))} livre` : "") : "",
    val(r, "Ward") ? tile("ward", "Ward", fmt(val(r, "Ward"))) : "",
    val(r, "Armour") != null ? tile("armour", "Armour", fmt(val(r, "Armour"))) : "",
    val(r, "Evasion") != null ? tile("evasion", "Evasion", fmt(val(r, "Evasion"))) : "",
    val(r, "Block") ? tile("block", "Block", `${fmt(val(r, "Block"))}%`) : "",
  ].filter(Boolean).join("");

  const resists = ["Fire,Fogo,fire", "Cold,Frio,cold", "Lightning,Raio,lightning", "Chaos,Chaos,chaos"]
    .map((s) => { const [k, l, c] = s.split(","); return resChip(r, k, l, c); })
    .join("");

  // Linha de stats ofensivos — só os que o cálculo trouxer (guarda por chave).
  const offStats = [
    ["CritChance", "Crít", (v) => `${fmt(v, 2)}%`],
    ["CritMultiplier", "Multi. crít", (v) => `${fmt(v)}%`],
    ["Speed", "Velocidade", (v) => `${fmt(v, 2)}/s`],
    ["AttackRate", "Ataque", (v) => `${fmt(v, 2)}/s`],
    ["CastRate", "Conjuração", (v) => `${fmt(v, 2)}/s`],
    ["HitRate", "Golpes/s", (v) => `${fmt(v, 2)}/s`],
    ["Accuracy", "Precisão", (v) => fmt(v)],
  ]
    .map(([k, l, f]) => { const x = val(r, k); return x != null ? `<div class="ov-ostat"><span class="k">${esc(l)}</span><span class="v">${f(x)}</span></div>` : ""; })
    .filter(Boolean)
    .join("");

  // EHP / max-hit se existirem.
  const survive = [
    val(r, "TotalEHP") != null ? tile("ehp", "EHP", fmtShort(val(r, "TotalEHP"))) : "",
    val(r, "LifeRegen") ? tile("life", "Regen vida", `${fmt(val(r, "LifeRegen"), 1)}/s`) : "",
  ].filter(Boolean).join("");

  if (!document.getElementById("overview-extra")) {
    const s = document.createElement("style");
    s.id = "overview-extra";
    s.textContent = `.ov-ostats{display:flex;flex-wrap:wrap;gap:6px;margin-top:8px}
    .ov-ostat{display:flex;flex-direction:column;background:var(--surface,#1a1a1a);border:1px solid var(--border-subtle);border-radius:6px;padding:4px 9px;min-width:70px}
    .ov-ostat .k{font-size:.66rem;color:var(--text-dim);text-transform:uppercase;letter-spacing:.03em}
    .ov-ostat .v{font-size:.92rem;color:var(--text);font-variant-numeric:tabular-nums}`;
    document.head.appendChild(s);
  }

  return `
    <div class="ov-sec">Ofensa</div>
    <div class="ov-offense">${offense}</div>
    ${offStats ? `<div class="ov-ostats">${offStats}</div>` : ""}
    <div class="ov-sec">Defesa</div>
    <div class="ov-grid">${def}${survive}</div>
    <div class="ov-sec">Resistências</div>
    <div class="ov-resists">${resists}</div>`;
}

// Painel reutilizável — usado embutido na tab da personagem (sem dropdown).
// Calcula `charName` e mostra cabeçalho (classe · nível) + o resumo.
export async function renderOverviewPanel(container, charName, { nav } = {}) {
  if (!charName) { container.innerHTML = ""; return; }
  lastCharacter = charName;
  container.innerHTML = `<div class="ov"><div class="ov-body"><p class="calc-note">a calcular…</p></div></div>`;
  const body = container.querySelector(".ov-body");
  try {
    const r = await invoke("calculate_character", { name: charName, weaponSet: 1 });
    body.innerHTML = dashboard(r);
  } catch (err) {
    body.innerHTML = `<p class="calc-note" style="color:var(--bad);">${esc(String(err))}</p>`;
    logError("overview.panel", err);
  }
}

export function renderOverview(container) {
  container.innerHTML = `
    <div class="ov">
      <div class="ov-toolbar">
        <select class="ov-pick"></select>
        <span class="ov-status"></span>
      </div>
      <div class="ov-body"></div>
    </div>`;
  const select = container.querySelector(".ov-pick");
  const status = container.querySelector(".ov-status");
  const body = container.querySelector(".ov-body");

  async function calculate() {
    const name = select.value;
    if (!name) { body.innerHTML = ""; return; }
    lastCharacter = name;
    status.textContent = "a calcular...";
    try {
      const r = await invoke("calculate_character", { name, weaponSet: 1 });
      status.textContent = `${esc(r.class ?? "")}${r.level ? ` · nv ${r.level}` : ""}`;
      body.innerHTML = dashboard(r);
    } catch (err) {
      body.innerHTML = `<p class="calc-note" style="color:var(--bad);">${esc(String(err))}</p>`;
      status.textContent = "";
      logError("overview.calculate", err);
    }
  }

  async function load() {
    try {
      const list = await invoke("list_saved_characters");
      if (!list.length) {
        select.innerHTML = `<option value="">sem personagens importadas</option>`;
        body.innerHTML = `<p class="calc-note">Importa uma personagem na tab Personagens.</p>`;
        return;
      }
      const pick = lastCharacter && list.some((c) => c.name === lastCharacter) ? lastCharacter : list[0].name;
      select.innerHTML = list.map((c) => `<option value="${esc(c.name)}" ${c.name === pick ? "selected" : ""}>${esc(c.name)} · nv ${c.level} ${esc(c.class)}</option>`).join("");
      calculate();
    } catch (err) {
      select.innerHTML = `<option value="">erro: ${esc(String(err))}</option>`;
      logError("overview.list", err);
    }
  }

  select.addEventListener("change", calculate);
  load();
}
