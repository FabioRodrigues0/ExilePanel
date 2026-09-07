import { logError } from "../../log.js";
import { getLang, t } from "../../i18n.js";
import { THEMES, SCALE_MIN, SCALE_MAX, SCALE_STEP, loadAppearance, setTheme, setContrast, setScale } from "../../appearance.js";

const KEY_OPTIONS = [
  ...Array.from({ length: 26 }, (_, i) => String.fromCharCode(65 + i)), // A-Z
  ...Array.from({ length: 10 }, (_, i) => String(i)), // 0-9
  ...Array.from({ length: 12 }, (_, i) => `F${i + 1}`), // F1-F12
];

const MODIFIERS = [
  { code: "Ctrl", label: "Ctrl" },
  { code: "Alt", label: "Alt" },
  { code: "Shift", label: "Shift" },
  { code: "Super", label: "Super" },
];

// "Alt+D" -> { mods: ["Alt"], key: "D" }. Parse só pra pré-preencher a UI —
// o Rust (global-hotkey) é quem valida a combinação a sério no set_hotkey.
function parseCombo(combo) {
  const parts = combo.split("+").map((p) => p.trim()).filter(Boolean);
  const key = parts.pop() ?? "D";
  const mods = parts.map((p) => {
    const found = MODIFIERS.find((m) => m.code.toUpperCase() === p.toUpperCase());
    return found ? found.code : p;
  });
  return { mods, key: key.toUpperCase() };
}

