// Janela separada, mostrada automaticamente pelo clipboard watcher (ver
// price_check::start_clipboard_watcher) — sem precisar de alt-tab pra ver a
// main window (ver SPEC.md M5).
import { logError } from "../../log.js";

const box = document.getElementById("quick-check-box");
const priceBox = document.createElement("div");
priceBox.id = "quick-check-price";
priceBox.style.display = "none";
box.after(priceBox);

// Ponto 2: caixa do delta vs o item equipado na build aberta (verde/vermelho),
// entre o item e o preço. Preenchida pelo evento build-delta (só chega quando
// há uma build aberta na tab Build).
const deltaBox = document.createElement("div");
deltaBox.id = "quick-check-delta";
deltaBox.style.cssText =
  "background:#060606;border:2px solid #5a4a2e;border-radius:3px;padding:8px 10px;margin-top:8px;font-size:0.8rem;color:#cfc6b0;display:none;";
box.after(deltaBox);

// Rótulos curtos pros stats mais comuns (a overlay não importa o poe-item.js
// da main window); o resto mostra o nome cru.
const DELTA_LABELS = {
  CombinedDPS: "DPS combinado", EffectiveDPS: "DPS efetivo", TotalDPS: "DPS total",
  Life: "Vida", EnergyShield: "Energy Shield", Mana: "Mana", Spirit: "Spirit",
  Armour: "Armadura", Evasion: "Evasão", ChaosResistTotal: "Res. Caos",
  FireResistTotal: "Res. Fogo", ColdResistTotal: "Res. Frio", LightningResistTotal: "Res. Raio",
};
const deltaLabel = (s) => DELTA_LABELS[s] || s;
function fmtNum(v) {
  const a = Math.abs(v);
  if (a >= 1e6) return (v / 1e6).toFixed(a >= 1e7 ? 0 : 1) + "M";
  if (a >= 1e3) return Math.round(v / 1e3) + "k";
  return (Math.round(v * 10) / 10).toString();
}

// Estado do delta atual + slot escolhido (anéis/dual-wield deixam alternar
// esquerda/direita sem voltar ao backend — vêm todas as opções).
let deltaState = null;
let deltaSlot = 0;

function renderDelta(payload) {
  if (!payload || payload.error) {
    deltaBox.style.display = "none";
    deltaState = null;
    return;
  }
  // Opções por slot (do backend). Fallback: uma só, do topo do payload.
  const options = Array.isArray(payload.slots) && payload.slots.length
    ? payload.slots
    : [{ slot: payload.compared_slot, slot_label: null, replaced_item: payload.replaced_item, mirror: false, deltas: payload.deltas || [] }];
  deltaState = { payload, options };
  deltaSlot = 0;
  paintDelta();
}

function paintDelta() {
  if (!deltaState) { deltaBox.style.display = "none"; return; }
  const { payload, options } = deltaState;
  const opt = options[deltaSlot] || options[0];
  if (!opt || !Array.isArray(opt.deltas) || opt.deltas.length === 0) {
    deltaBox.style.display = "none";
    return;
  }
  // Toggle de slot (só quando há >1 — anéis, duas armas).
  const toggle = options.length > 1
    ? `<div style="display:flex;gap:4px;margin-bottom:5px;">${options
        .map((o, i) => `<button type="button" class="mode-btn${i === deltaSlot ? " active" : ""}" data-delta-slot="${i}">${o.slot_label || o.slot || "Slot"}</button>`)
        .join("")}</div>`
    : "";
  const slotTxt = options.length > 1 ? "" : (opt.slot ? ` · ${opt.slot_label || opt.slot}` : " · slot vazio");
  const mirror = opt.mirror
    ? `<div style="color:#b58b3a;font-size:0.7rem;margin-top:4px;">⚠ o item atual copia o anel oposto (Kalandra's Touch) — não modelado, este delta não é fiável</div>`
    : "";
  const matched = payload.lines_total > payload.lines_matched
    ? `<div style="color:#b58b3a;font-size:0.7rem;margin-top:4px;">${payload.lines_matched}/${payload.lines_total} mods mapeados para o cálculo</div>`
    : "";
  const rows = opt.deltas.slice(0, 10).map((d) => {
    const up = d.delta > 0;
    const col = up ? "#5fbf5f" : (d.delta < 0 ? "#d26b6b" : "#9a9183");
    const sign = up ? "+" : "";
    const pct = Number.isFinite(d.pct) && d.pct !== 0 ? ` (${sign}${d.pct.toFixed(1)}%)` : "";
    return `<div class="filter-row" style="color:${col};">
      <span class="filter-text">${deltaLabel(d.stat)}</span>
      <span class="filter-value" style="color:${col};">${sign}${fmtNum(d.delta)}${pct}</span>
    </div>`;
  }).join("");
  deltaBox.innerHTML = `
    <div style="color:#c8aa6e;font-weight:700;margin-bottom:4px;">vs equipado — ${payload.character ?? ""}${slotTxt}</div>
    ${toggle}${rows}${mirror}${matched}`;
  deltaBox.style.display = "block";
}

