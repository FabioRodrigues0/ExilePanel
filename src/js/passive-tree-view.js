// Desenho da passive tree em canvas (versão vetorial — decisão do user
// 2026-10-18: "vetorial primeiro", estilo maxroll; ícones/arte do jogo numa
// 2ª passagem). Geometria (x/y dos nodes, arcos das ligações) vem pronta do
// pacote de dados (`get_passive_tree`, calculada no Admin como o PoB faz).
//
// Mostra a árvore principal + a ascendancy da personagem (as outras
// ascendancies ficam escondidas). Alocado = dourado; no PoE2 os nodes dos
// weapon sets ficam vermelho (set 1) / verde (set 2), como no PoB2.
// Rato: arrastar = mover, roda = zoom no cursor, passar por cima = tooltip.
import { CONTRIB_LABEL, contributionHtml, esc, placeTip, statLabel } from "./poe-item.js";
import { t } from "./i18n.js";

const RADIUS = { normal: 26, notable: 42, keystone: 58, jewel_socket: 40, mastery: 44, class_start: 90, ascendancy_start: 30, attribute: 26 };
const COLORS = {
  bg: "#07080a",
  edge: "#3d3628",
  edgeAlloc: "#c9a24d",
  node: "#1a1814",
  nodeBorder: "#6e624c",
  alloc: "#d8b25c",
  allocBorder: "#fbe3a1",
  set1: "#d0573a",
  set2: "#4faa58",
  match: "#4fc3ff",
};

function nodeRadius(n) {
  return RADIUS[n.type] ?? 26;
}

// Caminho mais curto entre os dois ângulos (o arco nunca passa de 180º).
function shortestArc(a1, a2) {
  let d = a2 - a1;
  while (d > Math.PI) d -= 2 * Math.PI;
  while (d < -Math.PI) d += 2 * Math.PI;
  return d < 0;
}

// ---------- Arte (sprites servidos por gamedata://, ver gamedata.rs) ----------
//
// Tamanhos como o PoB desenha:
//   - PoE1: meia-largura = px * 1.33 unidades da árvore (`DrawAsset`).
//   - PoE2: meia-largura fixa por tipo de node (`GetNodeTargetSize` do PoB2),
//     [ícone, moldura]; fundos usam o w/h que a árvore dá.
const POE2_SIZES = {
  normal: [37, 54], attribute: [37, 54], notable: [54, 80], keystone: [82, 120], jewel_socket: [76, 76],
  ascNormal: [37, 80], ascNotable: [54, 100], ascendancy_start: [0, 50],
};
// Molduras por tipo e estado (nomes dos assets do jogo).
const FRAMES = {
  normal: ["PSSkillFrame", "PSSkillFrameActive"],
  attribute: ["PSSkillFrame", "PSSkillFrameActive"],
  notable: ["NotableFrameUnallocated", "NotableFrameAllocated"],
  keystone: ["KeystoneFrameUnallocated", "KeystoneFrameAllocated"],
  jewel_socket: ["JewelFrameUnallocated", "JewelFrameAllocated"],
  ascNormal: ["AscendancyFrameSmallNormal", "AscendancyFrameSmallAllocated"],
  ascNotable: ["AscendancyFrameLargeNormal", "AscendancyFrameLargeAllocated"],
};
// Índice de classe do PoE1 (classStartIndex) -> arte do centro.
const POE1_CLASS_ART = ["centerscion", "centermarauder", "centerranger", "centerwitch", "centerduelist", "centertemplar", "centershadow"];

function spriteBase() {
  // Windows/Android servem protocolos próprios como http://<nome>.localhost.
  return /Windows|Android/.test(navigator.userAgent) ? "http://gamedata.localhost/" : "gamedata://localhost/";
}

// Lista Lua convertida (array, ou objeto "1".."N") -> array por ordem.
function luaList(v) {
  if (Array.isArray(v)) return v;
  if (v && typeof v === "object") return Object.keys(v).sort((a, b) => a - b).map((k) => v[k]);
  return [];
}

// Ângulos por órbita — mesma regra do PoB (CalcOrbitAngles): 16 nodes =
// múltiplos de 30º/45º, 40 = de 10º/45º, senão uniforme. PoE2 traz a
// tabela pronta em `orbitAnglesByOrbit`.
function orbitGeometry(constants) {
  const radii = luaList(constants?.orbitRadii);
  const explicit = luaList(constants?.orbitAnglesByOrbit).map(luaList);
  if (explicit.length) return { radii, angles: explicit };
  const deg = (n) =>
    n === 16
      ? [0, 30, 45, 60, 90, 120, 135, 150, 180, 210, 225, 240, 270, 300, 315, 330]
      : n === 40
        ? [0, 10, 20, 30, 40, 45, 50, 60, 70, 80, 90, 100, 110, 120, 130, 135, 140, 150, 160, 170, 180, 190, 200, 210, 220, 225, 230, 240, 250, 260, 270, 280, 290, 300, 310, 315, 320, 330, 340, 350]
        : Array.from({ length: n + 1 }, (_, i) => (360 * i) / Math.max(1, n));
  return { radii, angles: luaList(constants?.skillsPerOrbit).map((n) => deg(n).map((d) => (d * Math.PI) / 180)) };
}

