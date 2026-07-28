// Aparência (tema, contraste, escala) — Settings → Aparência. Guardado no
// localStorage: é preferência só desta máquina, não vai pra BD. O tema já é
// aplicado por um <script> inline no <head> do index.html antes do 1º paint
// (sem flash); aqui ficam os setters e o contraste/escala.
// Técnica do PoB Redux (src/lib/state/ui.svelte.ts).

const KEY = "exilepanel:appearance";

export const THEMES = [
  { id: "dark", label: "Dark" },
  { id: "abyss", label: "Abyss" },
  { id: "wraeclast", label: "Wraeclast" },
  { id: "light", label: "Light" },
];
export const SCALE_MIN = 0.8;
export const SCALE_MAX = 1.5;
export const SCALE_STEP = 0.05;

// Quanto cada cinzento pode andar até --fg-0 com o contraste no máximo, pra
// escada manter a ordem.
const CONTRAST_REACH = [0.8, 0.7, 0.65, 0.6];

export function loadAppearance() {
  let saved = {};
  try {
    saved = JSON.parse(localStorage.getItem(KEY) ?? "{}") ?? {};
  } catch {}
  return {
    theme: THEMES.some((t) => t.id === saved.theme) ? saved.theme : "dark",
    contrast: clamp(Number(saved.contrast) || 0, 0, 100),
    scale: clamp(Number(saved.scale) || 1, SCALE_MIN, SCALE_MAX),
  };
}

function save(a) {
  try {
    localStorage.setItem(KEY, JSON.stringify(a));
  } catch {}
}

function clamp(v, lo, hi) {
  return Math.min(hi, Math.max(lo, v));
}

function applyTheme(theme) {
  document.documentElement.dataset.theme = theme;
}

function applyContrast(level) {
  const el = document.documentElement;
  for (let i = 1; i <= 4; i++) {
    if (level <= 0) {
      el.style.removeProperty(`--fg-${i}`);
      continue;
    }
    // Misturado em oklab contra os tokens, por isso segue a troca de tema sozinho.
    const pct = (level / 100) * CONTRAST_REACH[i - 1] * 100;
    el.style.setProperty(`--fg-${i}`, `color-mix(in oklab, var(--fg-0) ${pct.toFixed(1)}%, var(--ramp-${i}))`);
  }
}

// Zoom nativo da webview (não CSS `zoom`): o canvas da passive tree continua
// com as coordenadas do rato certas.
async function applyScale(scale) {
  try {
    await window.__TAURI__?.webview?.getCurrentWebview().setZoom(scale);
  } catch {}
}

export function initAppearance() {
  const a = loadAppearance();
  applyTheme(a.theme);
  applyContrast(a.contrast);
  if (a.scale !== 1) applyScale(a.scale);
}

export function setTheme(theme) {
  const a = loadAppearance();
  a.theme = THEMES.some((t) => t.id === theme) ? theme : "dark";
  applyTheme(a.theme);
  save(a);
}

export function setContrast(level) {
  const a = loadAppearance();
  a.contrast = clamp(Math.round(level), 0, 100);
  applyContrast(a.contrast);
  save(a);
}

export function setScale(scale) {
  const a = loadAppearance();
  a.scale = clamp(Math.round(scale / SCALE_STEP) * SCALE_STEP, SCALE_MIN, SCALE_MAX);
  applyScale(a.scale);
  save(a);
  return a.scale;
}