deltaBox.addEventListener("click", (e) => {
  const b = e.target.closest("[data-delta-slot]");
  if (!b) return;
  deltaSlot = Number(b.dataset.deltaSlot);
  paintDelta();
});

const AUTO_HIDE_MS = 6000;
const AUTO_HIDE_AFTER_LEAVE_MS = 1000; // grace period depois do rato sair
const MAX_OPEN_MS = 60000; // teto absoluto — nunca fica pra sempre em cima do jogo

let hideTimer = null;
let maxOpenTimer = null;

function hideNow() {
  clearTimeout(hideTimer);
  clearTimeout(maxOpenTimer);
  window.__TAURI__.window.getCurrentWindow().hide();
}

function scheduleHide(delay) {
  clearTimeout(hideTimer);
  hideTimer = setTimeout(hideNow, delay);
}

// Independe de mouseOver/hasFocus/wheel — cobre o caso do rato ficar parado
// em cima da janela sem sair de vez (ex.: alt-tab de volta ao jogo com o
// cursor ainda sobre a janela), que deixaria os outros timers presos.
function armMaxOpenTimer() {
  clearTimeout(maxOpenTimer);
  maxOpenTimer = setTimeout(hideNow, MAX_OPEN_MS);
}

document.getElementById("quick-check-close").addEventListener("click", hideNow);

// Enquanto o rato está em cima da janela OU a janela tem foco (ex.: user
// clicou pra selecionar algo), não fecha sozinha — dá tempo de interagir.
// Só agenda o fecho quando nenhuma das duas condições se aplica.
let mouseOver = false;
let hasFocus = false;

function maybeScheduleHide(delay = AUTO_HIDE_AFTER_LEAVE_MS) {
  if (mouseOver || hasFocus) {
    clearTimeout(hideTimer);
    return;
  }
  scheduleHide(delay);
}

document.addEventListener("mouseenter", () => { mouseOver = true; clearTimeout(hideTimer); });
document.addEventListener("mouseleave", () => { mouseOver = false; maybeScheduleHide(); });
window.addEventListener("focus", () => { hasFocus = true; clearTimeout(hideTimer); });
window.addEventListener("blur", () => { hasFocus = false; maybeScheduleHide(); });

// Arrastar a scrollbar nativa conta como o cursor a sair do conteúdo do
// documento em alguns motores (WebKitGTK incluído) — dispara "mouseleave"
// mesmo com o rato ainda visivelmente em cima da janela, escondendo a meio
// do scroll. Wheel é prova direta de interação — reafirma "em cima" e mata
// qualquer hide já agendado por esse falso mouseleave.
document.addEventListener("wheel", () => { mouseOver = true; clearTimeout(hideTimer); }, { passive: true });

function rarityClass(rarity) {
  const r = (rarity || "").toLowerCase();
  if (r.includes("unique")) return "rarity-unique";
  if (r.includes("rare")) return "rarity-rare";
  if (r.includes("magic")) return "rarity-magic";
  return "rarity-normal";
}