// Nodes dos cluster jewels da personagem: vêm em `passives.jewel_data[x].subgraph`
// (grupos com x/y + nodes com órbita, formato da árvore), não no pacote.
// Ids prefixados com "c:" (as chaves do subgraph podem colidir com ids da
// árvore); `in`/`out` que não são do subgraph apontam pro socket da árvore.
// Alocados = `hashes_ex`.
function clusterSubgraphs(constants, jewelData, hashesEx) {
  const { radii, angles } = orbitGeometry(constants);
  const nodes = [], edges = [], allocated = new Set((hashesEx ?? []).map((k) => `c:${k}`));
  // Duas passagens: um cluster médio/pequeno encaixado num grande liga-se
  // a um socket que está noutro subgraph.
  const pos = new Map();
  // Um cluster encaixado aponta pro `skill` id do socket pai (ex. "6910"),
  // não pra chave dele no subgraph ("157").
  const socketBySkill = new Map();
  const subgraphs = Object.values(jewelData ?? {}).map((j) => j?.subgraph).filter(Boolean);
  for (const sg of subgraphs) {
    for (const [key, n] of Object.entries(sg.nodes ?? {})) {
      const g = sg.groups?.[n.group];
      if (!g) continue;
      const r = radii[n.orbit] ?? 0;
      const a = angles[n.orbit]?.[n.orbitIndex] ?? 0;
      const x = g.x + Math.sin(a) * r, y = g.y - Math.cos(a) * r;
      pos.set(key, { x, y, group: n.group, orbit: n.orbit, g });
      if (n.isJewelSocket && n.skill) socketBySkill.set(String(n.skill), key);
      nodes.push({
        id: `c:${key}`,
        name: n.name ?? "",
        type: n.isKeystone ? "keystone" : n.isNotable ? "notable" : n.isJewelSocket ? "jewel_socket" : n.isMastery ? "mastery" : "normal",
        asc: null,
        x,
        y,
        stats: n.stats ?? [],
        choices: [],
        icon: n.icon,
        cluster: true,
      });
    }
  }
  const ref = (k) => {
    k = String(k);
    if (pos.has(k)) return `c:${k}`;
    if (socketBySkill.has(k)) return `c:${socketBySkill.get(k)}`;
    return Number(k);
  };
  for (const sg of subgraphs) {
    for (const [key, n] of Object.entries(sg.nodes ?? {})) {
      const a = pos.get(key);
      if (!a) continue;
      for (const other of n.out ?? []) {
        const b = pos.get(String(other));
        let arc = null;
        if (b && a.group === b.group && a.orbit === b.orbit && a.orbit > 0) {
          arc = [a.g.x, a.g.y, radii[a.orbit], Math.atan2(a.y - a.g.y, a.x - a.g.x), Math.atan2(b.y - a.g.y, b.x - a.g.x)];
        }
        edges.push({ a: `c:${key}`, b: ref(other), arc });
      }
      // `in` vindo de fora do subgraph = socket pai (árvore ou outro cluster).
      for (const other of n.in ?? []) {
        if (!(sg.nodes ?? {})[other]) edges.push({ a: ref(other), b: `c:${key}`, arc: null });
      }
    }
  }
  return { nodes, edges, allocated };
}

// `tree` = resposta de get_passive_tree; `alloc` = { hashes, set1, set2,
// masteryEffects, ascendancy, jewelData, hashesEx }. Devolve { destroy, search(texto), fit }.
// Jewels que dão stats aos passives no raio — Time-Lost do PoE2 ("Small/
// Notable Passive Skills in Radius also grant X") e do PoE1 ("Passive Skills
// in Radius also grant X", ex. Light of Meaning). Regras do PoB: Small =
// small normal (não atributo), Notable = notable, sem tipo = tudo menos
// keystone/socket/início de classe. Jewels de anel (`radiusMin`) só afetam
// a coroa. As linhas entram como `added` (cor de crafted na tooltip).
const RADIUS_GRANT = /^(?:(Small|Notable) )?Passive Skills in Radius also grant:? (.+)$/i;
const plainText = (s) => String(s ?? "").replace(/\[([^\]|]+)\|([^\]]+)\]/g, "$2").replace(/\[([^\]]+)\]/g, "$1");

function applyRadiusGrants(nodes, byId, jewels) {
  for (const j of jewels) {
    const sock = byId.get(j.socket);
    if (!sock || !j.item) continue;
    const mods = ["implicitMods", "explicitMods", "craftedMods", "enchantMods", "fracturedMods", "desecratedMods"]
      .flatMap((k) => j.item[k] ?? [])
      .flatMap((m) => plainText(typeof m === "string" ? m : m?.description).split("\n"));
    const grants = mods.map((l) => l.trim().match(RADIUS_GRANT)).filter(Boolean).map((m) => ({ kind: m[1]?.toLowerCase() ?? null, text: m[2] }));
    if (!grants.length) continue;
    const name = j.item.name || j.item.typeLine;
    for (let i = 0; i < nodes.length; i++) {
      const n = nodes[i];
      if (n.asc || n.cluster || ["keystone", "jewel_socket", "class_start", "ascendancy_start", "mastery", "proxy", "only_image"].includes(n.type)) continue;
      const d = Math.hypot(n.x - sock.x, n.y - sock.y);
      if (d > j.radius || d <= j.radiusMin) continue;
      const lines = grants.filter((g) => !g.kind || (g.kind === "small" ? n.type === "normal" : n.type === g.kind)).map((g) => g.text);
      if (!lines.length) continue;
      const copy = { ...n, stats: [...(n.stats ?? []), ...lines], added: [...(n.added ?? []), ...lines], grantedBy: [...(n.grantedBy ?? []), name] };
      nodes[i] = copy;
      byId.set(n.id, copy);
    }
  }
}

