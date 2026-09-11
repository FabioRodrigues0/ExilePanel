// Stash Overview (M7, ver SPEC.md) — login OAuth (account_login, PKCE, abre
// browser + listener local em src-tauri/src/account/oauth.rs) + navegação
// pelas stash tabs da liga ativa (account/stash.rs). Valor de currency
// (account/pricing.rs, poe.ninja) já dá pra calcular; valor de uniques/gems/
// maps/etc continua M9 (falta dataset de mapeamento nome->id do poe.ninja
// pras outras categorias, só currency tem isso gerado por agora).
import { logError } from "../../log.js";
import { renderSearchableTable, statCardsRowHtml, changeBadgeHtml } from "../../ui-table.js";

const btnStyle =
  "padding:8px 16px; background:var(--surface-hover); border:1px solid var(--border); color:var(--text); border-radius:6px; cursor:pointer;";

// frameType oficial da GGG -> cor (tokens do tema, theme.css).
const FRAME_COLORS = {
  0: "var(--c-normal)",
  1: "var(--c-magic)",
  2: "var(--c-rare)",
  3: "var(--c-unique)",
  4: "var(--c-gem)",
  9: "var(--c-unique)", // relic (unique foil)
};

function frameColor(frameType) {
  return FRAME_COLORS[frameType] ?? "var(--text)";
}

// Mesma lista que account/pricing.rs::EXCHANGE_STASH_TYPES — tabs destes
// tipos já aparecem resumidas em cima (calculateCurrencyValue), por isso
// somem da lista de navegação de baixo, exceto se sobrar algum item sem
// preço (ver renderTabList).
const EXCHANGE_STASH_TYPES = [
  "CurrencyStash",
  "FragmentStash",
  "EssenceStash",
  "DivinationCardStash",
  "DeliriumStash",
  "BlightStash",
  "UltimatumStash",
  "BreachStash",
  "ExpeditionStash",
  "RitualStash",
  "DelveStash",
];