// Item + mods do último "item-parsed", e o modo (min/max/exact) de cada
// filtro selecionável (stats + item level) — ver src-tauri/src/price_check/
// trade.rs::range_for_mode pro que cada modo vira na query real:
//   "max"   -> valor do item é o TETO, devolve itens iguais ou piores
//   "min"   -> valor do item é o PISO, devolve itens iguais ou melhores
//   "exact" -> min E max iguais, só esse valor exato
// Default ao marcar checkbox é "min" (roll igual ou melhor) — bate com o
// que a página de trade oferece por padrão; "exact" filtra roll certinho
// e reduz demais o resultado (praticamente só o próprio item), por isso
// só entra se o user clicar MIN duas vezes (toggle off) sem escolher MAX.
// Os botões Min/Max já funcionam (mudam o modo); o que ainda não dá pra
// fazer é editar o número à mão — não temos o range real de roll min/max
// de cada afixo pra validar isso ainda.
let currentItem = { itemType: null, mods: [], itemLevel: null };
let modModes = [];
let ilvlMode = "min";
// Base type (ex.: "Cinched Boots") também é opcional agora, igual a
// stats/ilvl — desligado por omissão pra não perder comps de outra base com
// o mesmo stat (ex.: evasion igual num par de botas de base diferente).

function modeButtons(kind, idx) {
  const dataAttr = kind === "ilvl" ? "" : ` data-mod-idx="${idx}"`;
  return `
    <button type="button" class="mode-btn" data-kind="${kind}"${dataAttr} data-mode="min">MIN</button>
    <button type="button" class="mode-btn" data-kind="${kind}"${dataAttr} data-mode="max">MAX</button>
  `;
}

function renderItem(payload) {
  armMaxOpenTimer();
  maybeScheduleHide(AUTO_HIDE_MS);
  priceBox.style.display = "none";
  deltaBox.style.display = "none";
  deltaState = null;
  if (payload && payload.error) {
    box.innerHTML = `<span style="color:#c0392b">Erro: ${payload.error}</span>`;
    currentItem = { itemType: null, mods: [], itemLevel: null };
    modModes = [];
    return;
  }

  currentItem = {
    itemType: payload.base_type || payload.name,
    mods: payload.mods || [],
    itemLevel: payload.item_level ?? null,
  };
  modModes = currentItem.mods.map(() => "min");
  ilvlMode = "min";

  const itemTypeRow = currentItem.itemType
    ? `<div class="filter-row" id="item-type-row">
        <input type="checkbox" id="item-type-check" />
        <span class="filter-text">Base: ${currentItem.itemType}</span>
      </div>`
    : "";

  const ilvlRow =
    currentItem.itemLevel != null
      ? `<div class="filter-row" id="ilvl-row">
          <input type="checkbox" id="ilvl-check" />
          <span class="filter-text">Item Level</span>
          <span class="filter-value">${currentItem.itemLevel}</span>
          ${modeButtons("ilvl")}
        </div>`
      : "";

  // Checkbox + Min/Max só pra mods que o stats_db conseguiu mapear pra um
  // stat id da trade API (ver src-tauri/src/price_check/stats_db.rs) — os
  // outros aparecem só como texto apagado, sem forma de selecionar.
  const modsList = currentItem.mods
    .map((m, i) => {
      if (m.stat_id == null) {
        return `<div class="filter-row unmatched"><span class="filter-text">${m.text}</span></div>`;
      }
      return `<div class="filter-row" data-mod-idx="${i}">
        <input type="checkbox" class="mod-stat-check" data-mod-idx="${i}" />
        <span class="filter-text">${m.text}</span>
        <span class="filter-value">${m.value ?? "—"}</span>
        ${modeButtons("mod", i)}
      </div>`;
    })
    .join("");

  box.innerHTML = `
    <div class="item-header ${rarityClass(payload.rarity)}">
      <div class="item-title ${rarityClass(payload.rarity)}">${payload.name}</div>
      <div class="item-subtitle">${payload.base_type ? payload.base_type + " · " : ""}${payload.item_class} · ${payload.rarity}</div>
    </div>
    ${itemTypeRow}
    ${ilvlRow}
    ${modsList}
    <button type="button" id="search-filters-btn" class="filter-search-btn">Procurar com filtros</button>
  `;
}

