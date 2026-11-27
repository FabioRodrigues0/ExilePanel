import { renderSettings } from "./modules/settings/ui.js";
import { renderStashes } from "./modules/stashes/ui.js";
import { renderCharacters } from "./modules/characters/ui.js";
import { renderCalculator } from "./modules/calculator/ui.js";
import { renderOverview } from "./modules/overview/ui.js";
import { renderDashboard } from "./modules/dashboard/ui.js";
import { initAppearance } from "./appearance.js";
import { setLang, translateDom } from "./i18n.js";

initAppearance();

// Língua antes de desenhar qualquer módulo (Settings → Language; omissão inglês).
try {
  const st = await window.__TAURI__.core.invoke("get_settings");
  setLang(st?.language ?? "en");
} catch {
  setLang("en");
}
translateDom();

// `nav` = true quando o módulo tem botão na barra lateral. Os outros
// (calculator, overview, price-check) só se abrem por código — ex. o
// Calculator ("a build") só se chega pelo botão "Ver build" da personagem,
// decisão do user 2026-10-31 (redesign v0/IA).
const MODULES = {
  dashboard: { render: renderDashboard, nav: true },
  characters: { render: renderCharacters, nav: true },
  stashes: { render: renderStashes, nav: true },
  settings: { render: renderSettings, nav: true },
  // Fora da barra lateral — abertos por código:
  calculator: { render: renderCalculator },
  overview: { render: renderOverview },
};

const content = document.getElementById("content");
const sidebar = document.querySelector(".sidebar");

// Passado a cada render: `open(name, arg)` navega para outro módulo e entrega
// um argumento opcional (ex. o nome da personagem para o Calculator).
const nav = { open: (name, arg) => activateModule(name, arg) };

function activateModule(name, arg) {
  const mod = MODULES[name];
  if (!mod) return;

  sidebar.querySelectorAll(".nav-item").forEach((btn) => {
    btn.classList.toggle("active", btn.dataset.module === name);
  });

  content.innerHTML = "";
  mod.render(content, nav, arg);
}

sidebar.addEventListener("click", (e) => {
  const btn = e.target.closest(".nav-item");
  if (!btn) return;
  activateModule(btn.dataset.module);
});

// Esconder/mostrar a barra lateral (estado guardado).
function setSidebar(collapsed) {
  document.body.classList.toggle("sidebar-collapsed", collapsed);
  try {
    localStorage.setItem("exilepanel:sidebar", collapsed ? "1" : "0");
  } catch {}
}
document.getElementById("sidebar-toggle")?.addEventListener("click", () => setSidebar(true));
document.getElementById("sidebar-reopen")?.addEventListener("click", () => setSidebar(false));
try {
  if (localStorage.getItem("exilepanel:sidebar") === "1") setSidebar(true);
} catch {}

activateModule("dashboard");

// --- Agendador de avaliação automática das stashes (2026-11-19) -----------
// Corre em FUNDO, independente da tab Stashes estar aberta — pedido do user:
// se só avaliasse com a tab aberta, quando finalmente abrisse teria centenas
// de items p/ avaliar de uma só vez (batch gigante → rate limit GGG). Assim
// vai avaliando aos poucos, de X em X min.
// Opt-in: só quando o user ligou o toggle na tab Stashes (stash:autoOn).
// Throttle partilhado com a UI via as mesmas chaves de localStorage.
const STASH_CALC_INTERVAL_MS = 5 * 60 * 1000; // 5 min (igual ao da tab Stashes)
let stashCalcRunning = false;
async function stashAutoTick() {
  if (stashCalcRunning) return;
  let on = false;
  try { on = localStorage.getItem("stash:autoOn") === "1"; } catch {}
  if (!on) return;
  let last = 0;
  try { last = Number(localStorage.getItem("stash:lastCalc")) || 0; } catch {}
  if (Date.now() - last < STASH_CALC_INTERVAL_MS) return;
  // Precisa de conta ligada (senão get_currency_value falha à toa).
  try {
    const profile = await window.__TAURI__.core.invoke("account_status");
    if (!profile) return;
  } catch { return; }
  stashCalcRunning = true;
  // Marca o início JÁ — um 429 também gasta a janela, não re-tenta logo.
  try { localStorage.setItem("stash:lastCalc", String(Date.now())); } catch {}
  try {
    await window.__TAURI__.core.invoke("get_currency_value");
    try { localStorage.setItem("stash:lastDone", String(Date.now())); } catch {}
  } catch {
    // 429/erro: já marcámos o tempo; espera o próximo intervalo.
  } finally {
    stashCalcRunning = false;
  }
}
setInterval(stashAutoTick, 30 * 1000); // verifica de 30 em 30s se já venceu
