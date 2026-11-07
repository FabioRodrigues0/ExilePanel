// Línguas da interface (Settings → Language). O texto no código está em
// INGLÊS (língua por omissão); `t()` devolve a tradução da língua ativa se
// existir, senão o próprio inglês. Variáveis: t("Level {n}", { n: 90 }).
//
// Para traduzir um texto novo: escreve-o em inglês com t("…") e acrescenta a
// entrada em PT (abaixo). Texto sem entrada aparece em inglês — nunca parte.

const PT = {
  // Shell / navegação
  Dashboard: "Dashboard",
  Characters: "Personagens",
  Stashes: "Stashes",
  Settings: "Settings",
  "Hide sidebar": "Esconder barra lateral",
  "Show sidebar": "Mostrar barra lateral",

  // Settings → língua
  Language: "Língua",
  "Interface language. Game text (item names, mods, skills) stays in English, as in the game client.":
    "Língua da interface. O texto do jogo (nomes de items, mods, skills) fica em inglês, como no cliente do jogo.",
  English: "English",
  Portuguese: "Português",

  // Settings
  "Appearance": "Aparência",
  "Theme": "Tema",
  "Text contrast": "Contraste do texto",
  "Interface scale": "Escala da interface",
  "This PC only. Item tooltips, inventory, passive tree and the price check window always keep the game look.": "Só neste PC. Tooltips de items, inventário, passive tree e a janela de price check mantêm sempre o aspeto do jogo.",
  "Path of Exile account": "Conta Path of Exile",
  "Connect account": "Ligar conta",
  "Disconnect": "Desligar",
  "checking...": "a verificar...",
  "Needed to import characters and stashes from GGG's official API (OAuth).": "Necessária para importar personagens e stashes da API oficial da GGG (OAuth).",
  "Game": "Jogo",
  "Switches the trade API host (trade vs trade2) and the leagues listed below. Stashes always use the same request, but GGG only returns real data for PoE1 leagues for now.": "Troca o host da trade API (trade vs trade2) e as leagues listadas abaixo. Stashes usa sempre o mesmo request, só a GGG só devolve dados reais pra league PoE1 por agora.",
  "Active league": "League ativa",
  "Save": "Guardar",
  "Enabled": "Ativo",
  "In game: hover an item and press <code>Ctrl+C</code> — the price shows up on its own in a separate window. Runs in the background, it has no page of its own.": "No jogo: passa o rato num item e carrega <code>Ctrl+C</code> — o preço aparece sozinho numa janela à parte. Corre em segundo plano, não tem página própria.",
  "Trigger key": "Tecla de arranque",
  "Save key": "Guardar tecla",
  "The key forces a manual recheck (fallback), in case the clipboard isn't picked up automatically.": "A tecla força um recheck manual (fallback), caso o clipboard não seja apanhado automaticamente.",
  "Error logs": "Logs de erros",
  "Refresh": "Atualizar",
  "Clear": "Limpar",
  "Stored on this PC only (local SQLite) — helps diagnose errors without copying messages one by one.": "Guardado só neste PC (SQLite local) — ajuda a diagnosticar erros sem teres de copiar mensagem por mensagem.",
  "account error: {err}": "erro de conta: {err}",
  "opening the browser to authorise (up to 2 min)...": "a abrir o browser pra autorizar (até 2 min)...",
  "couldn't list leagues ({err}) — showing only the current one": "não consegui listar leagues ({err}) — a mostrar só a atual",
  "error loading settings: {err}": "erro a carregar settings: {err}",
  "switching game...": "a trocar de jogo...",
  "active game: {game} · league: {league}": "jogo ativo: {game} · league: {league}",
  "active league: {league}": "league ativa: {league}",
  "active hotkey: {key}": "hotkey ativa: {key}",
  "no stored errors.": "sem erros guardados.",
  "error loading logs: {err}": "erro a carregar logs: {err}",
  "Delete all error logs stored on this PC?": "Apagar todos os logs de erro guardados neste PC?",
  "error clearing logs: {err}": "erro a limpar logs: {err}",
  "Connected as {name}": "Ligado como {name}",
  "Not connected.": "Não ligado.",
  "price check on": "price check ligado",
  "price check off": "price check desligado",
  "error: {err}": "erro: {err}",
  "saving...": "a guardar...",

  // Personagens
  "Search by name or class...": "Procurar por nome ou classe...",
  "Import from account": "Importar da conta",
  "Import from PoB": "Importar do PoB",
  "Build code (Path of Building → Import/Export Build → \"Generate\", pobb.in, poe.ninja)":
    "Código da build (Path of Building → Import/Export Build → \"Generate\", pobb.in, poe.ninja)",
  "Name (e.g. Totem Grim)": "Nome (ex. Totem Grim)",
  Import: "Importar",
  "Back to the character list": "Voltar à lista de personagens",
  Equipment: "Equipamento",
  Skills: "Skills",
  "Passive tree": "Passive tree",
  "View build": "Ver build",
  "Opens this character's calculations (the build)": "Abre os cálculos desta personagem (a build)",
  "Update from GGG": "Atualizar da GGG",
  Relink: "Religar",
  "Links the items/passives to the game data again (after updating the Admin)":
    "Liga outra vez os items/passives aos dados de jogo (depois de atualizar o Admin)",
  "Delete local": "Apagar local",
  "lvl {level} {cls} · {league} · {date}": "nv {level} {cls} · {league} · {date}",
  "Weapon set": "Weapon set",
  "Flasks and charms": "Flasks e charms",
  Other: "Outros",
  "Jewels in the tree": "Jewels na árvore",
  "Socketed in items": "Socketados nos items",
  "Socketed in items (runes, abyss…)": "Socketados nos items (runas, abyss…)",
  Points: "Pontos",
  "Weapon set {n}": "Weapon set {n}",
  "Cluster jewels": "Cluster jewels",
  Masteries: "Masteries",
  "Alternate ascendancy": "Ascendancy alternativa",
  "Quest stats ({n})": "Stats de quests ({n})",
  "Search node or stat...": "Procurar node ou stat...",
  Fit: "Ajustar",
  Power: "Power",
  off: "desligado",
  "Power Report (like PoB): colours the nodes by what they give to this stat and lists the best":
    "Power Report (como o PoB): pinta os nós pelo que dão a este stat e lista os melhores",
  "loading the tree...": "a carregar a árvore...",
  "{n} nodes": "{n} nodes",
  "Most gain": "Mais ganho",
  "Per point": "Por ponto",
  "node gain ÷ points to get there (approximate: ignores what the path nodes give)":
    "ganho do nó ÷ pontos até lá (aproximado: não conta o que os nós do caminho dão)",
  "Allocated worth the most": "Alocados que mais valem",
  "computing {done}/{total}…": "a calcular {done}/{total}…",
  "Centre in the tree": "Centrar na árvore",
  "{n} pts": "{n} pts",

  "Weapon": "Arma",
  "Offhand": "Mão secundária",
  "Weapon (swap)": "Arma (troca)",
  "Offhand (swap)": "Mão secundária (troca)",
  "Helmet": "Capacete",
  "Body armour": "Armadura",
  "Gloves": "Luvas",
  "Boots": "Botas",
  "Amulet": "Amuleto",
  "Left ring": "Anel esq.",
  "Right ring": "Anel dir.",
  "Ring 3": "Anel 3",
  "Belt": "Cinto",
  "lvl {n}": "nv {n}",
  "No skills.": "Sem skills.",
  "No {game} characters.": "Sem personagens {game}.",
  "Nothing found for \"{q}\".": "Nada encontrado para \"{q}\".",
  "Show less": "Ver menos",
  "Show all ({n})": "Ver todas ({n})",
  "Level": "Nível",
  "Class": "Classe",
  "League": "Liga",
  "Equipped items": "Items equipados",
  "Skill groups": "Grupos de skills",
  "Passive points": "Pontos de passiva",
  "Main skills": "Skills principais",
  "imported {date}": "importada {date}",
  "Open character →": "Abrir personagem →",
  "Hover an item to see it; click to pin.": "Passa o rato num item pra ver; clica pra fixar.",
  "{n} nodes converted": "{n} nodes convertidos",
  "Using offline data (exported pack), may be outdated — no connection to the Admin DB: {why}": "A usar dados offline (pacote exportado), podem estar desatualizados — sem ligação à BD do Admin: {why}",
  "importing {name} from GGG...": "a importar {name} da GGG...",
  "{name} imported, but not linked to the game data (the Calculator needs it): {err}": "{name} importada, mas não ligada aos dados de jogo (a Calculator precisa disso): {err}",
  "{name} imported and linked": "{name} importada e ligada",
  "import error: {err}": "erro a importar: {err}",
  "paste the PoB build code": "cola o código da build do PoB",
  "give the build a name": "dá um nome à build",
  "importing {name} from PoB...": "a importar {name} do PoB...",
  "{name} imported as a {game} build — switch the game in Settings to see it.": "{name} importada como build de {game} — muda o jogo em Settings para a veres.",
  "Warnings: {list}": "Avisos: {list}",
  "{name} imported, but not linked to the game data: {err}": "{name} importada, mas não ligada aos dados de jogo: {err}",
  "{name} imported from PoB and linked.": "{name} importada do PoB e ligada.",
  "PoB import error: {err}": "erro a importar do PoB: {err}",
  "linking to the game data...": "a ligar aos dados de jogo...",
  "linked: {a}/{b} lines with stat line ({p}%), {c}/{d} item lines with an identified mod ({q}%), {g}/{gt} gems, {n}/{nt} passives": "ligada: {a}/{b} linhas com stat line ({p}%), {c}/{d} linhas de items com mod identificado ({q}%), {g}/{gt} gems, {n}/{nt} passives",
  "link error: {err}": "erro a ligar: {err}",
  "delete error: {err}": "erro a apagar: {err}",
  "error reading saved characters: {err}": "erro a ler personagens guardadas: {err}",
  "checking account...": "a verificar conta...",
  "account error: {err} — connect the account in Settings.": "erro de conta: {err} — liga a conta em Settings.",
  "{n} in the account": "{n} na conta",
  "already imported": "já importada",
  "click to import": "clica p/ importar",
  "list error: {err}": "erro a listar: {err}",
  "importing {name}...": "a importar {name}...",
  "{name} imported": "{name} importada",

  // Stats (contribuição)
  "Average damage": "Dano médio",
  "Life": "Vida",
  "Strength": "Força",
  "Dexterity": "Destreza",
  "Intelligence": "Inteligência",
  "Fire res.": "Res. fogo",
  "Cold res.": "Res. frio",
  "Lightning res.": "Res. raio",
  "Chaos res.": "Res. chaos",
  "Life regen": "Regen vida",
  "Mana regen": "Regen mana",
  "Movement speed": "Vel. movimento",
  "Spell damage": "Dano de feitiço",
  "Cast speed": "Vel. de cast",
  "Max. rage": "Rage máx.",

  // Tooltips da árvore / contribuição
  "Allocate only this node:": "Alocar só este nó:",
  "Remove only this node:": "Retirar só este nó:",
  "On click: allocates only this node (1 point).": "Ao clicar: aloca só este nó (1 ponto).",
  "On click: removes only this node (1 point).": "Ao clicar: retira só este nó (1 ponto).",
  "On click: removes {n} nodes (this + the ones depending on it):": "Ao clicar: retira {n} nós (este + os que dependem dele):",
  "On click: allocates the path ({n} points):": "Ao clicar: aloca o caminho ({n} pontos):",
  "Anchored ({n} pts)": "Ancorados ({n} pts)",
  "Path ({n} pts)": "Caminho ({n} pts)",
  "If you remove this source you lose:": "Se remover esta fonte perdes:",
  "Contribution… ⏳": "Contribuição… ⏳",
  "no measurable effect": "sem efeito mensurável",
  "node power: {done}/{total}": "power dos nós: {done}/{total}",
  Allocated: "Alocado",
  "Weapon set 1": "Weapon set 1",
  "Weapon set 2": "Weapon set 2",
  "Class start": "Início de classe",
  "Jewel socket": "Jewel socket",
  "Cluster jewel": "Cluster jewel",
  "no stats": "sem stats",
  "{n} possible effects": "{n} efeitos possíveis",
  "Was: {name} · ": "Era: {name} · ",
  "From the radius of: {list}": "Do raio de: {list}",
};

const DICTS = { pt: PT };
let current = "en";

export function setLang(lang) {
  current = DICTS[lang] ? lang : "en";
  document.documentElement.lang = current;
}

export function getLang() {
  return current;
}

export function t(text, vars) {
  let out = (DICTS[current] && DICTS[current][text]) || text;
  if (vars) out = out.replace(/\{(\w+)\}/g, (m, k) => (vars[k] !== undefined ? String(vars[k]) : m));
  return out;
}

/** Traduz os elementos estáticos do HTML marcados com `data-i18n` (texto) /
 *  `data-i18n-title` (title). */
export function translateDom(root = document) {
  root.querySelectorAll("[data-i18n]").forEach((el) => (el.textContent = t(el.dataset.i18n)));
  root.querySelectorAll("[data-i18n-title]").forEach((el) => (el.title = t(el.dataset.i18nTitle)));
}
