// Tab Dashboard (2026-10-31) — landing a nível de conta (redesign v0/IA, ver
// project_next_steps): resumo das últimas personagens, botão para adicionar
// (modal: código do PoB ou importar da conta) e o valor da conta. Lê só
// comandos locais/cacheados (sem forçar rede); o cálculo de valor novo e a
// importação completa da API vivem nas tabs Stashes/Personagens.
import { logError } from "../../log.js";
import { esc } from "../../poe-item.js";
import { classIcon, classArtUrl } from "../../class-icon.js";

const invoke = (...a) => window.__TAURI__.core.invoke(...a);

const fmt = (v, d = 0) =>
  Number.isFinite(v) ? (Math.round(v * 10 ** d) / 10 ** d || 0).toLocaleString("pt-PT", { maximumFractionDigits: d }) : "—";
// Moeda -> rótulo curto.
const CUR = { divine: "div", chaos: "c", exalted: "ex" };
const cur = (c) => CUR[c] ?? c ?? "";

export function renderDashboard(container, nav) {
  let game = "poe1";
  let profile = null;
  let chars = [];
  let snapshot = null;
  let history = [];
  let tree = null; // meta da árvore p/ arte das classes

  const charArt = (c) => (tree ? classArtUrl(c, game, tree.source, tree.art_version) : null);

  function charCard(c) {
    // Só metadados — uma build de cada vez: o DPS/vida não se pré-calcula
    // aqui (seria 1 calc full por card ao abrir o dashboard). Abre a build
    // para ver os números calculados.
    return `
      <button class="dash-char" data-name="${esc(c.name)}">
        <div class="dash-char-top">
          ${classIcon(c, charArt(c))}
          <div class="dash-char-main">
            <div class="dash-char-name">${esc(c.name)}${c.current ? " ●" : ""}</div>
            <div class="dash-char-sub">nv ${c.level} · ${esc(c.class)}</div>
            <div class="dash-char-sub dim">${esc(c.league ?? "")}</div>
          </div>
        </div>
        <div class="dash-char-open dim">Abrir build →</div>
      </button>`;
  }

  function valuePanel() {
    if (game === "poe2") {
      return `<div class="dash-value-empty">Valor da conta<br /><strong>Ainda não disponível no PoE2</strong><span>A API de stash da GGG ainda é só PoE1.</span></div>`;
    }
    if (!snapshot) {
      return `<div class="dash-value-empty">Valor da conta<br /><strong>Sem cálculo ainda</strong><span>Abre a tab Stashes e calcula o valor.</span></div>`;
    }
    const prim = `${fmt(snapshot.total_primary, 1)} ${cur(snapshot.primary_currency)}`;
    const sec = snapshot.total_secondary ? `≈ ${fmt(snapshot.total_secondary, 1)} ${cur(snapshot.secondary_currency)}` : "";
    // Mini-gráfico da evolução (últimos snapshots guardados).
    const pts = history.slice(-10);
    const max = Math.max(1, ...pts.map((p) => p.total_primary));
    const bars = pts.length
      ? `<div class="dash-value-chart">${pts
          .map((p) => `<i style="height:${Math.max(6, Math.round((p.total_primary / max) * 100))}%" title="${esc(p.taken_at)}: ${fmt(p.total_primary, 1)} ${cur(p.primary_currency)}"></i>`)
          .join("")}</div>`
      : "";
    return `
      <div class="dash-value">
        <span class="label">Valor da conta</span>
        <strong class="num">${prim}</strong>
        <span class="dash-value-sec num">${sec}</span>
        <span class="dash-char-sub dim">atualizado ${esc(snapshot.taken_at ?? "?")}</span>
        ${bars}
        <button class="dash-link" data-action="stashes">Abrir stashes →</button>
      </div>`;
  }

  function render() {
    const top = chars.slice(0, 3);
    container.innerHTML = `
      <div class="dash">
        <header class="dash-head">
          <div>
            <h2>Dashboard</h2>
            <p class="dash-sub">${profile ? `Ligado como <strong>${esc(profile.name)}</strong>` : "Conta não ligada"} · ${game === "poe2" ? "PoE2" : "PoE1"}</p>
          </div>
          <button class="btn primary" data-action="add">+ Adicionar personagem</button>
        </header>
        <div class="dash-grid">
          <section class="dash-panel">
            <div class="dash-panel-head"><span class="label">Personagens recentes</span><button class="dash-link" data-action="all">Ver todas →</button></div>
            <div class="dash-chars">
              ${top.length ? top.map(charCard).join("") : `<p class="dash-char-sub dim">Sem personagens. Adiciona uma.</p>`}
              <button class="dash-add" data-action="add"><span>+</span><small>Adicionar</small></button>
            </div>
          </section>
          <aside class="dash-panel dash-panel-value">${valuePanel()}</aside>
        </div>
      </div>`;
  }

  // ---- Modal de adicionar personagem ----
  function openAddModal() {
    const wrap = document.createElement("div");
    wrap.className = "modal-backdrop";
    wrap.innerHTML = `
      <div class="modal" role="dialog" aria-label="Adicionar personagem">
        <div class="modal-head"><strong>Adicionar personagem</strong><button class="modal-x" data-close>✕</button></div>
        <div class="modal-body">
          <button class="dash-opt" data-opt="api">
            <strong>Importar da conta</strong>
            <small>Liga a tua conta Path of Exile e escolhe personagens (vai para a tab Personagens).</small>
          </button>
          <div class="dash-opt-code">
            <label class="label" for="dash-pob">Ou cola um código do Path of Building</label>
            <textarea id="dash-pob" rows="4" spellcheck="false" placeholder="eNrtfW1z27..."></textarea>
            <div class="settings-line">
              <input id="dash-pob-name" type="text" placeholder="Nome (ex. Totem Grim)" style="height:26px; padding:0 8px; flex:1;" />
              <button class="btn primary" data-opt="code">Importar código</button>
            </div>
            <p class="status" id="dash-modal-status"></p>
          </div>
        </div>
      </div>`;
    container.appendChild(wrap);
    const close = () => wrap.remove();
    const status = wrap.querySelector("#dash-modal-status");

    wrap.addEventListener("click", (e) => {
      if (e.target === wrap || e.target.closest("[data-close]")) return close();
      const opt = e.target.closest("[data-opt]")?.dataset.opt;
      if (opt === "api") {
        close();
        nav?.open("characters");
      } else if (opt === "code") {
        importCode(wrap, status, close);
      }
    });
  }

  async function importCode(wrap, status, close) {
    const code = wrap.querySelector("#dash-pob").value.trim();
    const name = wrap.querySelector("#dash-pob-name").value.trim();
    if (!code || !name) {
      status.textContent = "Cola um código e dá-lhe um nome.";
      status.className = "status bad";
      return;
    }
    status.textContent = "a importar...";
    status.className = "status";
    try {
      await invoke("import_pob_build", { code, name });
      close();
      await load();
      // Abre logo a personagem importada na tab Personagens.
      nav?.open("characters", name);
    } catch (err) {
      status.textContent = `erro: ${err}`;
      status.className = "status bad";
      logError("dashboard.import_pob", err);
    }
  }

  // ---- Dados ----
  function paint() {
    render();
  }

  async function ensureTree() {
    if (tree) return;
    try {
      const t = await invoke("get_passive_tree", { game });
      tree = { source: t.source, version: t.art_version };
      paint();
    } catch (err) {
      logError("dashboard.tree", err);
    }
  }

  async function load() {
    try {
      game = (await invoke("get_settings")).game ?? "poe1";
    } catch (err) {
      logError("dashboard.settings", err);
    }
    try {
      profile = await invoke("account_status");
    } catch {
      profile = null;
    }
    try {
      chars = await invoke("list_saved_characters");
      // Mais recentes primeiro (importada), com nível a desempatar.
      chars.sort((a, b) => String(b.imported_at ?? "").localeCompare(String(a.imported_at ?? "")) || b.level - a.level);
    } catch (err) {
      chars = [];
      logError("dashboard.list", err);
    }
    try {
      if (game === "poe2") {
        snapshot = null;
        history = [];
      } else {
        snapshot = await invoke("get_latest_snapshot");
        history = await invoke("get_value_history").catch(() => []);
      }
    } catch {
      snapshot = null;
      history = [];
    }
    paint();
    ensureTree();
  }

  container.addEventListener("click", (e) => {
    const action = e.target.closest("[data-action]")?.dataset.action;
    if (action === "add") return openAddModal();
    if (action === "all") return nav?.open("characters");
    if (action === "stashes") return nav?.open("stashes");
    const card = e.target.closest(".dash-char[data-name]");
    if (card) nav?.open("characters", card.dataset.name);
  });

  render();
  load();
}