export function mountPassiveTree(host, tree, alloc, game, opts = {}) {
  host.innerHTML = `
    <div style="position:relative; width:100%; height:100%; overflow:hidden; background:${COLORS.bg}; border:1px solid #3d3122;">
      <canvas style="display:block; width:100%; height:100%; cursor:grab;"></canvas>
      <div class="tree-tip" style="position:fixed; pointer-events:none; display:none; z-index:50;"></div>
    </div>`;
  const canvas = host.querySelector("canvas");
  const tip = host.querySelector(".tree-tip");
  const ctx = canvas.getContext("2d");

  const allocated = new Set(alloc.hashes ?? []);
  const set1 = new Set(alloc.set1 ?? []);
  const set2 = new Set(alloc.set2 ?? []);
  const visibleAsc = new Set([alloc.ascendancy, alloc.alternateAscendancy].filter(Boolean));
  const clusters = clusterSubgraphs(tree.constants, alloc.jewelData, alloc.hashesEx);
  for (const id of clusters.allocated) allocated.add(id);
  // Timeless Jewels (get_character_timeless): nodes convertidos ganham o
  // nome/stats/ícone novos; `timelessOf` lembra que jewel os mudou.
  const timeless = alloc.timeless ?? {};
  const overrides = timeless.overrides ?? {};
  // Overrides da GGG (atributo escolhido nos nodes "+5 to any Attribute").
  const gggOverrides = alloc.overrides ?? {};
  const timelessJewels = timeless.jewels ?? [];
  const legionSizes = timeless.legion_sprites ?? {};
  // Jewels com raio (Timeless, Time-Lost, Diamond, Prismatic...): a API dá
  // `jewel_data[x].radius` (e `radiusMin` nas de anel); `x` é o índice em
  // `tree.jewel_slots` -> node do socket.
  const slots = luaList(tree.jewel_slots);
  const timelessSockets = new Set(timelessJewels.map((j) => j.socket));
  const radiusJewels = Object.entries(alloc.jewelData ?? {})
    .filter(([, d]) => d?.radius)
    .map(([x, d]) => ({
      socket: slots[Number(x)], radius: d.radius, radiusMin: d.radiusMin ?? 0,
      item: (alloc.jewels ?? []).find((it) => String(it.x) === x),
    }))
    .filter((j) => j.socket != null)
    .map((j) => ({ ...j, timeless: timelessSockets.has(j.socket) }));
  const baseNodes = tree.nodes
    .filter((n) => !n.asc || visibleAsc.has(n.asc))
    .map((n) => {
      const o = overrides[n.id];
      return o ? { ...n, name: o.name, stats: o.stats, added: o.added, legionIcon: o.replaced ? o.icon : null, original: n.name } : n;
    });
  const nodes = [...baseNodes, ...clusters.nodes];
  const byId = new Map(nodes.map((n) => [n.id, n]));
  applyRadiusGrants(nodes, byId, radiusJewels);
  const edges = [...tree.edges, ...clusters.edges].filter((e) => byId.has(e.a) && byId.has(e.b));
  let matches = new Set();

  // Enquadra a árvore principal (ascendancies podem estar longe do centro).
  const main = nodes.filter((n) => !n.asc && !n.cluster);
  const xs = main.map((n) => n.x), ys = main.map((n) => n.y);
  const bounds = { minX: Math.min(...xs), maxX: Math.max(...xs), minY: Math.min(...ys), maxY: Math.max(...ys) };
  const view = { x: 0, y: 0, scale: 0.05 };
  let width = 0, height = 0, dpr = 1;

  function fit() {
    const w = bounds.maxX - bounds.minX, h = bounds.maxY - bounds.minY;
    view.scale = Math.min(width / w, height / h) * 0.95;
    view.x = (bounds.minX + bounds.maxX) / 2;
    view.y = (bounds.minY + bounds.maxY) / 2;
  }

  const toScreen = (x, y) => [(x - view.x) * view.scale + width / 2, (y - view.y) * view.scale + height / 2];
  const toTree = (sx, sy) => [(sx - width / 2) / view.scale + view.x, (sy - height / 2) / view.scale + view.y];

  function nodeColor(n) {
    if (set1.has(n.id)) return COLORS.set1;
    if (set2.has(n.id)) return COLORS.set2;
    return allocated.has(n.id) ? COLORS.alloc : null;
  }

  // Imagens carregadas à medida que são precisas; redesenha quando chegam.
  const sizes = tree.sprite_sizes ?? {};
  const images = new Map();
  function sprite(key, version = tree.art_version) {
    const known = version === "legion" ? legionSizes : sizes;
    if (!key || !known[key]) return null;
    const cacheKey = `${version}|${key}`;
    let entry = images.get(cacheKey);
    if (!entry) {
      const img = new Image();
      entry = { img, ok: false };
      img.onload = () => {
        entry.ok = true;
        redraw();
      };
      img.src = `${spriteBase()}sprite/${version === "legion" ? timeless.source ?? tree.source : tree.source}/${game}/${version}/${encodeURIComponent(key)}`;
      images.set(cacheKey, entry);
    }
    return entry.ok ? entry.img : null;
  }
  // Meia-largura/altura em unidades da árvore.
  const half = (key) => {
    const [w, h] = sizes[key] ?? [0, 0];
    return [w * 1.33, h * 1.33];
  };

  // Personagem PoE1: arte do centro da classe dela (classe da ascendancy).
  const ascClass = tree.ascendancies?.find((a) => a.id === alloc.ascendancy)?.class_name ?? alloc.ascendancy;
  const POE1_CLASSES = ["Scion", "Marauder", "Ranger", "Witch", "Duelist", "Templar", "Shadow"];
  const charClassIndex = POE1_CLASSES.indexOf(ascClass);

  function frameKind(n) {
    if (n.asc && (n.type === "normal" || n.type === "notable")) return n.type === "notable" ? "ascNotable" : "ascNormal";
    return n.type;
  }

  // Desenha a arte de um node; false = não há arte (cai no vetorial).
  function drawNodeArt(n, sx, sy, on) {
    const s = view.scale;
    const kind = frameKind(n);
    let iconKey = null, frameKey = null, iconHalf = 0, frameHalf = 0;
    if (game === "poe2") {
      // Início de classe no PoE2 não tem arte de node (o PoB2 desenha-o
      // praticamente invisível) — não se desenha.
      if (n.type === "class_start") return true;
      const sz = POE2_SIZES[kind];
      if (!sz) return false;
      iconKey = n.icon ? `skills:${n.icon}` : null;
      const own = n.art?.overlay;
      const names = FRAMES[kind];
      frameKey = own ? `asset:${on ? own.alloc : own.unalloc}` : names ? `asset:${names[on ? 1 : 0]}` : null;
      [iconHalf, frameHalf] = sz;
    } else {
      if (n.type === "class_start") {
        const idx = (n.class_start ?? [])[0];
        frameKey = `asset:${idx === charClassIndex ? POE1_CLASS_ART[idx] : "PSStartNodeBackgroundInactive"}`;
      } else if (n.type === "ascendancy_start") {
        frameKey = "asset:AscendancyMiddle";
      } else if (n.type === "mastery") {
        iconKey = on && n.art?.activeIcon ? `masteryActiveSelected:${n.art.activeIcon}` : n.art?.inactiveIcon ? `masteryInactive:${n.art.inactiveIcon}` : `mastery:${n.icon}`;
      } else if (n.type === "jewel_socket") {
        frameKey = `asset:${FRAMES.jewel_socket[on ? 1 : 0]}`;
      } else if (FRAMES[kind]) {
        iconKey = n.icon ? `${n.type === "keystone" ? "keystone" : n.type === "notable" ? "notable" : "normal"}${on ? "Active" : "Inactive"}:${n.icon}` : null;
        frameKey = `asset:${FRAMES[kind][on ? 1 : 0]}`;
      }
      iconHalf = iconKey ? half(iconKey)[0] : 0;
      frameHalf = frameKey ? half(frameKey)[0] : 0;
    }
    // Node convertido por Timeless: ícone do passive novo (folha `legion`),
    // desenhado no tamanho do ícone original.
    let icon = sprite(iconKey);
    if (n.legionIcon) {
      const cat = n.type === "keystone" ? "keystone" : n.type === "notable" ? "notable" : "normal";
      const legion = sprite(`${cat}${on ? "Active" : "Inactive"}:${n.legionIcon}`, "legion") ?? sprite(`${cat}Active:${n.legionIcon}`, "legion");
      if (legion) {
        icon = legion;
        if (!iconHalf) iconHalf = game === "poe2" ? POE2_SIZES[kind]?.[0] ?? 37 : { keystone: 70, notable: 50, normal: 35 }[cat];
      }
    }
    const frameImg = sprite(frameKey);
    if (!icon && !frameImg) return false;
    if (icon) {
      const r = iconHalf * s;
      ctx.save();
      ctx.beginPath();
      ctx.arc(sx, sy, r, 0, Math.PI * 2);
      ctx.clip();
      ctx.drawImage(icon, sx - r, sy - r, r * 2, r * 2);
      // PoE2 só tem os ícones ativos — não alocado = escurecido.
      if (game === "poe2" && !on) {
        ctx.fillStyle = "rgba(0,0,0,0.55)";
        ctx.fill();
      }
      ctx.restore();
    }
    if (frameImg) {
      const [fw, fh] = game === "poe2" ? [frameHalf, frameHalf] : half(frameKey);
      ctx.drawImage(frameImg, sx - fw * s, sy - fh * s, fw * 2 * s, fh * 2 * s);
    }
    return true;
  }

  // Fundos dos grupos (PoE1) e arte da ascendancy da personagem.
  function drawBackgrounds() {
    const s = view.scale;
    for (const b of tree.backgrounds ?? []) {
      if (b.asc && !visibleAsc.has(b.asc)) continue;
      const key = `asset:${b.image}`;
      const [pw, ph] = b.w ? [b.w, b.h] : half(key);
      const [sx, sy] = toScreen(b.x, b.y);
      const w = pw * s, h = ph * s;
      if (sx + w < 0 || sy + h * 2 < 0 || sx - w > width || sy - h * 2 > height) continue;
      const img = sprite(key);
      if (!img) continue;
      if (b.half) {
        // Meia imagem (metade de cima) + a mesma espelhada em baixo.
        ctx.drawImage(img, sx - w, sy - h * 2, w * 2, h * 2);
        ctx.save();
        ctx.translate(sx, sy);
        ctx.scale(1, -1);
        ctx.drawImage(img, -w, -h * 2, w * 2, h * 2);
        ctx.restore();
      } else {
        ctx.drawImage(img, sx - w, sy - h, w * 2, h * 2);
      }
    }
  }

  let frame = 0;
  // Valor do stat escolhido p/ um nó (delta do scan; alocado = o que perdes,
  // em positivo, p/ o heatmap/ranking falarem a mesma língua).
  function powerOf(id) {
    const d = scanned.get(id)?.find((x) => x.stat === powerStat);
    if (!d) return 0;
    return isAlloc(id) ? -d.delta : d.delta;
  }
  let powerMax = 0;
  // Preview do clique (como o PoB): nós que o clique ALOCA (verde) ou RETIRA
  // (vermelho), com as ligações. Definido no hover (`tooltip`).
  let preview = null; // { set: Set<id>, add: bool }
  function traceEdge(e) {
    const a = byId.get(e.a), b = byId.get(e.b);
    if (!a || !b) return;
    if (e.arc) {
      const [cx, cy, r, a1, a2] = e.arc;
      const [sx, sy] = toScreen(cx, cy);
      const [ax, ay] = toScreen(a.x, a.y);
      ctx.moveTo(ax, ay);
      ctx.arc(sx, sy, r * view.scale, a1, a2, shortestArc(a1, a2));
    } else {
      const [ax, ay] = toScreen(a.x, a.y), [bx, by] = toScreen(b.x, b.y);
      ctx.moveTo(ax, ay);
      ctx.lineTo(bx, by);
    }
  }
  function draw() {
    frame = 0;
    if (powerStat) {
      powerMax = 0;
      for (const id of scanned.keys()) powerMax = Math.max(powerMax, Math.abs(powerOf(id)));
    }
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.fillStyle = COLORS.bg;
    ctx.fillRect(0, 0, width, height);
    ctx.lineCap = "round";
    // Arte só quando os nodes já têm tamanho no ecrã (senão pontos).
    const detailed = view.scale > 0.06 && Object.keys(sizes).length > 0;
    if (detailed) drawBackgrounds();
    // Raio de cada jewel com raio (Timeless a dourado, as outras a azul);
    // jewels de anel (`radiusMin`) pintam só a coroa.
    for (const j of radiusJewels) {
      const sock = byId.get(j.socket);
      if (!sock) continue;
      const [sx, sy] = toScreen(sock.x, sock.y);
      const rgb = j.timeless ? "201,162,77" : "120,170,230";
      ctx.beginPath();
      ctx.arc(sx, sy, j.radius * view.scale, 0, Math.PI * 2);
      if (j.radiusMin) ctx.arc(sx, sy, j.radiusMin * view.scale, 0, Math.PI * 2, true);
      ctx.fillStyle = `rgba(${rgb},0.06)`;
      ctx.fill();
      ctx.lineWidth = Math.max(1, 6 * view.scale);
      ctx.strokeStyle = `rgba(${rgb},0.55)`;
      ctx.beginPath();
      ctx.arc(sx, sy, j.radius * view.scale, 0, Math.PI * 2);
      ctx.stroke();
      if (j.radiusMin) {
        ctx.beginPath();
        ctx.arc(sx, sy, j.radiusMin * view.scale, 0, Math.PI * 2);
        ctx.stroke();
      }
    }

    // Ligações: primeiro as normais, por cima as alocadas.
    for (const pass of [false, true]) {
      ctx.beginPath();
      for (const e of edges) {
        const on = (allocated.has(e.a) || set1.has(e.a) || set2.has(e.a)) && (allocated.has(e.b) || set1.has(e.b) || set2.has(e.b));
        if (on !== pass) continue;
        const a = byId.get(e.a), b = byId.get(e.b);
        if (e.arc) {
          const [cx, cy, r, a1, a2] = e.arc;
          const [sx, sy] = toScreen(cx, cy);
          const [ax, ay] = toScreen(a.x, a.y);
          ctx.moveTo(ax, ay);
          ctx.arc(sx, sy, r * view.scale, a1, a2, shortestArc(a1, a2));
        } else {
          const [ax, ay] = toScreen(a.x, a.y), [bx, by] = toScreen(b.x, b.y);
          ctx.moveTo(ax, ay);
          ctx.lineTo(bx, by);
        }
      }
      ctx.strokeStyle = pass ? COLORS.edgeAlloc : COLORS.edge;
      ctx.lineWidth = Math.max(1, (pass ? 14 : 9) * view.scale);
      ctx.stroke();
    }

    // Linhas dos weapon sets (PoE2) por cima, na cor do set e mais grossas —
    // senão parecem pontos normais (pedido do user 2026-11-07).
    for (const [members, col] of [[set1, COLORS.set1], [set2, COLORS.set2]]) {
      if (!members.size) continue;
      ctx.beginPath();
      for (const e of edges) {
        if (!(members.has(e.a) && members.has(e.b))) continue;
        const a = byId.get(e.a), b = byId.get(e.b);
        if (!a || !b) continue;
        if (e.arc) {
          const [cx, cy, r, a1, a2] = e.arc;
          const [sx, sy] = toScreen(cx, cy);
          const [ax, ay] = toScreen(a.x, a.y);
          ctx.moveTo(ax, ay);
          ctx.arc(sx, sy, r * view.scale, a1, a2, shortestArc(a1, a2));
        } else {
          const [ax, ay] = toScreen(a.x, a.y), [bx, by] = toScreen(b.x, b.y);
          ctx.moveTo(ax, ay);
          ctx.lineTo(bx, by);
        }
      }
      ctx.strokeStyle = col;
      ctx.lineWidth = Math.max(2, 16 * view.scale);
      ctx.stroke();
    }

    if (preview) {
      const inP = (id) => preview.set.has(id);
      const anchor = (id) => inP(id) || isAlloc(id) || id === startNode;
      ctx.beginPath();
      for (const e of edges) {
        if (!(inP(e.a) || inP(e.b))) continue;
        // alocar: ligações do caminho (e a que o prende aos alocados);
        // retirar: as que ficam desligadas.
        if (preview.add ? anchor(e.a) && anchor(e.b) : (inP(e.a) && (inP(e.b) || isAlloc(e.b))) || (inP(e.b) && isAlloc(e.a))) traceEdge(e);
      }
      ctx.strokeStyle = preview.add ? "rgba(90,230,110,0.95)" : "rgba(240,80,70,0.95)";
      ctx.lineWidth = Math.max(2, 16 * view.scale);
      ctx.stroke();
    }

    for (const n of nodes) {
      if (n.type === "proxy" || n.type === "only_image") continue;
      const [sx, sy] = toScreen(n.x, n.y);
      const r = Math.max(1.5, nodeRadius(n) * view.scale);
      if (sx < -r || sy < -r || sx > width + r || sy > height + r) continue;
      const color = nodeColor(n);
      const on = allocated.has(n.id) || set1.has(n.id) || set2.has(n.id) || (n.type === "class_start" && (n.class_start ?? [])[0] === charClassIndex);
      if (detailed && drawNodeArt(n, sx, sy, on)) {
        // Weapon sets (PoE2): anel colorido por cima da arte.
        if (set1.has(n.id) || set2.has(n.id)) {
          ctx.beginPath();
          ctx.arc(sx, sy, r * 1.1, 0, Math.PI * 2);
          ctx.lineWidth = Math.max(2, r * 0.18);
          ctx.strokeStyle = color;
          ctx.stroke();
        }
      } else {
      ctx.beginPath();
      if (n.type === "mastery" || n.type === "jewel_socket") {
        // Masteries/jewels: anel (como os "buracos" no jogo).
        ctx.arc(sx, sy, r, 0, Math.PI * 2);
        ctx.fillStyle = color ? color : "#0d0c0a";
        ctx.fill();
        ctx.lineWidth = Math.max(1, r * 0.25);
        ctx.strokeStyle = color ? COLORS.allocBorder : n.type === "mastery" ? "#3a3428" : "#6b5d45";
        ctx.stroke();
      } else {
        ctx.arc(sx, sy, r, 0, Math.PI * 2);
        ctx.fillStyle = color ?? COLORS.node;
        ctx.fill();
        ctx.lineWidth = Math.max(1, r * (n.type === "keystone" || n.type === "notable" ? 0.22 : 0.15));
        ctx.strokeStyle = color ? COLORS.allocBorder : n.type === "keystone" ? "#8a7550" : n.type === "notable" ? "#776646" : COLORS.nodeBorder;
        ctx.stroke();
      }
      }
      if (preview?.set.has(n.id)) {
        ctx.beginPath();
        ctx.arc(sx, sy, r * 1.25 + 2, 0, Math.PI * 2);
        ctx.lineWidth = Math.max(2, r * 0.3);
        ctx.strokeStyle = preview.add ? "#5ae66e" : "#f05046";
        ctx.stroke();
      }
      if (powerStat && powerMax > 0) {
        const pv = powerOf(n.id);
        if (pv) {
          // Não alocado: verde = ganho (vermelho se piora). Alocado: laranja =
          // quanto perdes ao tirá-lo. Intensidade ∝ |valor| / máximo.
          const k = Math.min(1, Math.abs(pv) / powerMax);
          const rgb = isAlloc(n.id) ? "255,150,40" : pv > 0 ? "80,220,90" : "230,70,60";
          ctx.beginPath();
          ctx.arc(sx, sy, r * 1.35 + 2, 0, Math.PI * 2);
          ctx.fillStyle = `rgba(${rgb},${(0.18 + 0.62 * k).toFixed(3)})`;
          ctx.fill();
        }
      }
      if (matches.has(n.id)) {
        ctx.beginPath();
        ctx.arc(sx, sy, r + Math.max(3, r * 0.5), 0, Math.PI * 2);
        ctx.lineWidth = 2;
        ctx.strokeStyle = COLORS.match;
        ctx.stroke();
      }
    }
  }
  const redraw = () => {
    if (!frame) frame = requestAnimationFrame(draw);
  };

  function resize() {
    const rect = canvas.getBoundingClientRect();
    dpr = window.devicePixelRatio || 1;
    width = rect.width;
    height = rect.height;
    canvas.width = Math.round(width * dpr);
    canvas.height = Math.round(height * dpr);
    redraw();
  }

  // Node debaixo do rato (o maior raio ganha em empate).
  function hit(sx, sy) {
    const [tx, ty] = toTree(sx, sy);
    let best = null, bestD = Infinity;
    for (const n of nodes) {
      if (n.type === "proxy" || n.type === "only_image") continue;
      const d = Math.hypot(n.x - tx, n.y - ty);
      const r = Math.max(nodeRadius(n), 6 / view.scale);
      if (d <= r && d < bestD) {
        best = n;
        bestD = d;
      }
    }
    return best;
  }

  // Contribuição % por nó (item 4). Grafo p/ o CAMINHO: um nó às vezes precisa
  // de vários pontos p/ lá chegar — mostra o nó em si E o caminho todo (total +
  // por-ponto), como o PoB. Alocado → quanto perdes ao tirar o nó / tirar todos
  // os que dependem dele; não alocado → ganho do nó / de alocar o caminho todo.
  const adj = new Map();
  for (const e of edges) {
    if (!adj.has(e.a)) adj.set(e.a, []);
    if (!adj.has(e.b)) adj.set(e.b, []);
    adj.get(e.a).push(e.b);
    adj.get(e.b).push(e.a);
  }
  const isAlloc = (id) => allocated.has(id) || set1.has(id) || set2.has(id);
  // Nó de início = o class_start desta personagem. POE1_CLASSES só serve PoE1;
  // robusto p/ ambos: o class_start cujo vizinho está alocado (a árvore cresce
  // dali). O próprio start não está em `allocated` (o jogo aloca-o implícito).
  const startNode =
    nodes.find((n) => n.type === "class_start" && (adj.get(n.id) ?? []).some((nb) => isAlloc(nb)))?.id ??
    nodes.find((n) => n.type === "class_start" && (n.class_start ?? [])[0] === charClassIndex)?.id;
  const numericIds = (arr) => arr.filter((x) => typeof x === "number");
  // Caminho mais curto de nós NÃO alocados até um nó alocado (os que terias de
  // alocar). BFS no grafo; para no 1º alocado. Devolve os não-alocados (incl. id).
  function addPath(id) {
    if (isAlloc(id)) return [id];
    const prev = new Map([[id, null]]);
    const queue = [id];
    let target = null;
    while (queue.length && target == null) {
      const cur = queue.shift();
      for (const nb of adj.get(cur) ?? []) {
        if (prev.has(nb)) continue;
        const node = byId.get(nb);
        if (!node || ["proxy", "only_image"].includes(node.type)) continue;
        if ((node.asc || ["class_start", "ascendancy_start"].includes(node.type)) && !isAlloc(nb)) continue;
        prev.set(nb, cur);
        if (isAlloc(nb)) { target = nb; break; }
        queue.push(nb);
      }
    }
    if (target == null) return [id];
    const path = [];
    for (let cur = prev.get(target); cur != null; cur = prev.get(cur)) path.push(cur);
    return path;
  }
  // Nós que ficam desligados se tirares este (dependentes). Só conta o que está
  // no MESMO componente do nó (senão ascendancy/clusters alocados à parte
  // inflavam a conta). Tira o nó, divide esse componente; fica o lado do início
  // (ou o maior, se o início não for detetável no poe2), os outros = dependentes.
  function removeDepends(id) {
    if (id === startNode || !isAlloc(id)) return [id];
    // 1. componente alocado que contém o nó.
    const inComp = new Set([id]);
    {
      const q = [id];
      while (q.length) {
        const cur = q.shift();
        for (const nb of adj.get(cur) ?? []) if (isAlloc(nb) && !inComp.has(nb)) { inComp.add(nb); q.push(nb); }
      }
    }
    // 2. tira o nó; sub-componentes do resto.
    const comp = new Map();
    let ci = 0;
    for (const s of inComp) {
      if (s === id || comp.has(s)) continue;
      const q = [s];
      comp.set(s, ci);
      while (q.length) {
        const cur = q.shift();
        for (const nb of adj.get(cur) ?? []) if (nb !== id && inComp.has(nb) && !comp.has(nb)) { comp.set(nb, ci); q.push(nb); }
      }
      ci++;
    }
    if (ci <= 1) return [id]; // tirar não desliga nada
    const sizes = new Array(ci).fill(0);
    for (const c of comp.values()) sizes[c]++;
    // o lado a manter = o do início (se conhecido), senão o maior.
    let keep = sizes.indexOf(Math.max(...sizes));
    if (startNode != null && comp.has(startNode)) keep = comp.get(startNode);
    const dep = [id];
    for (const [node, c] of comp) if (c !== keep && typeof node === "number") dep.push(node);
    return dep;
  }
  function pathSummaryHtml(deltas, count, allocatedNode) {
    if (!deltas || !deltas.length || count <= 1) return "";
    const head = deltas.find((d) => ["CombinedDPS", "EffectiveDPS", "DPS", "AverageDamage"].includes(d.stat)) || deltas[0];
    const num = (v) => (Math.abs(v) >= 100 ? Math.round(v) : Math.round(v * 10) / 10).toLocaleString("pt-PT");
    const label = allocatedNode ? t("Anchored ({n} pts)", { n: count }) : t("Path ({n} pts)", { n: count });
    return `<div class="contrib-path ${head.delta >= 0 ? "pos" : "neg"}">${label}: ${head.delta >= 0 ? "+" : ""}${num(head.delta)} ${esc(statLabel(head.stat))} <span class="contrib-pct">(${num(head.delta / count)}/pt)</span></div>`;
  }
  const nodeCache = new Map();
  let hoveredNodeId = null;
  let lastTip = null; // {n, sx, sy} do tooltip visível (p/ re-render)
  // F2: power de cada nó calculado em BACKGROUND ao abrir a árvore
  // (`node_power_scan`); o hover usa-o logo, sem pedir nada.
  const scanned = new Map();
  // Power Report (v1, como o PoB): stat escolhido → heatmap + top nós.
  let powerStat = null;
  const scanDist = new Map(); // nó → distância (pontos) aos alocados
  // Cada pedido = 1-2 recálculos completos no backend. Só pede quando o rato
  // PARA ~150 ms num nó (como o PoB Redux) — varrer a árvore não gera calcs.
  const HOVER_SETTLE_MS = 150;
  let settleTimer = 0;
  let settleId = null;
  function entryFor(n) {
    const key = String(n.id);
    let v = nodeCache.get(key);
    if (!v) {
      const allocatedNode = isAlloc(n.id);
      let pathNodes = [n.id];
      try {
        pathNodes = numericIds(allocatedNode ? removeDepends(n.id) : addPath(n.id));
      } catch (err) {
        console.warn("tree path", err);
      }
      v = { single: scanned.get(n.id) ?? "pending", path: pathNodes.length > 1 ? undefined : null, count: pathNodes.length, pathNodes, allocatedNode, fetching: false };
      nodeCache.set(key, v);
    }
    return v;
  }
  // Pede o que falta (single se o scan ainda não chegou lá; caminho sempre
  // on-demand). SINGLE e CAMINHO em paralelo, independentes.
  function fetchMissing(n, v) {
    if (v.fetching) return;
    v.fetching = true;
    const rerender = () => { if (hoveredNodeId === n.id && lastTip) tooltip(lastTip.n, lastTip.sx, lastTip.sy); };
    if (v.single === "pending") {
      const single = v.allocatedNode ? [[], [n.id]] : [[n.id], []];
      opts.nodePower(...single).then((d) => { v.single = d || []; rerender(); }).catch(() => { v.single = []; rerender(); });
    }
    if (v.path === undefined) {
      const pathArgs = v.allocatedNode ? [[], v.pathNodes] : [v.pathNodes, []];
      opts.nodePower(...pathArgs).then((d) => { v.path = d; rerender(); }).catch(() => { v.path = null; });
    }
  }
  function nodeContribHtml(n, sx, sy) {
    if (typeof n.id !== "number" || !opts.nodePower) return ""; // cluster/jewel: sem power
    const v = entryFor(n);
    if ((v.single === "pending" || v.path === undefined) && !v.fetching && settleId !== n.id) {
      clearTimeout(settleTimer);
      settleId = n.id;
      settleTimer = setTimeout(() => {
        settleId = null;
        if (hoveredNodeId === n.id) fetchMissing(n, v);
      }, HOVER_SETTLE_MS);
    }
    // Como o PoB: verde = o que ganhas, vermelho = o que perdes. Primeiro só
    // este nó; depois o que o CLIQUE faz de facto (aloca o caminho todo /
    // retira este nó e os que dependem dele), se for mais do que o nó.
    const single = contributionHtml(v.single === "pending" ? "pending" : v.single, v.allocatedNode ? t("Remove only this node:") : t("Allocate only this node:"));
    if (v.count <= 1) return single + `<div class="contrib-note">${v.allocatedNode ? t("On click: removes only this node (1 point).") : t("On click: allocates only this node (1 point).")}</div>`;
    const clickHead = v.allocatedNode
      ? t("On click: removes {n} nodes (this + the ones depending on it):", { n: v.count })
      : t("On click: allocates the path ({n} points):", { n: v.count });
    return single + contributionHtml(v.path === undefined ? "pending" : v.path ?? [], clickHead) + pathSummaryHtml(v.path, v.count, v.allocatedNode);
  }

  function tooltip(n, sx, sy) {
    if (!n) {
      tip.style.display = "none";
      hoveredNodeId = null;
      lastTip = null;
      clearTimeout(settleTimer);
      settleId = null;
      if (preview) {
        preview = null;
        redraw();
      }
      return;
    }
    if (hoveredNodeId !== n.id) {
      // Preview do clique: só nós "a sério" (não sockets de cluster, etc.).
      const v = typeof n.id === "number" && n.type !== "class_start" && n.type !== "ascendancy_start" ? entryFor(n) : null;
      preview = v ? { set: new Set(v.pathNodes), add: !v.allocatedNode } : null;
      redraw();
    }
    hoveredNodeId = n.id;
    lastTip = { n, sx, sy };
    const text = (s) => esc(s).replace(/\n/g, "<br>");
    const added = new Set(n.added ?? []);
    // Nó com escolha de atributo (+5 to any Attribute): mostra o escolhido.
    const ggg = gggOverrides[n.id];
    const nodeStats = ggg?.stats?.length ? ggg.stats : n.stats ?? [];
    const lines = nodeStats.map((s) => `<div class="poe-mod ${added.has(s) ? "crafted" : "explicit"}">${text(s)}</div>`);
    const conquered = timelessJewels.find((j) => overrides[n.id] && (() => {
      const sock = byId.get(j.socket);
      return sock && j.radius && Math.hypot(sock.x - n.x, sock.y - n.y) <= j.radius;
    })()) ?? (overrides[n.id] ? timelessJewels[0] : null);
    if (overrides[n.id]) {
      lines.push(`<div class="poe-sep"></div><div class="poe-descr">${overrides[n.id].replaced ? t("Was: {name} · ", { name: esc(n.original) }) : ""}${esc(conquered?.item_name ?? "Timeless Jewel")}${conquered ? ` (${esc(conquered.conqueror)} ${conquered.seed})` : ""}</div>`);
    }
    if (n.grantedBy?.length) {
      lines.push(`<div class="poe-sep"></div><div class="poe-descr">${t("From the radius of: {list}", { list: n.grantedBy.map(esc).join(", ") })}</div>`);
    }
    // Mastery alocada: mostra o efeito escolhido.
    const effectId = alloc.masteryEffects?.[n.id];
    const chosen = effectId != null ? (n.choices ?? []).find((c) => c.id === effectId) : null;
    if (chosen) lines.push(...(chosen.stats ?? []).map((s) => `<div class="poe-mod crafted">${text(s)}</div>`));
    else if (n.type === "mastery" && n.choices?.length) lines.push(`<div class="poe-descr">${t("{n} possible effects", { n: n.choices.length })}</div>`);
    if (n.type === "attribute" && n.choices?.length && !ggg) lines.push(...n.choices.map((c) => `<div class="poe-prop">${esc(c.name)}: ${esc((c.stats ?? []).join(", "))}</div>`));
    const state = set1.has(n.id) ? t("Weapon set 1") : set2.has(n.id) ? t("Weapon set 2") : allocated.has(n.id) ? t("Allocated") : "";
    const typeLabel = n.cluster ? t("Cluster jewel") : { keystone: "Keystone", notable: "Notable", mastery: "Mastery", jewel_socket: t("Jewel socket"), ascendancy_start: "Ascendancy", class_start: t("Class start") }[n.type] ?? "";
    tip.innerHTML = `
      <div class="poe-tooltip ${n.type === "keystone" || n.type === "notable" ? "unique" : "normal"}" style="width:340px;">
        <div class="poe-header"><div>${esc(n.name)}</div></div>
        <div class="poe-body">
          ${typeLabel || state ? `<div class="poe-prop">${[typeLabel, n.asc, state].filter(Boolean).map(esc).join(" · ")}</div><div class="poe-sep"></div>` : ""}
          ${lines.join("") || `<div class="poe-descr">${t("no stats")}</div>`}
          ${nodeContribHtml(n, sx, sy)}
        </div>
      </div>`;
    tip.style.display = "block";
    // `fixed` + limitado ao ECRÃ: antes era absolute dentro do quadro da árvore
    // (overflow:hidden) e ficava cortado nas bordas do quadro.
    const crect = canvas.getBoundingClientRect();
    placeTip(tip, crect.left + sx, crect.top + sy);
  }

  let drag = null;
  canvas.addEventListener("mousedown", (e) => {
    drag = { x: e.clientX, y: e.clientY, vx: view.x, vy: view.y };
    canvas.style.cursor = "grabbing";
  });
  const onUp = () => {
    drag = null;
    canvas.style.cursor = "grab";
  };
  const onMove = (e) => {
    const rect = canvas.getBoundingClientRect();
    // Se o canvas mudou de tamanho desde o último resize (ex. um aviso/info
    // inserido por baixo empurrou o layout), o backing fica esticado e o hit
    // dá desalinhado (tooltip só aparece um pouco abaixo do ponto). Re-sincroniza.
    if (!drag && (Math.abs(rect.width - width) > 0.5 || Math.abs(rect.height - height) > 0.5)) resize();
    if (drag) {
      view.x = drag.vx - (e.clientX - drag.x) / view.scale;
      view.y = drag.vy - (e.clientY - drag.y) / view.scale;
      tip.style.display = "none";
      preview = null;
      hoveredNodeId = null;
      redraw();
      return;
    }
    if (e.target !== canvas) return;
    const sx = e.clientX - rect.left, sy = e.clientY - rect.top;
    tooltip(hit(sx, sy), sx, sy);
  };
  window.addEventListener("mouseup", onUp);
  window.addEventListener("mousemove", onMove);
  canvas.addEventListener("mouseleave", () => tooltip(null));
  canvas.addEventListener(
    "wheel",
    (e) => {
      e.preventDefault();
      const rect = canvas.getBoundingClientRect();
      const sx = e.clientX - rect.left, sy = e.clientY - rect.top;
      const [tx, ty] = toTree(sx, sy);
      view.scale = Math.min(2, Math.max(0.01, view.scale * Math.exp(-e.deltaY * 0.0015)));
      // Mantém o ponto debaixo do cursor no mesmo sítio.
      view.x = tx - (sx - width / 2) / view.scale;
      view.y = ty - (sy - height / 2) / view.scale;
      redraw();
    },
    { passive: false }
  );

  // ---- F2: scan de power em background ----
  // Alocados → "tirar"; não alocados (árvore principal + a ascendência da
  // personagem) → "alocar", por ordem de distância aos alocados (os mais
  // prováveis de ser vistos chegam primeiro).
  let stopScan = null;
  const scanStatus = document.createElement("div");
  scanStatus.style.cssText = "position:absolute; left:8px; bottom:6px; font-size:11px; color:#a89a7a; pointer-events:none; text-shadow:0 1px 2px #000;";
  canvas.parentElement.appendChild(scanStatus);
  if (opts.nodePowerScan) {
    const POWER_TYPES = new Set(["normal", "notable", "keystone", "attribute"]);
    const eligible = (n) => typeof n.id === "number" && POWER_TYPES.has(n.type) && !n.cluster && (!n.asc || visibleAsc.has(n.asc));
    const remove = nodes.filter((n) => eligible(n) && isAlloc(n.id) && n.id !== startNode).map((n) => n.id);
    const dist = scanDist;
    const queue = [];
    for (const n of nodes) if (isAlloc(n.id) || n.id === startNode) { dist.set(n.id, 0); queue.push(n.id); }
    for (let i = 0; i < queue.length; i++) {
      const cur = queue[i];
      for (const nb of adj.get(cur) ?? []) {
        if (dist.has(nb)) continue;
        const node = byId.get(nb);
        if (!node || ["proxy", "only_image", "class_start", "ascendancy_start"].includes(node.type)) continue;
        if (node.asc && !visibleAsc.has(node.asc)) continue;
        dist.set(nb, dist.get(cur) + 1);
        queue.push(nb);
      }
    }
    const add = nodes
      .filter((n) => eligible(n) && !isAlloc(n.id))
      .sort((a, b) => (dist.get(a.id) ?? 1e9) - (dist.get(b.id) ?? 1e9))
      .map((n) => n.id);
    stopScan = opts.nodePowerScan(add, remove, (batch) => {
      for (const [ids, deltas] of batch.results) {
        for (const id of ids) {
          scanned.set(id, deltas);
          const v = nodeCache.get(String(id));
          if (v && v.single === "pending") v.single = deltas;
        }
        if (hoveredNodeId != null && ids.includes(hoveredNodeId) && lastTip) tooltip(lastTip.n, lastTip.sx, lastTip.sy);
      }
      scanStatus.textContent = batch.finished ? "" : t("node power: {done}/{total}", batch);
      if (powerStat) redraw();
      opts.onPower?.({ done: batch.done, total: batch.total, finished: batch.finished });
    });
  }

  const observer = new ResizeObserver(() => resize());
  observer.observe(canvas);
  resize();
  fit();
  redraw();

  return {
    centerOn(x, y, scale) {
      view.x = x;
      view.y = y;
      if (scale) view.scale = scale;
      redraw();
    },
    fit() {
      fit();
      redraw();
    },
    // Destaca nodes cujo nome ou stats contêm o texto; devolve quantos.
    search(text) {
      const q = text.trim().toLowerCase();
      matches = new Set(
        q ? nodes.filter((n) => n.name.toLowerCase().includes(q) || (n.stats ?? []).some((s) => s.toLowerCase().includes(q))).map((n) => n.id) : []
      );
      redraw();
      return matches.size;
    },
    // ---- Power Report ----
    /** Stats com resultados no scan, os mais comuns primeiro (headline à cabeça). */
    powerStats() {
      const count = new Map();
      for (const ds of scanned.values()) for (const d of ds) count.set(d.stat, (count.get(d.stat) ?? 0) + 1);
      const head = ["CombinedDPS", "EffectiveDPS", "DPS", "AverageDamage", "TotalDot"];
      return [...count.entries()]
        .sort((a, b) => (head.includes(b[0]) - head.includes(a[0])) || b[1] - a[1])
        .map(([stat, n]) => ({ stat, label: statLabel(stat), nodes: n }));
    },
    setPowerStat(stat) {
      powerStat = stat || null;
      redraw();
    },
    /** Top nós p/ o stat: não alocados por ganho e por ponto (≈ ganho/distância); alocados por perda. */
    topNodes(stat, n = 20) {
      const prev = powerStat;
      powerStat = stat;
      const rows = [];
      for (const id of scanned.keys()) {
        const node = byId.get(id);
        const v = powerOf(id);
        if (!node || !v) continue;
        const alloc = isAlloc(id);
        const dist = alloc ? 0 : scanDist.get(id) ?? null;
        rows.push({ id, name: node.name, type: node.type, alloc, power: v, dist, perPt: !alloc && dist ? v / dist : null });
      }
      powerStat = prev;
      const gains = rows.filter((r) => !r.alloc && r.power > 0);
      return {
        best: [...gains].sort((a, b) => b.power - a.power).slice(0, n),
        perPoint: gains.filter((r) => r.perPt != null).sort((a, b) => b.perPt - a.perPt).slice(0, n),
        allocated: rows.filter((r) => r.alloc).sort((a, b) => b.power - a.power).slice(0, n),
      };
    },
    /** Centra a vista num nó e destaca-o. */
    focus(id) {
      const n = byId.get(id);
      if (!n) return;
      view.x = n.x;
      view.y = n.y;
      view.scale = Math.max(view.scale, 0.25);
      matches = new Set([id]);
      redraw();
    },
    destroy() {
      stopScan?.();
      clearTimeout(settleTimer);
      observer.disconnect();
      window.removeEventListener("mouseup", onUp);
      window.removeEventListener("mousemove", onMove);
    },
  };
}
