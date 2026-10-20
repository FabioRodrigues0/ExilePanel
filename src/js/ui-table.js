// Tabela densa + procura + paginação, reutilizável em qualquer lista de
// items da app — pedido do user 2026-09-11 ("denser tabela, com pages em
// alguns casos fica a lista muito grande, e mete pra se poder pesquisar
// também nessas listas"), inspirado na tabela do PoeStash (linhas
// compactas, ícone inline) e na paginação do dashboard Maxroll/PoExchange
// ("Visible rows [15] · Page 1 of 25").
//
// `columns`: array de `{ header, cell(row) -> html, align?: "right" }`.
// `searchKeys`: campos do row a comparar (case-insensitive, substring) —
// omitir esconde a caixa de procura (lista pequena, não vale a pena).
export function renderSearchableTable(
  host,
  { rows, columns, searchKeys, searchPlaceholder = "Procurar...", pageSizeOptions = [15, 50, 100], defaultPageSize = 15, emptyText = "sem items." }
) {
  let search = "";
  let page = 1;
  let pageSize = defaultPageSize;

  function filteredRows() {
    if (!searchKeys || !search.trim()) return rows;
    const q = search.trim().toLowerCase();
    return rows.filter((r) => searchKeys.some((k) => String(r[k] ?? "").toLowerCase().includes(q)));
  }

  function render() {
    const filtered = filteredRows();
    const totalPages = Math.max(1, Math.ceil(filtered.length / pageSize));
    if (page > totalPages) page = totalPages;
    const start = (page - 1) * pageSize;
    const pageRows = filtered.slice(start, start + pageSize);

    const searchBar = searchKeys
      ? `<input type="text" class="st-search" placeholder="${searchPlaceholder}" value="${search.replace(/"/g, "&quot;")}"
           style="flex:1; max-width:260px; padding:5px 10px; background:var(--surface); border:1px solid var(--border-subtle); color:var(--text); border-radius:6px; font-size:0.8rem;" />`
      : `<span></span>`;

    host.innerHTML = `
      <div style="display:flex; justify-content:space-between; align-items:center; gap:10px; margin-bottom:6px;">
        ${searchBar}
        <span style="color:var(--text-dim); font-size:0.75rem; white-space:nowrap;">${filtered.length} linha(s)${filtered.length !== rows.length ? ` (de ${rows.length})` : ""}</span>
      </div>
      <div style="overflow-x:auto; border:1px solid var(--border-subtle); border-radius:6px;">
        <table class="dense-table">
          <thead><tr>${columns.map((c) => `<th${c.align === "right" ? ' style="text-align:right;"' : ""}>${c.header}</th>`).join("")}</tr></thead>
          <tbody>
            ${
              pageRows.length
                ? pageRows.map((r) => `<tr>${columns.map((c) => `<td${c.align === "right" ? ' style="text-align:right;"' : ""}>${c.cell(r)}</td>`).join("")}</tr>`).join("")
                : `<tr><td colspan="${columns.length}" style="color:var(--text-dim); text-align:center; padding:14px 8px;">${emptyText}</td></tr>`
            }
          </tbody>
        </table>
      </div>
      <div style="display:flex; justify-content:space-between; align-items:center; gap:10px; margin-top:8px; font-size:0.78rem; color:var(--text-dim);">
        <div style="display:flex; align-items:center; gap:6px;">
          <span>Linhas:</span>
          <select class="st-pagesize" style="padding:3px 6px; background:var(--surface); border:1px solid var(--border-subtle); color:var(--text); border-radius:4px;">
            ${pageSizeOptions.map((n) => `<option value="${n}" ${n === pageSize ? "selected" : ""}>${n}</option>`).join("")}
          </select>
        </div>
        <div style="display:flex; align-items:center; gap:10px;">
          <button class="st-prev" ${page <= 1 ? "disabled" : ""} style="background:transparent; border:1px solid var(--border-subtle); color:var(--text); border-radius:4px; padding:2px 8px; cursor:pointer;">‹</button>
          <span>Página ${page} de ${totalPages}</span>
          <button class="st-next" ${page >= totalPages ? "disabled" : ""} style="background:transparent; border:1px solid var(--border-subtle); color:var(--text); border-radius:4px; padding:2px 8px; cursor:pointer;">›</button>
        </div>
      </div>
    `;

    const searchInput = host.querySelector(".st-search");
    if (searchInput) {
      searchInput.addEventListener("input", (e) => {
        search = e.target.value;
        page = 1;
        const caret = e.target.selectionStart;
        render();
        // innerHTML redraw perde foco/cursor — devolve os dois pra não
        // interromper quem está a escrever a meio da pesquisa.
        const reInput = host.querySelector(".st-search");
        reInput.focus();
        reInput.setSelectionRange(caret, caret);
      });
    }
    host.querySelector(".st-pagesize").addEventListener("change", (e) => {
      pageSize = Number(e.target.value);
      page = 1;
      render();
    });
    const prevBtn = host.querySelector(".st-prev");
    const nextBtn = host.querySelector(".st-next");
    prevBtn.addEventListener("click", () => {
      page = Math.max(1, page - 1);
      render();
    });
    nextBtn.addEventListener("click", () => {
      page = Math.min(totalPages, page + 1);
      render();
    });
  }

  render();
}

// Card de estatística única (número grande + label + sub-texto opcional) —
// inspirado na fila de cards do dashboard Maxroll/PoExchange (Net worth /
// Income / Snapshot count). `extra` é HTML livre (ex.: badge de variação %).
export function statCardHtml({ label, value, sub, extra }) {
  return `
    <div style="flex:1; min-width:150px; background:var(--surface); border:1px solid var(--border-subtle); border-radius:8px; padding:12px 14px;">
      <div style="color:var(--text-dim); font-size:0.7rem; text-transform:uppercase; letter-spacing:0.04em; margin-bottom:6px;">${label}</div>
      <div style="display:flex; align-items:baseline; gap:6px; flex-wrap:wrap;">
        <span style="color:var(--text); font-size:1.15rem; font-weight:700;">${value}</span>
        ${extra ?? ""}
      </div>
      ${sub ? `<div style="color:var(--text-dim); font-size:0.72rem; margin-top:2px;">${sub}</div>` : ""}
    </div>
  `;
}

export function statCardsRowHtml(cards) {
  return `<div style="display:flex; gap:10px; flex-wrap:wrap; margin-bottom:14px;">${cards.map(statCardHtml).join("")}</div>`;
}

// Badge de variação % (verde/vermelho) — mesmo padrão do Maxroll ("+15%").
export function changeBadgeHtml(pct) {
  if (pct == null || !Number.isFinite(pct)) return "";
  const positive = pct >= 0;
  const color = positive ? "var(--ok)" : "var(--bad)";
  return `<span style="color:${color}; font-size:0.78rem; font-weight:600;">${positive ? "▲" : "▼"} ${Math.abs(pct).toFixed(1)}%</span>`;
}