export function renderStashes(container) {
  container.innerHTML = `
    <div style="max-width:1400px;">
      <h2 style="margin-top:0;">Stashes</h2>
      <p style="color:var(--text-dim); font-size:0.85rem; background:var(--surface); border:1px solid var(--border); border-radius:6px; padding:8px 12px; margin-bottom:16px;">
        A API oficial de stash da GGG ainda só suporta PoE1 (confirmado nos docs oficiais, 2026-09-10) — ligar a conta e ver personagens já funciona, mas listar tabs de uma liga PoE2 vai dar erro "League not found" até a GGG adicionar suporte. Não é bug do ExilePanel.
      </p>
      <div id="stashes-account"></div>
      <div id="stashes-currency-value" style="display:none; margin-top:16px;"></div>
      <div id="stashes-body" style="display:none; margin-top:20px; gap:20px;">
        <div style="display:flex; gap:20px; align-items:flex-start;">
          <div id="stashes-tab-list" style="flex:0 0 220px; display:flex; flex-direction:column; gap:6px;"></div>
          <div id="stashes-items" style="flex:1; min-width:0;">
            <p style="color:var(--text-dim);">Escolhe uma tab à esquerda.</p>
          </div>
        </div>
      </div>
    </div>
  `;

  const accountBox = container.querySelector("#stashes-account");
  const body = container.querySelector("#stashes-body");
  const tabList = container.querySelector("#stashes-tab-list");
  const itemsBox = container.querySelector("#stashes-items");

  function renderLoggedOut(errorMsg) {
    body.style.display = "none";
    accountBox.innerHTML = `
      <p style="color:var(--text-dim);">Liga a tua conta da Path of Exile pra ver as stash tabs da liga ativa.</p>
      <button id="stashes-login-btn" style="${btnStyle}">Ligar conta</button>
      <p id="stashes-account-status" style="color:${errorMsg ? "var(--bad)" : "var(--text-dim)"}; font-size:0.85rem; min-height:1.2em; margin-top:8px;">${errorMsg ?? ""}</p>
    `;
    container.querySelector("#stashes-login-btn").addEventListener("click", async () => {
      const status = container.querySelector("#stashes-account-status");
      status.style.color = "var(--text-dim)";
      status.textContent = "a abrir o browser pra autorizar (até 2 min)...";
      try {
        const profile = await window.__TAURI__.core.invoke("account_login");
        renderLoggedIn(profile);
        loadTabs();
      } catch (err) {
        status.style.color = "var(--bad)";
        status.textContent = `erro: ${err}`;
        logError("stashes.login", err);
      }
    });
  }

  function renderLoggedIn(profile) {
    accountBox.innerHTML = `
      <div style="display:flex; align-items:center; gap:12px;">
        <span style="color:var(--text);">Ligado como <strong>${profile.name}</strong></span>
        <button id="stashes-logout-btn" style="${btnStyle}">Desligar</button>
        <button id="stashes-currency-btn" style="${btnStyle}">Calcular valor de currency</button>
      </div>
    `;
    body.style.display = "block";
    container.querySelector("#stashes-logout-btn").addEventListener("click", async () => {
      await window.__TAURI__.core.invoke("account_logout");
      tabList.innerHTML = "";
      itemsBox.innerHTML = `<p style="color:var(--text-dim);">Escolhe uma tab à esquerda.</p>`;
      renderLoggedOut();
    });
    container.querySelector("#stashes-currency-btn").addEventListener("click", calculateCurrencyValue);
  }

  // Soma todas as tabs de tipos "currency-exchange" (currency, fragments,
  // essences, div cards, delirium, oils, ultimatum, breach, expedition,
  // ritual, delve — ver account/pricing.rs::EXCHANGE_STASH_TYPES), não só
  // "CurrencyStash" — pedido do user: "todos os items que possam ser trade
  // pelo Currency Exchange contam como currency". Numa conta com muitas
  // tabs desses tipos isto pode levar alguns minutos (rate limit real da
  // GGG pro account:stashes), mas ainda muito mais rápido que ler a conta
  // toda (~250 tabs levaria dezenas de minutos).
  async function calculateCurrencyValue() {
    const valueBox = container.querySelector("#stashes-currency-value");
    valueBox.style.display = "block";
    valueBox.innerHTML = `<p style="color:var(--text-dim);">a calcular (tabs de currency/fragments/essences/div cards/etc — pode levar de segundos a minutos consoante o tamanho da conta)...</p>`;
    try {
      const result = await window.__TAURI__.core.invoke("get_currency_value");
      currencyResult = result;
      // O backend já guardou este cálculo como snapshot (ver
      // account/mod.rs::get_currency_value) — re-busca o histórico pra
      // incluir o ponto novo no gráfico.
      valueHistory = await fetchValueHistory();
      renderCurrencyValue(valueBox, result);
      // As tabs de currency já resumidas aqui em cima somem da lista de
      // navegação de baixo (só ficam lá as que sobrarem itens sem preço).
      renderTabList();
    } catch (err) {
      valueBox.innerHTML = `<p style="color:var(--bad);">erro: ${err}</p>`;
      logError("stashes.calculate_currency", err);
    }
  }

  // Histórico guardado em SQLite (`account_value_snapshots`, ver db.rs) —
  // dá pra mostrar o último valor conhecido sem forçar um recálculo (que
  // bate na trade API/poe.ninja/GGG, pode levar minutos) e alimenta o
  // gráfico de evolução, pedido do user 2026-09-11 ("exatamente como é
  // feito no Sidekick", ver reference/sidekick-src/.../WealthOverTime.razor
  // — mesma ideia, sparkline SVG inline em vez de puxar ApexCharts só pra
  // uma linha).
  let valueHistory = [];

  async function fetchValueHistory() {
    try {
      return await window.__TAURI__.core.invoke("get_value_history");
    } catch {
      return [];
    }
  }

  // Gráfico de evolução do valor da conta (pedido do user, "exatamente
  // como é feito no Sidekick" — ver WealthOverTime.razor de referência).
  // Antes só devolvia "" com <2 pontos, sem dizer porquê — parecia que o
  // gráfico simplesmente não existia; agora sempre mostra o card (com
  // legenda, igual ao `FormFieldset Legend="Total_Value"` do Sidekick),
  // só troca a linha por uma mensagem quando ainda não há histórico
  // suficiente pra traçar tendência.
  function historyChartSvg(history) {
    const w = 640;
    const h = 110;
    const pad = 6;

    if (history.length < 2) {
      return `
        <div style="margin-bottom:10px;">
          <p style="color:var(--text-dim); font-size:0.7rem; text-transform:uppercase; letter-spacing:0.04em; margin:0 0 4px;">Valor da conta ao longo do tempo</p>
          <p style="color:var(--text-dim); font-size:0.8rem; margin:0;">ainda só há ${history.length} cálculo guardado — o gráfico aparece a partir do 2º.</p>
        </div>
      `;
    }

    const values = history.map((s) => s.total_primary);
    const min = Math.min(...values);
    const max = Math.max(...values);
    const range = max - min || 1;
    const coords = history.map((s, i) => ({
      x: pad + (i / (history.length - 1)) * (w - pad * 2),
      y: h - pad - ((s.total_primary - min) / range) * (h - pad * 2),
    }));
    const points = coords.map((c) => `${c.x.toFixed(1)},${c.y.toFixed(1)}`).join(" ");
    const areaPoints = `${pad.toFixed(1)},${(h - pad).toFixed(1)} ${points} ${(w - pad).toFixed(1)},${(h - pad).toFixed(1)}`;
    const dots = coords
      .map((c) => `<circle cx="${c.x.toFixed(1)}" cy="${c.y.toFixed(1)}" r="2.5" style="fill:var(--c-currency)" />`)
      .join("");

    return `
      <div style="margin-bottom:10px;">
        <p style="color:var(--text-dim); font-size:0.7rem; text-transform:uppercase; letter-spacing:0.04em; margin:0 0 4px;">Valor da conta ao longo do tempo</p>
        <svg viewBox="0 0 ${w} ${h}" style="width:100%; height:${h}px; display:block;" preserveAspectRatio="none">
          <polygon points="${areaPoints}" style="fill:var(--c-currency)" fill-opacity="0.12" stroke="none" />
          <polyline points="${points}" fill="none" style="stroke:var(--c-currency)" stroke-width="2" />
          ${dots}
        </svg>
      </div>
    `;
  }

  // Mostra o último snapshot guardado (sem recalcular) assim que a tab
  // abre — pedido do user: "não ter que estar sempre a fazer o cálculo",
  // e o breakdown item-a-item vem junto (não só o total, ver
  // account/mod.rs::get_latest_snapshot / db.rs::account_value_snapshot_items
  // — pedido do user 2026-09-11: "não é só guardado o valor final? e não o
  // dos items também?").
  async function loadCachedValue() {
    valueHistory = await fetchValueHistory();

    let cached;
    try {
      cached = await window.__TAURI__.core.invoke("get_latest_snapshot");
    } catch {
      cached = null;
    }
    if (!cached) return;

    const valueBox = container.querySelector("#stashes-currency-value");
    valueBox.style.display = "block";
    renderValueBox(valueBox, {
      totalPrimary: cached.total_primary,
      totalSecondary: cached.total_secondary,
      primaryCurrency: cached.primary_currency,
      secondaryCurrency: cached.secondary_currency,
      items: cached.items,
      tabs: null,
      takenAt: cached.taken_at,
    });
  }

  const priceGold = "var(--c-currency)";

  // % de variação entre os 2 últimos snapshots — badge estilo Maxroll
  // ("+15%") no card de valor total. <2 pontos = sem base de comparação.
  function computeChangePct(history) {
    if (history.length < 2) return null;
    const prev = history[history.length - 2].total_primary;
    const curr = history[history.length - 1].total_primary;
    if (!prev) return null;
    return ((curr - prev) / prev) * 100;
  }

  // Partilhado entre o breakdown fresco (renderCurrencyValue) e o cache
  // guardado em SQLite (loadCachedValue) — os dois mostram fila de cards
  // (estilo Maxroll: Net worth/Snapshots/Items) + gráfico + breakdown, só a
  // fonte dos dados muda (resultado vivo vs `account_value_snapshot_items`,
  // ver account/mod.rs::get_latest_snapshot). `tabs` só existe no cálculo
  // fresco (não persistido no snapshot) — `null` esconde essa secção e o
  // card de contagem de tabs.
  function renderValueBox(valueBox, { totalPrimary, totalSecondary, primaryCurrency, secondaryCurrency, items, tabs, takenAt }) {
    const change = computeChangePct(valueHistory);
    const cards = [
      {
        label: "Valor total",
        value: `${totalPrimary.toFixed(1)} ${primaryCurrency}`,
        sub: `~${totalSecondary.toFixed(2)} ${secondaryCurrency}`,
        extra: changeBadgeHtml(change),
      },
      {
        label: "Snapshots guardados",
        value: String(valueHistory.length),
        sub: takenAt ? `último: ${takenAt}` : "cálculo atual",
      },
      {
        label: "Items com preço",
        value: String(items.length),
        sub: "nesta lista",
      },
    ];
    if (tabs) {
      cards.push({
        label: "Tabs com valor",
        value: String(tabs.filter((t) => t.value > 0).length),
        sub: "currency-exchange",
      });
    }

    const tabsSection = tabs
      ? `<div style="margin-bottom:12px;">
           <p style="color:var(--text-dim); font-size:0.7rem; text-transform:uppercase; letter-spacing:0.04em; margin:0 0 6px;">Tabs</p>
           <div style="display:flex; flex-wrap:wrap; gap:6px;">
             ${
               tabs
                 .filter((t) => t.value > 0)
                 .sort((a, b) => b.value - a.value)
                 .map(
                   (t) => `
               <div style="display:flex; gap:6px; align-items:center; background:var(--bg); border-radius:4px; padding:4px 8px; font-size:0.78rem;">
                 <span style="color:var(--text);">${t.tab_name}</span>
                 <span style="color:${priceGold}; font-weight:600;">${t.value.toFixed(0)}</span>
               </div>`
                 )
                 .join("") || `<span style="color:var(--text-dim); font-size:0.8rem;">sem valor nas tabs.</span>`
             }
           </div>
         </div>`
      : "";

    valueBox.innerHTML = `
      <div style="background:var(--surface); border:1px solid var(--border-subtle); border-radius:8px; padding:14px 16px;">
        ${statCardsRowHtml(cards)}
        ${historyChartSvg(valueHistory)}
        ${tabsSection}
        <div id="value-items-table"></div>
      </div>
    `;

    renderSearchableTable(valueBox.querySelector("#value-items-table"), {
      rows: items,
      searchKeys: ["name"],
      searchPlaceholder: "Procurar item...",
      defaultPageSize: 15,
      emptyText: "sem items com preço encontrado.",
      columns: [
        { header: "", cell: (r) => (r.icon ? `<img class="cell-icon" src="${r.icon}" alt="" />` : "") },
        { header: "Item", cell: (r) => r.name },
        { header: "Qtd", align: "right", cell: (r) => r.quantity },
        { header: "Unit.", align: "right", cell: (r) => r.unit_value.toFixed(2) },
        { header: "Total", align: "right", cell: (r) => `<span style="color:${priceGold}; font-weight:700;">${r.total_value.toFixed(1)}</span>` },
      ],
    });
  }

  function renderCurrencyValue(valueBox, result) {
    renderValueBox(valueBox, {
      totalPrimary: result.total_primary,
      totalSecondary: result.total_secondary,
      primaryCurrency: result.primary_currency,
      secondaryCurrency: result.secondary_currency,
      items: result.items,
      tabs: result.tabs,
    });
  }

  // Todas as tabs (cache local, só pedidas uma vez ao login) e o último
  // resultado do cálculo de currency (null até o user clicar no botão) —
  // renderTabList usa os dois pra decidir o que mostrar em baixo.
  let allTabs = [];
  let currencyResult = null;

  async function loadTabs() {
    tabList.innerHTML = `<p style="color:var(--text-dim); font-size:0.85rem;">a carregar tabs...</p>`;
    try {
      allTabs = await window.__TAURI__.core.invoke("list_stash_tabs");
      renderTabList();
    } catch (err) {
      tabList.innerHTML = `<p style="color:var(--bad); font-size:0.85rem;">erro a listar tabs: ${err}</p>`;
      logError("stashes.list_tabs", err);
    }
  }

  // Tabs de tipo currency-exchange (já resumidas em cima) só aparecem aqui
  // se sobrar algum item sem preço nelas (ex.: um item qualquer largado
  // numa CurrencyStash) — clicar nessa tab mostra só os itens sem preço,
  // usando os dados já trazidos por calculateCurrencyValue (sem pedido novo
  // à API, poupa rate limit).
  function renderTabList() {
    if (allTabs.length === 0) {
      tabList.innerHTML = `<p style="color:var(--text-dim); font-size:0.85rem;">sem stash tabs nesta liga.</p>`;
      return;
    }

    const unpricedByTabId = new Map((currencyResult?.tabs ?? []).map((t) => [t.tab_id, t.unpriced_items]));

    const visibleTabs = allTabs.filter((t) => {
      if (!EXCHANGE_STASH_TYPES.includes(t.type_line)) return true;
      if (!currencyResult) return true; // ainda não calculou — mostra tudo
      const unpriced = unpricedByTabId.get(t.id);
      return unpriced && unpriced.length > 0;
    });

    if (visibleTabs.length === 0) {
      tabList.innerHTML = `<p style="color:var(--text-dim); font-size:0.85rem;">todas as tabs de currency já estão resumidas em cima.</p>`;
      return;
    }

    // 1 linha só (pedido do user 2026-09-11: "essas seleções de tab serem só
    // uma linha e não duas... com quantidade que tem fica uma lista
    // grande") — a GGG não manda ícone nenhum por tab, só a cor real que a
    // tab tem no jogo (`metadata.colour`, confirmado com curl direto
    // 2026-09-11 contra os 22 tabs reais da conta), usada aqui como swatch
    // — substitui o ícone que não existe E a 2a linha de texto. `type_line`
    // e o aviso de "só itens sem preço" viram `title` (tooltip ao passar o
    // rato) em vez de ocupar espaço vertical.
    tabList.innerHTML = visibleTabs
      .map((t) => {
        const unpriced = unpricedByTabId.has(t.id);
        const titleParts = [t.type_line, unpriced ? "só itens sem preço" : null].filter(Boolean);
        return `
      <button class="stash-tab-btn" data-tab-id="${t.id}" title="${titleParts.join(" · ")}"
        style="${btnStyle} text-align:left; display:flex; align-items:center; gap:8px; padding:6px 10px;">
        <span style="width:12px; height:12px; flex:0 0 12px; border-radius:3px; background:#${t.metadata?.colour ?? "3a3a3a"}; border:1px solid rgba(255,255,255,0.15);"></span>
        <span style="flex:1; min-width:0; overflow:hidden; text-overflow:ellipsis; white-space:nowrap;">${t.name}</span>
        ${unpriced ? `<span style="color:var(--text-dim); font-size:0.7rem; flex:0 0 auto;">●</span>` : ""}
      </button>`;
      })
      .join("");
    tabList.querySelectorAll(".stash-tab-btn").forEach((btn) => {
      btn.addEventListener("click", () => {
        tabList.querySelectorAll(".stash-tab-btn").forEach((b) => (b.style.borderColor = "var(--border)"));
        btn.style.borderColor = "var(--accent)";
        const unpriced = unpricedByTabId.get(btn.dataset.tabId);
        if (unpriced) {
          renderUnpricedItems(unpriced);
        } else {
          loadTabItems(btn.dataset.tabId);
        }
      });
    });
  }

  function renderUnpricedItems(items) {
    itemsBox.innerHTML = `
      <p style="color:var(--text-dim); font-size:0.8rem; margin-top:0;">Sem preço encontrado no poe.ninja pra estes — não entraram no total de cima.</p>
      <div id="unpriced-table"></div>
    `;
    renderSearchableTable(itemsBox.querySelector("#unpriced-table"), {
      rows: items,
      searchKeys: ["name"],
      searchPlaceholder: "Procurar item...",
      defaultPageSize: 25,
      emptyText: "tab vazia.",
      columns: [
        { header: "", cell: (it) => (it.icon ? `<img class="cell-icon" src="${it.icon}" alt="" />` : "") },
        { header: "Item", cell: (it) => it.name },
        { header: "Qtd", align: "right", cell: (it) => it.quantity },
      ],
    });
  }

  async function loadTabItems(id) {
    itemsBox.innerHTML = `<p style="color:var(--text-dim);">a carregar items...</p>`;
    try {
      // get_priced_stash_tab (não get_stash_tab) — tenta preço best-effort
      // por item (type_line, depois base_type) contra o mesmo dataset da
      // Currency Exchange. A maioria de items normais (uniques/rares/gems)
      // não bate — só mostra valor pra o que a economia da GGG cobre.
      const result = await window.__TAURI__.core.invoke("get_priced_stash_tab", { id });
      const items = result.tab.items || [];
      // Tabela densa (pedido do user 2026-09-11: "denser tabela, com pages
      // ... e pesquisar também nessas listas") — listas grandes (centenas
      // de items numa tab só) ficavam impossíveis de vasculhar como cards
      // soltos. Ícone vazio quando a GGG não devolve um (comum em rares),
      // resto da linha continua alinhado.
      renderSearchableTable(itemsBox, {
        rows: items,
        searchKeys: ["name", "type_line", "base_type"],
        searchPlaceholder: "Procurar item...",
        defaultPageSize: 25,
        emptyText: "tab vazia.",
        columns: [
          { header: "", cell: (it) => (it.icon ? `<img class="cell-icon" src="${it.icon}" alt="" />` : "") },
          {
            header: "Item",
            cell: (it) =>
              `<span style="color:${frameColor(it.frame_type)};">${it.name || it.type_line}</span>${
                it.name && it.base_type ? ` <span style="color:var(--text-dim); font-size:0.75rem;">(${it.base_type})</span>` : ""
              }`,
          },
          { header: "iLvl", align: "right", cell: (it) => it.ilvl || "—" },
          { header: "Stack", align: "right", cell: (it) => it.stack_size ?? "—" },
          { header: "Nota", cell: (it) => it.note ?? "" },
          {
            header: "Valor",
            align: "right",
            cell: (it) =>
              it.value != null
                ? `<span style="color:${priceGold}; font-weight:700;">${it.value.toFixed(1)} ${result.primary_currency}</span>`
                : `<span style="color:var(--text-dim);">—</span>`,
          },
        ],
      });
    } catch (err) {
      itemsBox.innerHTML = `<p style="color:var(--bad);">erro a carregar items: ${err}</p>`;
      logError("stashes.load_tab_items", err);
    }
  }

  (async () => {
    accountBox.innerHTML = `<p style="color:var(--text-dim);">a verificar sessão...</p>`;
    try {
      const profile = await window.__TAURI__.core.invoke("account_status");
      if (profile) {
        renderLoggedIn(profile);
        loadTabs();
        loadCachedValue();
      } else {
        renderLoggedOut();
      }
    } catch (err) {
      renderLoggedOut(String(err));
    }
  })();
}