export function renderSettings(container) {
  const look = loadAppearance();
  container.innerHTML = `
    <div class="settings">
      <h2>${t("Settings")}</h2>

      <section class="settings-section">
        <span class="label">${t("Language")}</span>
        <div class="seg" id="lang-toggle">
          <button type="button" data-lang="en" class="${getLang() === "en" ? "on" : ""}">${t("English")}</button>
          <button type="button" data-lang="pt" class="${getLang() === "pt" ? "on" : ""}">${t("Portuguese")}</button>
        </div>
        <p class="hint">${t("Interface language. Game text (item names, mods, skills) stays in English, as in the game client.")}</p>
      </section>

      <section class="settings-section">
        <span class="label">${t("Appearance")}</span>
        <div class="settings-row">
          <span class="settings-k">${t("Theme")}</span>
          <div class="seg" id="theme-toggle">
            ${THEMES.map((t) => `<button type="button" data-theme="${t.id}" class="${t.id === look.theme ? "on" : ""}">${t.label}</button>`).join("")}
          </div>
        </div>
        <div class="settings-row">
          <label class="settings-k" for="contrast-range">${t("Text contrast")}</label>
          <input type="range" id="contrast-range" min="0" max="100" step="5" value="${look.contrast}" />
          <span class="settings-v num" id="contrast-value">${look.contrast}%</span>
        </div>
        <div class="settings-row">
          <label class="settings-k" for="scale-range">${t("Interface scale")}</label>
          <input type="range" id="scale-range" min="${SCALE_MIN}" max="${SCALE_MAX}" step="${SCALE_STEP}" value="${look.scale}" />
          <span class="settings-v num" id="scale-value">${Math.round(look.scale * 100)}%</span>
        </div>
        <p class="hint">${t("This PC only. Item tooltips, inventory, passive tree and the price check window always keep the game look.")}</p>
      </section>

      <section class="settings-section">
        <div class="settings-line spread">
          <span class="label">${t("Path of Exile account")}</span>
          <div class="settings-line">
            <button id="account-login-btn" class="btn">${t("Connect account")}</button>
            <button id="account-logout-btn" class="btn" style="display:none;">${t("Disconnect")}</button>
          </div>
        </div>
        <p id="account-status" class="status">${t("checking...")}</p>
        <p class="hint">${t("Needed to import characters and stashes from GGG's official API (OAuth).")}</p>
      </section>

      <section class="settings-section">
        <span class="label">${t("Game")}</span>
        <div class="seg" id="game-toggle">
          <button type="button" class="game-btn" data-game="poe1">PoE1</button>
          <button type="button" class="game-btn" data-game="poe2">PoE2</button>
        </div>
        <p class="hint">${t("Switches the trade API host (trade vs trade2) and the leagues listed below. Stashes always use the same request, but GGG only returns real data for PoE1 leagues for now.")}</p>
      </section>

      <section class="settings-section">
        <label class="label" for="league-select">${t("Active league")}</label>
        <div class="settings-line">
          <select id="league-select" class="grow"></select>
          <button id="league-save-btn" class="btn">${t("Save")}</button>
        </div>
        <p id="league-status" class="status"></p>
      </section>

      <section class="settings-section">
        <div class="settings-line spread">
          <span class="label">Price Check</span>
          <label class="settings-check"><input type="checkbox" id="pc-enabled" /> ${t("Enabled")}</label>
        </div>
        <p class="hint">${t("In game: hover an item and press <code>Ctrl+C</code> — the price shows up on its own in a separate window. Runs in the background, it has no page of its own.")}</p>
        <div class="settings-line" style="margin-top:4px;">
          <span class="settings-k" style="min-width:150px;">${t("Trigger key")}</span>
          <div id="modifier-checks" class="settings-line"></div>
        </div>
        <div class="settings-line">
          <select id="key-select"></select>
          <button id="hotkey-save-btn" class="btn">${t("Save key")}</button>
        </div>
        <p class="hint">${t("The key forces a manual recheck (fallback), in case the clipboard isn't picked up automatically.")}</p>
        <p id="hotkey-status" class="status"></p>
      </section>

      <section class="settings-section">
        <div class="settings-line spread">
          <span class="label">${t("Error logs")} <span id="logs-count"></span></span>
          <div class="settings-line">
            <button id="logs-refresh-btn" class="btn">${t("Refresh")}</button>
            <button id="logs-clear-btn" class="btn">${t("Clear")}</button>
          </div>
        </div>
        <p class="hint">${t("Stored on this PC only (local SQLite) — helps diagnose errors without copying messages one by one.")}</p>
        <div id="logs-list" class="settings-logs"></div>
      </section>
    </div>
  `;

  // Língua: grava e recarrega a interface (todo o texto é gerado ao desenhar).
  container.querySelectorAll("#lang-toggle button").forEach((btn) => {
    btn.addEventListener("click", async () => {
      if (btn.dataset.lang === getLang()) return;
      try {
        await window.__TAURI__.core.invoke("set_language", { language: btn.dataset.lang });
        location.reload();
      } catch (err) {
        logError("settings.set_language", err);
      }
    });
  });

  const themeButtons = container.querySelectorAll("#theme-toggle button");
  themeButtons.forEach((btn) => {
    btn.addEventListener("click", () => {
      setTheme(btn.dataset.theme);
      themeButtons.forEach((b) => b.classList.toggle("on", b === btn));
    });
  });
  const contrastRange = container.querySelector("#contrast-range");
  const contrastValue = container.querySelector("#contrast-value");
  contrastRange.addEventListener("input", () => {
    setContrast(Number(contrastRange.value));
    contrastValue.textContent = `${contrastRange.value}%`;
  });
  const scaleRange = container.querySelector("#scale-range");
  const scaleValue = container.querySelector("#scale-value");
  // Aplica só ao largar: com o zoom a mudar a meio do arrasto o slider
  // foge debaixo do rato.
  scaleRange.addEventListener("input", () => {
    scaleValue.textContent = `${Math.round(Number(scaleRange.value) * 100)}%`;
  });
  scaleRange.addEventListener("change", () => {
    setScale(Number(scaleRange.value));
  });

  const gameButtons = container.querySelectorAll(".game-btn");
  const leagueSelect = container.querySelector("#league-select");
  const leagueSaveBtn = container.querySelector("#league-save-btn");
  const leagueStatus = container.querySelector("#league-status");
  const modifierChecks = container.querySelector("#modifier-checks");
  const keySelect = container.querySelector("#key-select");
  const hotkeySaveBtn = container.querySelector("#hotkey-save-btn");
  const hotkeyStatus = container.querySelector("#hotkey-status");
  const pcEnabled = container.querySelector("#pc-enabled");
  const accountStatus = container.querySelector("#account-status");
  const accountLoginBtn = container.querySelector("#account-login-btn");
  const accountLogoutBtn = container.querySelector("#account-logout-btn");

  function applyAccount(profile) {
    const on = !!profile;
    accountStatus.textContent = on ? t("Connected as {name}", { name: profile.name }) : t("Not connected.");
    accountStatus.className = "status";
    accountLoginBtn.style.display = on ? "none" : "";
    accountLogoutBtn.style.display = on ? "" : "none";
  }
  async function refreshAccount() {
    try {
      applyAccount(await window.__TAURI__.core.invoke("account_status"));
    } catch (err) {
      accountStatus.textContent = t("account error: {err}", { err });
      accountStatus.className = "status bad";
      logError("settings.account_status", err);
    }
  }
  accountLoginBtn.addEventListener("click", async () => {
    accountStatus.textContent = t("opening the browser to authorise (up to 2 min)...");
    try {
      applyAccount(await window.__TAURI__.core.invoke("account_login"));
    } catch (err) {
      accountStatus.textContent = t("error: {err}", { err });
      accountStatus.className = "status bad";
      logError("settings.account_login", err);
    }
  });
  accountLogoutBtn.addEventListener("click", async () => {
    try {
      await window.__TAURI__.core.invoke("account_logout");
      applyAccount(null);
    } catch (err) {
      accountStatus.textContent = t("error: {err}", { err });
      accountStatus.className = "status bad";
      logError("settings.account_logout", err);
    }
  });
  const logsList = container.querySelector("#logs-list");
  const logsCount = container.querySelector("#logs-count");
  const logsRefreshBtn = container.querySelector("#logs-refresh-btn");
  const logsClearBtn = container.querySelector("#logs-clear-btn");

  modifierChecks.innerHTML = MODIFIERS.map(
    (m) => `
      <label class="settings-check">
        <input type="checkbox" data-mod="${m.code}" /> ${m.label}
      </label>
    `
  ).join("");

  keySelect.innerHTML = KEY_OPTIONS.map((k) => `<option value="${k}">${k}</option>`).join("");

  function applyHotkeyToUI(combo) {
    const { mods, key } = parseCombo(combo);
    modifierChecks.querySelectorAll("input[type=checkbox]").forEach((box) => {
      box.checked = mods.includes(box.dataset.mod);
    });
    if (KEY_OPTIONS.includes(key)) keySelect.value = key;
  }

  function buildComboFromUI() {
    const mods = Array.from(modifierChecks.querySelectorAll("input[type=checkbox]:checked")).map(
      (box) => box.dataset.mod
    );
    return [...mods, keySelect.value].join("+");
  }

  function applyGameToUI(game) {
    gameButtons.forEach((b) => b.classList.toggle("on", b.dataset.game === game));
  }

  // Chamado no load inicial (com a league já guardada, pra pré-selecionar) e
  // outra vez sempre que o jogo muda (aí é só mostrar a 1a league da lista —
  // não há "equivalente" óbvio na league antiga do outro jogo).
  async function loadLeagues(preferredLeague) {
    try {
      const leagues = await window.__TAURI__.core.invoke("list_leagues");
      leagueSelect.innerHTML = leagues
        .map((l) => `<option value="${l.id}">${l.text}</option>`)
        .join("");
      if (preferredLeague && leagues.some((l) => l.id === preferredLeague)) {
        leagueSelect.value = preferredLeague;
      } else if (leagues.length) {
        leagueSelect.value = leagues[0].id;
      }
    } catch (err) {
      // API de leagues em baixo/offline — fallback: opção única com a league
      // já guardada (ou vazia, se não houver nenhuma), editável na mesma via
      // "Guardar" (aceita qualquer id).
      const fallback = preferredLeague ?? "";
      leagueSelect.innerHTML = `<option value="${fallback}">${fallback}</option>`;
      leagueStatus.textContent = t("couldn't list leagues ({err}) — showing only the current one", { err });
      logError("settings.load_leagues", err);
    }
  }

  async function loadInitial() {
    let settings;
    try {
      settings = await window.__TAURI__.core.invoke("get_settings");
    } catch (err) {
      leagueStatus.textContent = t("error loading settings: {err}", { err });
      logError("settings.load_initial", err);
      return;
    }

    applyHotkeyToUI(settings.hotkey);
    applyGameToUI(settings.game);
    pcEnabled.checked = settings.price_check_enabled !== false;
    await loadLeagues(settings.league);
  }

  pcEnabled.addEventListener("change", async () => {
    try {
      await window.__TAURI__.core.invoke("set_price_check_enabled", { enabled: pcEnabled.checked });
      hotkeyStatus.textContent = pcEnabled.checked ? t("price check on") : t("price check off");
    } catch (err) {
      pcEnabled.checked = !pcEnabled.checked; // reverte se falhar
      hotkeyStatus.textContent = t("error: {err}", { err });
      logError("settings.set_price_check_enabled", err);
    }
  });

  gameButtons.forEach((btn) => {
    btn.addEventListener("click", async () => {
      if (btn.classList.contains("on")) return; // já ativo
      applyGameToUI(btn.dataset.game);
      leagueStatus.textContent = t("switching game...");
      try {
        await window.__TAURI__.core.invoke("set_game", { game: btn.dataset.game });
        await loadLeagues();
        // A league guardada é a do jogo anterior — sem isto o backend
        // continuava a mandar essa league pra API do jogo novo (foi o que
        // aconteceu: trocar pra poe1 sem isto deixava "Forbidden Rites"
        // (liga PoE2) guardada, e tanto trade quanto stash rejeitavam com
        // "Invalid query"/"League not found"). Guarda já a 1a league da
        // lista nova, o user troca depois se quiser outra.
        await window.__TAURI__.core.invoke("set_league", { league: leagueSelect.value });
        leagueStatus.textContent = t("active game: {game} · league: {league}", { game: btn.dataset.game, league: leagueSelect.value });
      } catch (err) {
        leagueStatus.textContent = t("error: {err}", { err });
        logError("settings.set_game", err);
      }
    });
  });

  leagueSaveBtn.addEventListener("click", async () => {
    leagueStatus.textContent = t("saving...");
    try {
      await window.__TAURI__.core.invoke("set_league", { league: leagueSelect.value });
      leagueStatus.textContent = t("active league: {league}", { league: leagueSelect.value });
    } catch (err) {
      leagueStatus.textContent = t("error: {err}", { err });
      logError("settings.set_league", err);
    }
  });

  hotkeySaveBtn.addEventListener("click", async () => {
    const combo = buildComboFromUI();
    hotkeyStatus.textContent = t("saving...");
    try {
      const settings = await window.__TAURI__.core.invoke("set_hotkey", { combo });
      hotkeyStatus.textContent = t("active hotkey: {key}", { key: settings.hotkey });
    } catch (err) {
      hotkeyStatus.textContent = t("error: {err}", { err });
      logError("settings.set_hotkey", err);
    }
  });

  // Lista de erros locais (M11, ver SPEC.md) — cada módulo chama `logError`
  // (src/js/log.js) nos seus `catch`, gravado em SQLite via
  // `log_client_error` (src-tauri/src/logs.rs). Mais recentes primeiro (já
  // vem ordenado assim do backend).
  async function loadLogs() {
    try {
      const [logs, count] = await Promise.all([
        window.__TAURI__.core.invoke("list_error_logs"),
        window.__TAURI__.core.invoke("count_error_logs"),
      ]);
      logsCount.textContent = count > 0 ? `(${count})` : "";
      if (logs.length === 0) {
        logsList.innerHTML = `<p class="hint">${t("no stored errors.")}</p>`;
        return;
      }
      logsList.innerHTML = logs
        .map(
          (l) => `
        <div class="settings-log">
          <div class="settings-line spread">
            <span class="ctx">${l.context}</span>
            <span class="when num">${l.occurred_at}</span>
          </div>
          <div class="msg">${l.message}</div>
        </div>`
        )
        .join("");
    } catch (err) {
      logsList.innerHTML = `<p class="status bad">${t("error loading logs: {err}", { err })}</p>`;
    }
  }

  logsRefreshBtn.addEventListener("click", loadLogs);
  logsClearBtn.addEventListener("click", async () => {
    if (!confirm(t("Delete all error logs stored on this PC?"))) return;
    try {
      await window.__TAURI__.core.invoke("clear_error_logs");
      await loadLogs();
    } catch (err) {
      logsList.innerHTML = `<p class="status bad">${t("error clearing logs: {err}", { err })}</p>`;
    }
  });

  loadInitial();
  loadLogs();
  refreshAccount();
}