// Lê o estado atual dos checkboxes (stats, item level, base type) e faz a
// busca só com o que estiver marcado — chamado pelo botão "Procurar com
// filtros", não pelos próprios checkboxes (ver listener de click abaixo).
async function searchWithSelectedStats() {
  const checkedMods = box.querySelectorAll(".mod-stat-check:checked");
  const stats = Array.from(checkedMods).map((el) => {
    const idx = Number(el.dataset.modIdx);
    const mod = currentItem.mods[idx];
    return { id: mod.stat_id, value: mod.value ?? 0, mode: modModes[idx] || "min" };
  });

  const ilvlCheck = box.querySelector("#ilvl-check");
  const ilvl =
    ilvlCheck && ilvlCheck.checked && currentItem.itemLevel != null
      ? { value: currentItem.itemLevel, mode: ilvlMode }
      : null;

  const itemTypeCheck = box.querySelector("#item-type-check");
  const itemType = itemTypeCheck && itemTypeCheck.checked ? currentItem.itemType : null;

  priceBox.style.display = "";
  priceBox.textContent = "a buscar preço...";
  try {
    const listings = await window.__TAURI__.core.invoke("search_by_stats", {
      itemType,
      stats,
      ilvl,
    });
    renderPrice({ listings });
  } catch (err) {
    renderPrice({ error: String(err) });
    logError("quick_check.search_by_stats", err);
  }
}

// Só o botão dedicado dispara pesquisa — marcar checkboxes / trocar
// min-max não pesquisa sozinho (pedido do user: clicar em vários checkboxes
// seguidos disparava 3-4 pesquisas em fila e batia no rate limit da trade
// API). Marcar/desmarcar só atualiza o estado local.
box.addEventListener("click", (e) => {
  if (e.target.id === "search-filters-btn") {
    armMaxOpenTimer();
    maybeScheduleHide(AUTO_HIDE_MS);
    searchWithSelectedStats();
    return;
  }

  const btn = e.target.closest(".mode-btn");
  if (!btn) return;
  const mode = btn.dataset.mode;
  const kind = btn.dataset.kind;
  if (kind === "ilvl") {
    ilvlMode = ilvlMode === mode ? "min" : mode;
    box.querySelector("#ilvl-row")
      .querySelectorAll(".mode-btn")
      .forEach((b) => b.classList.toggle("active", b.dataset.mode === ilvlMode));
  } else {
    const idx = Number(btn.dataset.modIdx);
    modModes[idx] = modModes[idx] === mode ? "min" : mode;
    box.querySelector(`.filter-row[data-mod-idx="${idx}"]`)
      .querySelectorAll(".mode-btn")
      .forEach((b) => b.classList.toggle("active", b.dataset.mode === modModes[idx]));
  }
  armMaxOpenTimer();
  maybeScheduleHide(AUTO_HIDE_MS);
});

// "5 min", "3 h", "2 dias", "1 mês" — mesma ideia da coluna "Listed" do
// Exiled Exchange 2 (ver docs/reference-images/RareCheck.png deles).
function timeAgo(iso) {
  const diffMs = Date.now() - new Date(iso).getTime();
  const mins = diffMs / 60000;
  if (mins < 60) return `${Math.round(mins)} min`;
  const hours = mins / 60;
  if (hours < 24) return `${Math.round(hours)} h`;
  const days = hours / 24;
  if (days < 30) return `${Math.round(days)} dias`;
  return `${Math.round(days / 30)} meses`;
}

function renderPrice(payload) {
  priceBox.style.display = "";
  if (payload && payload.error) {
    priceBox.innerHTML = `<span style="color:#c0392b">Preço: erro (${payload.error})</span>`;
    return;
  }
  const listings = (payload && payload.listings) || [];
  if (listings.length === 0) {
    priceBox.textContent = "Preço: sem listagens";
    return;
  }
  const rows = listings
    .map(
      (l) => `
    <tr>
      <td>${l.amount} ${l.currency}</td>
      <td>${l.ilvl ?? "—"}</td>
      <td>${timeAgo(l.listed_at)}</td>
    </tr>`
    )
    .join("");
  priceBox.innerHTML = `
    <table>
      <thead><tr><th>Preço</th><th>iLvl</th><th>Listado</th></tr></thead>
      <tbody>${rows}</tbody>
    </table>
  `;
  // preço chegou depois do item — dá mais tempo de leitura outra vez
  maybeScheduleHide(AUTO_HIDE_MS);
}

window.__TAURI__.event.listen("price-check://item-parsed", (event) => {
  renderItem(event.payload);
});

window.__TAURI__.event.listen("price-check://price-fetched", (event) => {
  renderPrice(event.payload);
});

window.__TAURI__.event.listen("price-check://build-delta", (event) => {
  try {
    renderDelta(event.payload);
  } catch (err) {
    logError("quick-check.delta", err);
  }
});

document.addEventListener("keydown", (e) => {
  if (e.key === "Escape") hideNow();
});
