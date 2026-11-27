// Tab Calculator (2026-10-20) — stats da personagem, como a tab Calcs do PoB,
// com o aspeto da janela "Character" do PoE2. O cálculo é todo em Rust
// (src-tauri/src/calc.rs) e só lê as tabelas ligadas no import
// (character_mod_lines & cia.) — esta tab só mostra.
import { logError } from "../../log.js";
import { t } from "../../i18n.js";
import { contributionHtml, esc, itemTooltipHtml, placeTip, rarityOf } from "../../poe-item.js";

const invoke = (...a) => window.__TAURI__.core.invoke(...a);

let lastCharacter = null;
// Gems cruas da personagem (nome -> item da gem), p/ o tooltip do Build mostrar
// EXATAMENTE o tooltip do jogo (Requires/Experience/flavour), igual à tab
// Personagens. Preenchido em calculate() a partir de get_saved_character.
let gemMap = new Map();
// Acordeões abertos (por chave), pra não fecharem ao recalcular.
const openKeys = new Set();

// `d` = casas decimais máximas (regen, crit, APS têm decimais).
const fmt = (v, d = 0) =>
  Number.isFinite(v) ? (Math.round(v * 10 ** d) / 10 ** d || 0).toLocaleString("pt-PT", { maximumFractionDigits: d }) : "—";
const signed = (v, d = 0) => (v > 0 ? `+${fmt(v, d)}` : fmt(v, d));

// Caixas grandes do topo, como a janela "Character" do PoE2: [chave, rótulo, classe css].
const RESOURCES = [
  ["Life", "Life", "life"],
  ["EnergyShield", "Energy Shield", "es"],
  ["Mana", "Mana", "mana"],
  ["Spirit", "Spirit", "spirit"],
  ["Ward", "Ward", "ward"],
];
const DEFENCES = [
  ["Armour", "Armour", "armour"],
  ["Evasion", "Evasion", "evasion"],
  ["Block", "Block", "block"],
];
const DAMAGE_TYPES = { Physical: ["Physical", "phys"], Fire: ["Fire", "fire"], Cold: ["Cold", "cold"], Lightning: ["Lightning", "lightning"], Chaos: ["Chaos", "chaos"] };
const RESISTS = [
  ["Fire", "Fire", "fire"],
  ["Cold", "Cold", "cold"],
  ["Lightning", "Lightning", "lightning"],
  ["Chaos", "Chaos", "chaos"],
];

function row(key, label, cls, value) {
  return `<div class="calc-row ${cls}" data-stat="${key}"><span class="k">${esc(label)}</span><span class="v">${value}</span></div>`;
}

// Secção em acordeão (fechada por omissão). `key` identifica-a entre recálculos.
function section(title, rows, key = `s:${title}`) {
  const body = rows.filter(Boolean).join("");
  return body
    ? `<details class="calc-section" data-key="${esc(key)}" ${openKeys.has(key) ? "open" : ""}><summary class="calc-section-title">${esc(t(title))}</summary>${body}</details>`
    : "";
}

const critLabel = (r) => (r.game === "poe2" ? t("Critical damage bonus") : t("Critical strike multiplier"));
const critValue = (r, v) => (r.game === "poe2" ? `+${fmt(v)}%` : `${fmt(100 + v)}%`);
const damageRows = (prefix, damage) =>
  damage.map((d) => {
    const [label, cls] = DAMAGE_TYPES[d.type] ?? [d.type, ""];
    return row(`${prefix}${d.type}`, `Dano ${label === "Chaos" ? "de Chaos" : label.toLowerCase()}`, cls, `${fmt(d.min)}–${fmt(d.max)}`);
  });
const SKILL_KIND = { attack: "Attack", spell: "Spell", other: "Other" };
// Origem da gem: slot do item; as dos slots de skills / da arma não precisam de nota.
const slotLabel = (src) =>
  !src || ["skills", "SkillSlots"].includes(src) ? "" : ` · ${src === "DefaultAttackSkills" ? "dada pela arma" : esc(src)}`;

// Um frasco/charm: recuperação total, duração e cargas por uso.
function flaskRow(f) {
  const parts = [];
  if (f.life != null) parts.push(`${fmt(f.life)} vida`);
  if (f.mana != null) parts.push(`${fmt(f.mana)} mana`);
  if (f.duration != null) parts.push(`${fmt(f.duration, 2)}s`);
  if (f.charges_used != null) parts.push(`${fmt(f.charges_used)}/${fmt(f.charges_max)} cargas`);
  return `<div class="calc-row"><span class="k">${esc(f.label)}${f.kind === "charm" ? " <small>(charm)</small>" : ""}</span><span class="v">${parts.join(" · ")}</span></div>`;
}

function panelHtml(r) {
  const s = (k) => r.stats[k]?.value;
  const has = (k) => r.stats[k] && (k !== "Ward" || s(k) > 0);
  const asc = r.ascendancy && r.ascendancy !== r.base_class ? r.ascendancy : null;
  const box = ([k, label, cls], unit = "") =>
    `<div class="calc-box ${cls}" data-stat="${k}"><div class="k">${esc(label)}</div><div class="v">${fmt(s(k))}${unit}</div></div>`;
  const resBox = ([k, label, cls]) => {
    const v = s(`${k}Resist`);
    const total = s(`${k}ResistTotal`);
    return `<div class="calc-res ${cls}" data-stat="${k}Resist"><span class="k">${esc(label)}</span><span class="v ${v < 0 ? "neg" : ""}">${fmt(v)}% <small>(${fmt(total)}%)</small></span></div>`;
  };
  const resources = RESOURCES.filter(([k]) => has(k));
  const defences = DEFENCES.filter(([k]) => has(k));
  return `
    <div class="calc-panel">
      <div class="calc-name">${esc(r.character)}</div>
      <div class="calc-header">
        <div class="calc-ident">
          <div>${t("Level")} ${r.level} ${esc(asc ?? r.base_class ?? r.class)}</div>
          ${asc ? `<div>${esc(r.base_class ?? "")}</div>` : ""}
          ${r.league ? `<div>${esc(r.league)}</div>` : ""}
        </div>
        <div class="calc-attrs">
          ${[["Str", t("Strength"), "str"], ["Dex", t("Dexterity"), "dex"], ["Int", t("Intelligence"), "int"]]
            .map(([k, label, cls]) => `<div class="calc-attr ${cls}" data-stat="${k}"><span class="k">${label}</span><span class="v">${fmt(s(k))}</span></div>`)
            .join("")}
        </div>
      </div>
      <div class="calc-boxes" style="--n:${resources.length}">${resources.map((d) => box(d)).join("")}</div>
      <div class="calc-boxes small" style="--n:${defences.length}">${defences.map((d) => box(d, d[0] === "Block" ? "%" : "")).join("")}</div>
      ${r.weapons
        .map((w) => {
          const dps = s(`${w.hand}DPS`);
          return `<div class="calc-weapon" data-stat="${w.hand}DPS"><span class="k">${w.hand === "MainHand" ? t("Main hand") : t("Off hand")} · ${esc(w.kind)}</span><span class="v">${fmt(dps, 1)} <small>DPS sem skill</small></span></div>`;
        })
        .join("")}
      <div class="calc-band">${t("Resistances")}</div>
      <div class="calc-resists">${RESISTS.map(resBox).join("")}</div>
      <div class="calc-details">
        ${section("Life", [
          row("Life", t("Maximum life"), "life", fmt(s("Life"))),
          has("LifeReserved") ? row("LifeReserved", "Vida reservada", "life", `${fmt(s("LifeReserved"))} (livre ${fmt(s("LifeUnreserved"))})`) : "",
          row("LifeRegen", t("Life regen per second"), "life", fmt(s("LifeRegen"), 1)),
          has("LifeRecoup") ? row("LifeRecoup", "Recoup de vida (do dano recebido, em 8s)", "life", `${fmt(s("LifeRecoup"), 1)}%`) : "",
        ])}
        ${has("EnergyShield") && s("EnergyShield") > 0
          ? section("Energy Shield", [
              row("EnergyShield", t("Maximum Energy Shield"), "es", fmt(s("EnergyShield"))),
              row("EnergyShieldRecharge", t("Energy Shield recharge per second"), "es", fmt(s("EnergyShieldRecharge"), 1)),
              row("EnergyShieldRechargeDelay", "Atraso da recarga de Energy Shield", "es", `${fmt(s("EnergyShieldRechargeDelay"), 2)}s`),
              has("EnergyShieldRegen") ? row("EnergyShieldRegen", t("Energy Shield regen per second"), "es", fmt(s("EnergyShieldRegen"), 1)) : "",
              has("EnergyShieldRecoup") ? row("EnergyShieldRecoup", "Recoup de Energy Shield", "es", `${fmt(s("EnergyShieldRecoup"), 1)}%`) : "",
            ])
          : ""}
        ${section("Mana", [
          row("Mana", t("Maximum mana"), "mana", fmt(s("Mana"))),
          has("ManaReserved") ? row("ManaReserved", "Mana reservada", "mana", `${fmt(s("ManaReserved"))} (livre ${fmt(s("ManaUnreserved"))})`) : "",
          row("ManaRegen", t("Mana regen per second"), "mana", fmt(s("ManaRegen"), 1)),
          has("ManaRecoup") ? row("ManaRecoup", "Recoup de mana", "mana", `${fmt(s("ManaRecoup"), 1)}%`) : "",
        ])}
        ${has("Spirit") ? section("Spirit", [
          row("Spirit", "Spirit", "spirit", fmt(s("Spirit"))),
          has("SpiritReserved") ? row("SpiritReserved", "Spirit reservado", "spirit", `${fmt(s("SpiritReserved"))} (livre ${fmt(s("SpiritUnreserved"))})`) : "",
        ]) : ""}
        ${has("Ward") ? section("Ward", [row("Ward", "Ward", "ward", fmt(s("Ward")))]) : ""}
        ${section("Defences", [
          ...defences.filter(([k]) => k !== "Block").map(([k, l, c]) => row(k, l, c, fmt(s(k)))),
          has("Block") ? row("Block", "Chance de block", "block", `${fmt(s("Block"))}%${s("BlockTotal") > s("Block") ? ` (${fmt(s("BlockTotal"))}%)` : ""}`) : "",
          has("Block") ? row("BlockMax", t("Maximum block chance"), "block", `${fmt(s("BlockMax"))}%`) : "",
        ])}
        ${section("Extra defences", [
          has("StunThreshold") ? row("StunThreshold", "Stun threshold", "", fmt(s("StunThreshold"))) : "",
          has("AilmentThreshold") ? row("AilmentThreshold", "Ailment threshold", "", fmt(s("AilmentThreshold"))) : "",
          has("DeflectionRating") ? row("DeflectionRating", "Deflection rating", "evasion", fmt(s("DeflectionRating"))) : "",
          has("DeflectEffect") ? row("DeflectEffect", "Dano evitado num deflect", "evasion", `${fmt(s("DeflectEffect"))}%`) : "",
          ...RESISTS.map(([k, l, c]) => (has(`ArmourAppliesTo${k}`) ? row(`ArmourAppliesTo${k}`, t("Armour also applies to {x}", { x: l.toLowerCase() }), c, `${fmt(s(`ArmourAppliesTo${k}`))}%`) : "")),
          has("SpellSuppressionChance") ? row("SpellSuppressionChance", "Spell suppression", "", `${fmt(s("SpellSuppressionChance"))}% (${fmt(s("SpellSuppressionEffect"))}% menos dano)`) : "",
          `<div class="calc-row sub"><span class="k note">${t("Physical/elemental damage reduction % and deflect chance depend on the enemy — they come with Config.")}</span></div>`,
        ])}
        ${section("Charges & Rage", [
          ...["Power", "Frenzy", "Endurance"].map((c) =>
            row(`${c}ChargesMax`, t("{c} charges (max)", { c }), "", `${fmt(s(`${c}ChargesMax`))}${has(`${c}ChargesMin`) ? ` (${t("min")} ${fmt(s(`${c}ChargesMin`))})` : ""}`)
          ),
          has("MaximumRage") ? row("MaximumRage", t("Maximum rage"), "", fmt(s("MaximumRage"))) : "",
        ])}
        ${has("ThornsMax") ? section("Thorns", [row("ThornsMax", t("Thorns physical damage"), "phys", `${fmt(s("ThornsMin"))}–${fmt(s("ThornsMax"))}`)]) : ""}
        ${r.flasks?.length ? section("Flasks & charms", r.flasks.map(flaskRow)) : ""}
        ${section(
          t("Resistances"),
          RESISTS.flatMap(([k, l, c]) => [
            row(`${k}Resist`, t("Resistance to {x}", { x: l }), c, `${fmt(s(`${k}Resist`))}%`),
            row(`${k}ResistMax`, t("Maximum resistance to {x}", { x: l }), c, `${fmt(s(`${k}ResistMax`))}%`),
          ])
        )}
        ${r.weapons
          .map((w) =>
            section(`${t("Attack")} — ${w.hand === "MainHand" ? t("main hand") : t("off hand")}`, [
              `<div class="calc-row sub"><span class="k">${esc(w.label)}</span></div>`,
              ...damageRows(w.hand, w.damage),
              row(`${w.hand}Speed`, t("Attacks per second"), "", fmt(s(`${w.hand}Speed`), 2)),
              row(`${w.hand}CritChance`, t("Critical strike chance"), "", `${fmt(s(`${w.hand}CritChance`), 2)}%`),
              row(`${w.hand}CritMultiplier`, critLabel(r), "", critValue(r, s(`${w.hand}CritMultiplier`))),
              row(`${w.hand}Accuracy`, "Accuracy", "", fmt(s(`${w.hand}Accuracy`))),
              row(`${w.hand}DPS`, "DPS (golpe base, sem skill)", "dps", fmt(s(`${w.hand}DPS`), 1)),
            ])
          )
          .join("")}
        ${section(t("Spells"), [
          row("SpellDamageInc", t("Increased spell damage"), "", `${signed(s("SpellDamageInc"))}%`),
          row("ElementalSpellDamageInc", "Dano elemental aumentado", "", `${signed(s("ElementalSpellDamageInc"))}%`),
          row("CastSpeedInc", "Velocidade de cast aumentada", "", `${signed(s("CastSpeedInc"))}%`),
          row("SpellCritChanceInc", t("Increased spell critical strike chance"), "", `${signed(s("SpellCritChanceInc"))}%`),
          row("SpellCritMultiplier", critLabel(r), "", critValue(r, s("SpellCritMultiplier"))),
        ])}
        ${section("Misc", [row("MovementSpeedInc", t("Increased movement speed"), "", `${signed(s("MovementSpeedInc"))}%`)])}
      </div>
    </div>`;
}

// Coluna das skills: um acordeão por skill ativa; skills com várias partes
// (statSets do PoE2 / parts do PoE1 — ex. Entangle: Fissures | Vines) têm
// tabs dentro, como o painel de skill do jogo. Secções como no jogo: Dano,
// Uso, Crítico, Accuracy, Custo e reserva.
function skillBody(r, sk, i) {
  const s = (k) => sk.stats[k]?.value;
  const has = (k) => sk.stats[k] != null;
  const head = (t) => `<div class="calc-sub-head">${esc(t)}</div>`;
  const block = (title, rows) => {
    const body = rows.filter(Boolean);
    return body.length ? head(t(title)) + body.join("") : "";
  };
  const costs = Object.keys(sk.stats)
    .filter((k) => k.startsWith("Cost"))
    .map((k) => row(k, t("Cost ({x})", { x: k.slice(4) }), "", fmt(s(k), 1)));
  return `<div data-skill="${i}">
    <div class="calc-row sub"><span class="k">${esc(t(SKILL_KIND[sk.kind] ?? sk.kind))} · ${t("level")} ${sk.level}${sk.quality ? ` · ${sk.quality}% ${t("quality")}` : ""}${slotLabel(sk.source)}</span></div>
    ${has("GemLevel") ? row("GemLevel", t("Gem level (with bonus)"), "", fmt(s("GemLevel"))) : ""}
    ${has("GemQuality") ? row("GemQuality", t("Quality (with bonus)"), "", `${fmt(s("GemQuality"))}%`) : ""}
    ${block("Damage", [
      has("DPS") ? row("DPS", t("Damage per second (hit)"), "dps", fmt(s("DPS"), 1)) : "",
      has("DPSWithHit") && s("DPSWithHit") !== s("DPS") ? row("DPSWithHit", "DPS com chance de acerto", "dps", fmt(s("DPSWithHit"), 1)) : "",
      has("AverageDamage") ? row("AverageDamage", t("Average damage (with crit)"), "dps", fmt(s("AverageDamage"), 1)) : "",
      has("EffectiveDPS") ? row("EffectiveDPS", "DPS efetivo contra o inimigo (como o PoB)", "dps", fmt(s("EffectiveDPS"), 1)) : "",
      has("EffectiveAverageDamage") ? row("EffectiveAverageDamage", t("Effective average damage vs enemy"), "dps", fmt(s("EffectiveAverageDamage"), 1)) : "",
      has("TotemDPS") ? row("TotemDPS", t("Total totem DPS (damage × totem cast rate × totems)"), "dps", fmt(s("TotemDPS"), 1)) : "",
      has("AverageHit") ? row("AverageHit", t("Average damage per hit"), "", fmt(s("AverageHit"), 1)) : "",
      ...damageRows("", sk.damage),
      has("DoubleDamageChance") ? row("DoubleDamageChance", "Chance de dano duplo", "", `${fmt(s("DoubleDamageChance"), 2)}%`) : "",
      has("TripleDamageChance") ? row("TripleDamageChance", "Chance de dano triplo", "", `${fmt(s("TripleDamageChance"), 2)}%`) : "",
      has("ProjectileCount") ? row("ProjectileCount", t("Projectiles"), "", fmt(s("ProjectileCount"), 2)) : "",
    ])}
    ${block("Ailments & DoT", [
      ...[["Bleed", "Bleed", "phys"], ["Poison", "Poison", "chaos"], ["Ignite", "Ignite", "fire"]].flatMap(([k, l, c]) =>
        has(`${k}DPS`) && s(`${k}DPS`) >= 0.1
          ? [
              row(`${k}DPS`, `${l} (DPS)`, c, fmt(s(`${k}DPS`), 1)),
              row(`${k}Chance`, `Chance de ${l.toLowerCase()} por golpe`, "", `${fmt(s(`${k}Chance`), 2)}%`),
              row(`${k}Duration`, t("{x} duration", { x: l.toLowerCase() }), "", `${fmt(s(`${k}Duration`), 2)}s`),
            ]
          : []
      ),
      ...["Physical", "Fire", "Cold", "Lightning", "Chaos"].map((dt) => (has(`${dt}Dot`) ? row(`${dt}Dot`, t("{x} DoT (per second)", { x: DAMAGE_TYPES[dt][0].toLowerCase() }), DAMAGE_TYPES[dt][1], fmt(s(`${dt}Dot`), 1)) : "")),
      has("TotalDot") && s("TotalDot") !== s("PhysicalDot") ? row("TotalDot", "DoT total", "dps", fmt(s("TotalDot"), 1)) : "",
      has("CombinedDPS") && s("CombinedDPS") - (s("DPSWithHit") ?? s("DPS") ?? 0) >= 0.1 ? row("CombinedDPS", "DPS combinado (golpes + ailments + DoT)", "dps", fmt(s("CombinedDPS"), 1)) : "",
      has("CombinedAvg") ? row("CombinedAvg", t("Combined average damage (hit + ailments)"), "dps", fmt(s("CombinedAvg"), 1)) : "",
    ])}
    ${block("Usage", [
      has("Speed") ? row("Speed", sk.kind === "attack" ? t("Attacks per second") : t("Casts per second"), "", fmt(s("Speed"), 2)) : "",
      has("Speed") && s("Speed") > 0 ? `<div class="calc-row"><span class="k">${sk.kind === "attack" ? "Tempo de ataque" : "Tempo de cast"}</span><span class="v">${fmt(1 / s("Speed"), 2)}s</span></div>` : "",
      has("Cooldown") ? row("Cooldown", "Cooldown", "", `${fmt(s("Cooldown"), 2)}s`) : "",
      has("Duration") ? row("Duration", t("Duration"), "", `${fmt(s("Duration"), 2)}s`) : "",
      has("DurationSecondary") ? row("DurationSecondary", t("Secondary duration"), "", `${fmt(s("DurationSecondary"), 2)}s`) : "",
    ])}
    ${block(t("Critical"), [
      has("CritChance") ? row("CritChance", t("Critical strike chance"), "", `${fmt(s("CritChance"), 2)}%`) : "",
      has("CritMultiplier") ? row("CritMultiplier", critLabel(r), "", critValue(r, s("CritMultiplier"))) : "",
    ])}
    ${block("Accuracy", [
      has("Accuracy") ? row("Accuracy", "Accuracy", "", fmt(s("Accuracy"))) : "",
      has("HitChance") ? row("HitChance", t("Hit chance (enemy from Config)"), "", `${fmt(s("HitChance"), 2)}%`) : "",
    ])}
    ${block("Cost & reservation", [
      ...costs,
      has("ReservationSpirit") ? row("ReservationSpirit", "Reserva de Spirit", "spirit", fmt(s("ReservationSpirit"))) : "",
      has("ReservationMana") ? row("ReservationMana", "Reserva de mana", "mana", fmt(s("ReservationMana"))) : "",
      has("ReservationManaPercent") ? row("ReservationManaPercent", "Reserva de mana", "mana", `${fmt(s("ReservationManaPercent"))}%`) : "",
      has("ReservationSpiritPercent") ? row("ReservationSpiritPercent", "Reserva de Spirit", "spirit", `${fmt(s("ReservationSpiritPercent"))}%`) : "",
      has("ReservationLife") ? row("ReservationLife", "Reserva de vida", "life", fmt(s("ReservationLife"))) : "",
      has("ReservationLifePercent") ? row("ReservationLifePercent", "Reserva de vida", "life", `${fmt(s("ReservationLifePercent"), 2)}%`) : "",
    ])}
    ${sk.notes.map((n) => `<div class="calc-row sub"><span class="k note">${esc(n)}</span></div>`).join("")}
  </div>`;
}

// Tab escolhida por acordeão (chave → índice em r.skills).
const partTab = new Map();

// Um acordeão por gem (`parent`): a própria skill e as que vêm com ela
// (Walking Calamity | Meteors, Ferocious Roar | Ancestral Cry, Entangle |
// Poison Spores) em tabs; partes duma skill (Small | Large Meteor) em
// sub-tabs, como o painel de skill do jogo.
// DPS curto pra o pill (999k / 4.0M), como o painel de skills do PoB Redux.
function fmtShort(v) {
  if (!Number.isFinite(v)) return "—";
  const a = Math.abs(v);
  if (a >= 1e9) return `${(v / 1e9).toFixed(a >= 1e10 ? 0 : 1)}B`;
  if (a >= 1e6) return `${(v / 1e6).toFixed(a >= 1e7 ? 0 : 1)}M`;
  if (a >= 1e3) return `${Math.round(v / 1e3)}k`;
  return fmt(v, 0);
}
// Elemento dominante da skill (pra tintar o ícone) — mantém as cores do tema.
const SKILL_EL = { Fire: "fire", Cold: "cold", Lightning: "lightning", Chaos: "chaos", Physical: "phys" };
function skillElement(sk) {
  let best = null, bv = 0;
  for (const t of ["Chaos", "Fire", "Cold", "Lightning", "Physical"]) {
    const v = sk.stats[t]?.value;
    if (v != null && v > bv) { bv = v; best = t; }
  }
  return best ? SKILL_EL[best] : "";
}
// Número de topo da skill = tudo o que ela faz: média (showAverage) ou
// CombinedDPS (golpe + ailments) — senão o DPS efetivo. `dmg=false` = sem dano
// (aura/curse/buff/trigger), mostra o papel em vez do número.
function skillHeadline(sk) {
  const g = (k) => sk.stats[k]?.value;
  const avg = g("EffectiveAverageDamage") ?? g("AverageDamage");
  const comb = g("CombinedDPS");
  const eff = g("EffectiveDPS") ?? g("DPS");
  if (avg != null) return { val: avg, avg: true, dmg: true };
  if (comb != null) return { val: comb, avg: false, dmg: true };
  if (eff != null) return { val: eff, avg: false, dmg: true };
  return { val: null, avg: false, dmg: false };
}
function skillRole(sk) {
  const t = sk.types ?? [];
  if (t.includes("AppliesCurse")) return "Curse";
  if (t.includes("Aura")) return "Aura";
  if (sk.kind === "minion" || t.includes("Minion")) return "Minion";
  if (t.includes("Buff")) return "Buff";
  if (t.includes("Triggered") || t.includes("Trigger") || t.includes("Triggers")) return "Trigger";
  return "";
}
// Ícone da skill: arte real via poe2db (do `icon` do PoB, .dds → .webp) por
// cima dum monograma tintado pelo elemento (fallback se não houver/404).
function iconImg(icon) {
  return icon ? `<img src="https://cdn.poe2db.tw/image/${esc(icon.replace(/\.dds$/i, ".webp"))}" alt="" loading="lazy">` : "";
}
function skillIcon(sk) {
  const el = skillElement(sk);
  const init = (sk.parent ?? sk.name).split(/\s+/).map((w) => w[0]).join("").slice(0, 2).toUpperCase();
  return `<span class="calc-skill-icon${el ? ` el-${el}` : ""}">${esc(init)}${iconImg(sk.icon)}</span>`;
}
function skillStatLine(sk) {
  const g = (k) => sk.stats[k]?.value;
  const l1 = [], l2 = [];
  const sp = g("Speed");
  if (sp != null) l1.push(`<b>${fmt(sp, 2)}</b>/s`);
  const cc = g("CritChance"), cm = g("CritMultiplier");
  if (cc != null) l1.push(`<span class="crit">${fmt(cc, 0)}%${cm != null ? ` / ${fmt(cm, 0)}%` : ""} crit</span>`);
  const pr = g("ProjectileCount");
  if (pr != null && pr > 1) l2.push(`${fmt(pr)} proj`);
  const du = g("Duration");
  if (du != null) l2.push(`${fmt(du, 1)}s ${t("duration")}`);
  const cd = g("Cooldown");
  if (cd != null && cd > 0) l2.push(`${fmt(cd, 1)}s cd`);
  const mana = g("CostMana");
  if (mana != null && mana > 0) l2.push(`${fmt(mana)} mana`);
  return (l1.length ? `<div class="sl">${l1.join(" · ")}</div>` : "") + (l2.length ? `<div class="sl dim">${l2.join(" · ")}</div>` : "");
}
function headlinePill(sk, h, maxDps) {
  if (!h.dmg) {
    const role = skillRole(sk);
    return role ? `<span class="calc-skill-role">${role}</span>` : `<span></span>`;
  }
  const bar = Math.max(3, Math.round((h.val / maxDps) * 100));
  return `<div class="calc-skill-dps">
    <div class="calc-dps-pill">${h.avg ? `<span class="avg">AVG</span>` : ""}<span class="n">${fmtShort(h.val)}</span></div>
    <div class="calc-dps-bar"><i style="width:${bar}%"></i></div>
  </div>`;
}

// --- Pin / floating window (Inc 1, 2026-11-07) -----------------------------
// Fixar uma skill mostra-a numa janela flutuante (overlay no document.body,
// arrastável, sobrevive à troca de tab) com o headline da skill + stats-chave
// da build. Veículo p/ a % de contribuição por fonte (Inc 2, override-diff) e
// p/ o editor de build (Inc 3). Chave = `k:grupo:nome` (estável entre recálc).
let pinnedKey = null;
let hudEl = null;
let hudPos = null; // posição escolhida pelo arrasto (senão: canto sup. dir.)

function pinHudHtml(r, sk) {
  const h = skillHeadline(sk);
  const sg = (k) => r.stats[k]?.value;
  const big = h.dmg
    ? `<div class="calc-pin-dps"><span class="n">${fmtShort(h.val)}</span><span class="u">${h.avg ? t("average damage") : "DPS"}</span></div>`
    : `<div class="calc-pin-dps"><span class="n">${esc(skillRole(sk) || "—")}</span></div>`;
  const srow = (label, v, d = 0) => (v != null ? `<div class="r"><span class="s">${esc(label)}</span><span class="n">${fmt(v, d)}</span></div>` : "");
  const build = [
    srow("Life", sg("Life")),
    sg("EnergyShield") > 0 ? srow("Energy Shield", sg("EnergyShield")) : "",
    srow("Mana", sg("Mana")),
    sg("Spirit") ? srow("Spirit", sg("Spirit")) : "",
    r.ascendancy || r.base_class ? `<div class="r"><span class="s">Classe</span><span class="n">${esc(r.ascendancy || r.base_class)}</span></div>` : "",
  ].filter(Boolean).join("");
  return `
    <div class="calc-pin-head">
      <span class="calc-pin-title">${skillIcon(sk)}<span>${esc(sk.name)}</span></span>
      <button class="calc-pin-close" title="${t("Unpin")}">×</button>
    </div>
    <div class="calc-pin-body">
      ${big}
      <div class="calc-pin-stats">${build}</div>
      <div class="calc-pin-ref">${t("reference skill for the contribution (hover items/nodes/supports/auras)")}</div>
    </div>`;
}

function ensureHud() {
  if (hudEl) return hudEl;
  hudEl = document.createElement("div");
  hudEl.className = "calc-pin-hud";
  hudEl.style.display = "none";
  document.body.appendChild(hudEl);
  let drag = null;
  hudEl.addEventListener("mousedown", (e) => {
    if (e.target.closest(".calc-pin-close")) return;
    if (!e.target.closest(".calc-pin-head")) return;
    const rc = hudEl.getBoundingClientRect();
    drag = { dx: e.clientX - rc.left, dy: e.clientY - rc.top };
    e.preventDefault();
  });
  window.addEventListener("mousemove", (e) => {
    if (!drag) return;
    const left = Math.max(4, Math.min(e.clientX - drag.dx, window.innerWidth - hudEl.offsetWidth - 4));
    const top = Math.max(4, Math.min(e.clientY - drag.dy, window.innerHeight - hudEl.offsetHeight - 4));
    hudPos = { left, top };
    hudEl.style.left = `${left}px`;
    hudEl.style.top = `${top}px`;
    hudEl.style.right = "auto";
  });
  window.addEventListener("mouseup", () => (drag = null));
  hudEl.addEventListener("click", (e) => {
    if (!e.target.closest(".calc-pin-close")) return;
    pinnedKey = null;
    hudEl.style.display = "none";
    document.querySelectorAll("[data-pin-key]").forEach((x) => x.classList.remove("on"));
  });
  return hudEl;
}

function refreshPinHud(r) {
  if (!pinnedKey || !r) {
    if (hudEl) hudEl.style.display = "none";
    return;
  }
  const sk = r.skills.find((s) => `k:${s.group}:${s.name}` === pinnedKey);
  if (!sk) {
    if (hudEl) hudEl.style.display = "none";
    return;
  }
  const el = ensureHud();
  try {
    el.innerHTML = pinHudHtml(r, sk);
  } catch (err) {
    // Uma skill mal-formada não pode matar o pin (deixava o pin antigo
    // removido e o novo por mostrar = "deixou de funcionar").
    console.error("pinHudHtml falhou:", err);
    el.innerHTML = `<div class="calc-pin-head"><span class="calc-pin-title">${esc(sk.name)}</span><button class="calc-pin-close" title="${t("Unpin")}">×</button></div>`;
  }
  el.style.display = "block";
  if (hudPos) {
    el.style.left = `${hudPos.left}px`;
    el.style.top = `${hudPos.top}px`;
    el.style.right = "auto";
  }
}

function skillsHtml(r) {
  if (!r.skills.length) return "";
  // Agrupa pela skill em si (não pelo meta/parent): assim o dano da ability
  // que está dentro dum "Cast on X" aparece na própria linha, fora — e várias
  // abilities do mesmo trigger ficam cada uma na sua linha.
  const groups = new Map();
  r.skills.forEach((sk, i) => {
    const key = `k:${sk.group}:${sk.name}`;
    if (!groups.has(key)) groups.set(key, []);
    groups.get(key).push(i);
  });
  const tabBtn = (key, j, label, active) =>
    `<button data-part-key="${esc(key)}" data-part-idx="${j}" class="${active ? "active" : ""}">${esc(label)}</button>`;
  // 1ª passagem: número de topo por grupo, pra a barra relativa.
  const rows = [...groups].map(([key, idx]) => {
    const sel = idx.includes(partTab.get(key)) ? partTab.get(key) : idx[0];
    return { key, idx, sel, main: r.skills[idx[0]], h: skillHeadline(r.skills[idx[0]]) };
  });
  // Dano primeiro (maior em cima), suportes/auras/curses depois.
  rows.forEach((e, i) => (e._i = i));
  rows.sort((a, b) => (a.h.dmg !== b.h.dmg ? (a.h.dmg ? -1 : 1) : a.h.dmg ? b.h.val - a.h.val : a._i - b._i));
  const maxDps = Math.max(1, ...rows.filter((e) => e.h.dmg).map((e) => e.h.val));
  const items = rows
    .map(({ key, idx, sel, main, h }) => {
      const sk = r.skills[sel];
      // Skills do acordeão (pela ordem) e partes da escolhida.
      const names = [...new Set(idx.map((j) => r.skills[j].name))];
      const parts = idx.filter((j) => r.skills[j].name === sk.name);
      const dps = headlinePill(main, h, maxDps);
      const sups = sk.supports.length
        ? `<div class="calc-supports">${sk.supports
            .map((x, si) => {
              const bonus = (x.level_bonus ?? []).reduce((a, c) => a + c.value, 0);
              const cls = !x.applies ? "off" : x.minion ? "minion" : "";
              const dps = x.applies && x.name ? `<small class="sup-dps" data-supdps="${sel}:${si}" title="${esc(t("DPS this support adds"))}"></small>` : "";
              return `<span class="${cls}" data-sup="${sel}:${si}">${esc(x.name)}${x.minion ? " <small>(minion)</small>" : ""}${bonus ? ` <small>+${bonus}</small>` : ""}${dps}</span>`;
            })
            .join("")}</div>`
        : "";
      const tabs =
        names.length > 1
          ? `<div class="calc-tabs">${names
              .map((n) => {
                const first = idx.find((j) => r.skills[j].name === n);
                return tabBtn(key, first, n, n === sk.name);
              })
              .join("")}</div>`
          : "";
      const subTabs =
        parts.length > 1
          ? `<div class="calc-tabs sub">${parts
              .map((j) => tabBtn(key, j, r.skills[j].part ?? `Parte ${parts.indexOf(j) + 1}`, j === sel))
              .join("")}</div>`
          : "";
      const via = main.parent && main.parent !== main.name ? `<span class="via">via ${esc(main.parent)}</span>` : "";
      return `<details class="calc-section calc-skill" data-key="${esc(key)}" ${openKeys.has(key) ? "open" : ""}>
        <summary class="calc-skill-row" data-skill-row="${sel}">
          ${skillIcon(main)}
          <div class="calc-skill-main"><div class="calc-skill-name">${esc(main.name)}${via}</div>${skillStatLine(main)}</div>
          ${dps}
          <button class="calc-pin-btn${pinnedKey === key ? " on" : ""}" data-pin-key="${esc(key)}" title="Fixar skill numa janela flutuante">📌</button>
          <span class="calc-skill-chev"></span>
        </summary>
        ${tabs}${subTabs}${sups}${skillBody(r, sk, sel)}
      </details>`;
    })
    .join("");
  return `<div class="calc-panel calc-skills"><div class="calc-name">Skills</div><div class="calc-details">${items}</div></div>`;
}

// Configuração (tab Configuration do PoB): opções relevantes pro build por
// secção; `showAllConfig` mostra também as escondidas.
let showAllConfig = false;
function configInput(o) {
  const attrs = `data-cfg="${esc(o.var)}" data-kind="${esc(o.type)}"`;
  const tip = o.tooltip ? ` title="${esc(o.tooltip)}"` : "";
  const set = o.user !== null && o.user !== undefined;
  // Automática: a build liga-a sozinha (motivo no tooltip); o que o user
  // puser manda.
  const auto = !set && o.auto !== null && o.auto !== undefined;
  const autoTag = auto ? ` <small class="calc-cfg-auto" title="${esc(o.auto_reason ?? "")}">auto</small>` : "";
  const label = `<span class="k${set ? " set" : ""}"${tip}>${esc((o.label ?? o.var).replace(/[:?]\s*$/, ""))}${autoTag}</span>`;
  if (o.type === "check") {
    return `<label class="calc-cfg-row">${label}<input type="checkbox" ${attrs} ${o.value ? "checked" : ""}></label>`;
  }
  if (o.type === "list") {
    const opts = (o.list ?? [])
      .map((it) => `<option value="${esc(JSON.stringify(it.val))}" ${JSON.stringify(it.val) === JSON.stringify(o.value) ? "selected" : ""}>${esc(it.label ?? String(it.val))}</option>`)
      .join("");
    return `<label class="calc-cfg-row">${label}<select ${attrs}>${opts}</select></label>`;
  }
  if (["count", "countAllowZero", "integer", "float"].includes(o.type)) {
    const ph = auto ? o.auto : (o.placeholder ?? "");
    const v = set ? o.user : "";
    return `<label class="calc-cfg-row">${label}<input type="number" step="any" ${attrs} value="${esc(String(v))}" placeholder="${esc(String(ph))}"></label>`;
  }
  return "";
}
function configHtml(r) {
  if (!r.config?.length) return "";
  const groups = [];
  for (const o of r.config) {
    if (o.section) groups.push({ title: o.section, items: [] });
    else if (o.var && groups.length && (o.shown || showAllConfig)) groups.at(-1).items.push(o);
  }
  const userCount = r.config.filter((o) => o.user !== null && o.user !== undefined).length;
  const body = groups
    .filter((g) => g.items.length)
    .map((g) => {
      const key = `cfg:${g.title}`;
      const rows = g.items.map(configInput).join("");
      return `<details class="calc-section" data-key="${esc(key)}" ${openKeys.has(key) ? "open" : ""}><summary class="calc-section-title">${esc(t(g.title))}</summary>${rows}</details>`;
    })
    .join("");
  const key = "cfg";
  return `
    <details class="calc-panel calc-config" data-key="${key}" ${openKeys.has(key) ? "open" : ""}>
      <summary class="calc-name">${t("Config")}${userCount ? ` <small>(${userCount} ${t("changed")})</small>` : ""}</summary>
      <div class="calc-cfg-tools">
        <label><input type="checkbox" data-action="cfg-all" ${showAllConfig ? "checked" : ""}> mostrar todas</label>
        <button data-action="cfg-reset" class="btn">Repor tudo</button>
      </div>
      <div class="calc-details">${body}</div>
    </details>`;
}

function ignoredHtml(r) {
  if (!r.ignored.length) return "";
  const byReason = {};
  for (const i of r.ignored) byReason[i.reason] = (byReason[i.reason] ?? 0) + 1;
  const summary = Object.entries(byReason)
    .sort((a, b) => b[1] - a[1])
    .map(([k, n]) => `${n} ${k}`)
    .join(" · ");
  return `
    <details class="calc-ignored">
      <summary>${t("Lines not yet counted ({n})", { n: r.ignored.length })}</summary>
      <div style="margin-top:4px;">${esc(summary)}</div>
      <table>${r.ignored
        .map((i) => `<tr><td>${esc(i.text)}</td><td style="color:var(--fg-3);">${esc(i.source)}</td><td class="why">${esc(i.reason)}</td></tr>`)
        .join("")}</table>
    </details>`;
}

// Tooltip de breakdown: BASE / INC / MORE por origem, como no PoB.
function tipHtml(stats, key) {
  const st = stats[key];
  if (!st) return "";
  const rows = [...st.breakdown].sort((a, b) => "BASE INC MORE".indexOf(a.type) - "BASE INC MORE".indexOf(b.type) || Math.abs(b.value) - Math.abs(a.value));
  const label = { BASE: "base", INC: "inc", MORE: "more" };
  const val = (c) => (c.type === "BASE" ? signed(c.value, 2) : `${signed(c.value, 1)}%`);
  const body = rows.length
    ? rows
        .map((c) => `<div class="r"><span class="t">${label[c.type] ?? c.type}</span><span class="s">${esc(c.source)}</span><span class="n ${c.value < 0 ? "neg" : ""}">${val(c)}</span></div>`)
        .join("")
    : `<div class="r"><span class="s">${t("no contributions")}</span></div>`;
  const totals = ["BASE", "INC", "MORE"]
    .map((t) => [t, rows.filter((c) => c.type === t)])
    .filter(([, l]) => l.length)
    .map(([t, l]) => (t === "MORE" ? `more ×${l.reduce((a, c) => a * (1 + c.value / 100), 1).toFixed(2)}` : `${label[t]} ${t === "BASE" ? signed(l.reduce((a, c) => a + c.value, 0), 2) : `${signed(l.reduce((a, c) => a + c.value, 0), 1)}%`}`))
    .join(" · ");
  return `<div class="h">${esc(key)} = ${fmt(st.value, 2)}</div><div class="b">${body}${totals ? `<div class="f">${totals}</div>` : ""}</div>`;
}

// Tooltip da skill no hover (como o gem hover do PoB): nome, nível/qualidade,
// tags, texto da skill, dano/golpe e os stats-chave, e os supports ativos.
const TAG_HIDE = new Set(["Triggerable", "Mineable", "Trappable", "Totemable", "Multicastable", "Unleashable", "UsableWhileMoving", "UsableWhileMounted", "Cascadable", "Invokable", "ProjectilesFromUser", "Damage", "Triggered", "InbuiltTrigger"]);
// Tooltip no estilo da gem do jogo: cabeçalho com a arte + nome (a cor do
// elemento) + tags, depois nível/qualidade/custo, a descrição, o bloco de
// dano por tipo e os stats-chave, e os supports.
// Linha de stat da gem -> classe de cor por tipo de dano (chaos>fogo>frio>
// raio>físico), senão fica azul (cor default de .poe-mod). Pedido do user:
// colorir "Chaos Damage" etc. mantendo o estilo do tooltip do jogo.
function lineDmgClass(l) {
  const s = l.toLowerCase();
  if (/chaos|poison/.test(s)) return "dmg-chaos";
  if (/fire|ignite|burn/.test(s)) return "dmg-fire";
  if (/cold|freeze|chill/.test(s)) return "dmg-cold";
  if (/lightning|shock/.test(s)) return "dmg-lightning";
  if (/physical|bleed/.test(s)) return "dmg-phys";
  return "";
}

// Tooltip da skill = MESMO aspeto do hover das gems na tab Personagens
// (.poe-tooltip.gem, estilo do jogo: cabeçalho teal, texto centrado, linhas
// azuis coloridas por tipo de dano), + os números do cálculo por baixo
// (golpe/dano/DPS/crítico/supports) que são o ponto do Build. Pedido do user
// 2026-10-31 (as duas tooltips eram diferentes). Requires Level/Experience/
// flavour do jogo não existem no resultado do cálculo, por isso não aparecem.
// Bloco só com os números do cálculo (golpe/dano/DPS/crítico/supports), no
// mesmo estilo do jogo — vai POR BAIXO do tooltip real da gem.
function calcStatsBlock(sk) {
  const g = (k) => sk.stats[k]?.value;
  const prop = (l, v) => (v != null && v !== "" ? `<div class="poe-prop">${l}: <span class="value">${v}</span></div>` : "");
  const dmg = (sk.damage ?? [])
    .filter((d) => d.max > 0)
    .map((d) => `<span class="${DAMAGE_TYPES[d.type]?.[1] ?? ""}">${DAMAGE_TYPES[d.type]?.[0] ?? d.type} ${fmt(d.min)}–${fmt(d.max)}</span>`)
    .join(" · ");
  const rows = [];
  const add = (l, v) => v != null && v !== "" && rows.push(prop(l, v));
  const h = skillHeadline(sk);
  if (g("AverageHit") != null) add(t("Average hit"), fmt(g("AverageHit")));
  if (h.avg) add(t("Average damage"), fmt(h.val));
  else {
    const eff = g("EffectiveDPS") ?? g("DPS");
    add("DPS", eff != null ? fmt(eff) : null);
    const comb = g("CombinedDPS");
    if (comb != null && eff != null && Math.round(comb) !== Math.round(eff)) add("Combinado", fmt(comb));
  }
  if (g("CritChance") != null) add(t("Critical"), `${fmt(g("CritChance"))}% / ${fmt(g("CritMultiplier") ?? 0)}%`);
  if (g("Speed") != null) add("Velocidade", `${fmt(g("Speed"), 2)}/s`);
  const supl = (sk.supports ?? []).filter((x) => x.applies).map((x) => esc(x.name));
  const parts = [
    dmg ? `<div class="poe-prop dmg-line">${dmg}</div>` : "",
    rows.join(""),
    supl.length ? `<div class="poe-descr">Supports: ${supl.join(", ")}</div>` : "",
  ].filter(Boolean);
  if (!parts.length) return "";
  return `<div class="poe-tooltip gem calc-gemtip calc-extras"><div class="poe-header"><div>${t("Calculation")}</div></div><div class="poe-body">${parts.join('<div class="poe-sep"></div>')}</div></div>`;
}

function skillTipHtml(sk) {
  // Paridade total: se a gem crua traz conteúdo (PoE1 tem os mods da skill no
  // próprio gem), usa o MESMO tooltip do jogo da tab Personagens + os números
  // por baixo. No PoE2 o gem cru só traz nível/qualidade (as linhas vêm do
  // cálculo, via stat_lines/description) — por isso usa o tooltip from-calc.
  const gem = gemMap.get(sk.name);
  if (gem?.explicitMods?.length) {
    return itemTooltipHtml(gem) + calcStatsBlock(sk);
  }
  const g = (k) => sk.stats[k]?.value;
  const tags = (sk.types ?? []).filter((t) => !TAG_HIDE.has(t)).slice(0, 10).join(", ");
  const via = sk.parent && sk.parent !== sk.name ? ` <span class="via">via ${esc(sk.parent)}</span>` : "";
  const chan = (sk.types ?? []).includes("Channel");
  const prop = (label, val) => (val != null && val !== "" ? `<div class="poe-prop">${label}: <span class="value">${val}</span></div>` : "");
  const props = [
    prop("Level", sk.level),
    sk.quality ? prop("Quality", `+${sk.quality}%`) : "",
    g("CostMana") ? prop("Cost", `${fmt(g("CostMana"))} Mana${chan ? "/s" : ""}`) : "",
    g("Cooldown") ? prop("Cooldown Time", `${fmt(g("Cooldown"), 2)} sec`) : "",
    g("Speed") != null ? prop("Velocidade", `${fmt(g("Speed"), 2)} /s`) : "",
    g("CritChance") != null ? prop(t("Critical"), `${fmt(g("CritChance"))}% / ${fmt(g("CritMultiplier") ?? 0)}%`) : "",
    g("Duration") != null ? prop(t("Duration"), `${fmt(g("Duration"), 1)} sec`) : "",
  ].filter(Boolean).join("");
  const lines = (sk.stat_lines ?? []).map((l) => `<div class="poe-mod explicit ${lineDmgClass(l)}">${esc(l)}</div>`).join("");
  const dmg = (sk.damage ?? [])
    .filter((d) => d.max > 0)
    .map((d) => `<span class="${DAMAGE_TYPES[d.type]?.[1] ?? ""}">${DAMAGE_TYPES[d.type]?.[0] ?? d.type} ${fmt(d.min)}–${fmt(d.max)}</span>`)
    .join(" · ");
  const rows = [];
  const add = (l, v) => v != null && v !== "" && rows.push(prop(l, v));
  const h = skillHeadline(sk);
  if (g("AverageHit") != null) add(t("Average hit"), fmt(g("AverageHit")));
  if (h.avg) add(t("Average damage"), fmt(h.val));
  else {
    const eff = g("EffectiveDPS") ?? g("DPS");
    add("DPS", eff != null ? fmt(eff) : null);
    const comb = g("CombinedDPS");
    if (comb != null && eff != null && Math.round(comb) !== Math.round(eff)) add("Combinado", fmt(comb));
  }
  const supl = (sk.supports ?? []).filter((x) => x.applies).map((x) => esc(x.name));
  const sep = `<div class="poe-sep"></div>`;
  const body = [
    tags ? `<div class="poe-prop tags">${esc(tags)}</div>` : "",
    props,
    sk.description ? `<div class="poe-descr">${esc(sk.description)}</div>` : "",
    lines,
    dmg ? `<div class="poe-prop dmg-line">${dmg}</div>` : "",
    rows.join(""),
    supl.length ? `<div class="poe-descr">Supports: ${supl.join(", ")}</div>` : "",
  ].filter(Boolean).join(sep);
  return `<div class="poe-tooltip gem calc-gemtip">
    <div class="poe-header"><div>${esc(sk.name)}${via}</div></div>
    <div class="poe-body">${body}</div>
  </div>`;
}
function supportTipHtml(x) {
  const bonus = (x.level_bonus ?? []).map((c) => `+${c.value} ${esc(c.source)}`).join(", ");
  const status = !x.applies ? t("does not support this skill") : x.minion ? t("supports the minion (not yet calculated)") : t("applies to this skill");
  return `<div class="h">${esc(x.name)}</div><div class="b">
    <div class="tip-sub">Support · ${t("level")} ${x.level}</div>
    <div class="r"><span class="s">${status}</span></div>
    ${bonus ? `<div class="f">${bonus}</div>` : ""}
  </div>`;
}

// `arg` = nome da personagem a abrir (vem do botão "Ver build" da tab
// Personagens, via nav.open("calculator", name)); pré-seleciona e calcula.
// Gems cruas da personagem (nome da skill -> item da gem), p/ o tooltip.
function buildGemMap(data, game) {
  const m = new Map();
  const add = (g) => { const n = g.typeLine || g.baseType; if (n) m.set(n, g); };
  if (game === "poe2") {
    for (const s of data.skills ?? []) { add(s); for (const x of s.socketedItems ?? []) add(x); }
  } else {
    for (const it of data.equipment ?? []) for (const g of it.socketedItems ?? []) if (rarityOf(g) === "gem") add(g);
  }
  return m;
}

// Card de avisos: atributos insuficientes p/ items/gems, e mana insuficiente
// p/ alguma skill. (Regen de vida vs degen ainda não — o calc não modela o
// dano recebido/degen; ver project_perf_compiled_review.) Pedido do user
// 2026-10-31. Tenta ser razoável sem bloquear a volta aos cálculos de dano.
function warningsHtml(r, data) {
  const warns = [];
  const attr = { Str: r.stats?.Str?.value ?? 0, Dex: r.stats?.Dex?.value ?? 0, Int: r.stats?.Int?.value ?? 0 };
  const level = r.level ?? data?.level ?? 0;
  const checkReq = (it, label) => {
    for (const req of it.requirements ?? []) {
      const need = Number(req.values?.[0]?.[0] ?? 0);
      if (!need) continue;
      if (req.name === "Level") {
        if (level && level < need) warns.push(t("{label}: requires level {need} (you have {level}).", { label, need, level }));
      } else {
        const key = /^str/i.test(req.name) ? "Str" : /^dex/i.test(req.name) ? "Dex" : /^int/i.test(req.name) ? "Int" : null;
        if (key && attr[key] < need) warns.push(`${label}: requer ${need} ${key} (tens ${Math.round(attr[key])}).`);
      }
    }
  };
  if (data) {
    for (const it of data.equipment ?? []) {
      checkReq(it, it.name || it.typeLine || it.baseType || "Item");
      for (const g of it.socketedItems ?? []) if (rarityOf(g) === "gem") checkReq(g, g.typeLine || g.baseType || "Gem");
    }
    for (const s of data.skills ?? []) {
      checkReq(s, s.typeLine || s.baseType || "Skill");
      for (const x of s.socketedItems ?? []) checkReq(x, x.typeLine || x.baseType || "Support");
    }
  }
  const manaAvail = r.stats?.ManaUnreserved?.value ?? r.stats?.Mana?.value ?? 0;
  for (const sk of r.skills ?? []) {
    const cost = sk.stats?.CostMana?.value;
    if (cost != null && manaAvail && cost > manaAvail) warns.push(t("{name}: costs {cost} mana, you only have {avail} free.", { name: sk.name, cost: Math.round(cost), avail: Math.round(manaAvail) }));
  }
  const uniq = [...new Set(warns)];
  if (!uniq.length) return ""; // sem avisos → não mostra card nenhum
  return `<div class="calc-warnings"><div class="calc-warnings-h">⚠ Avisos (${uniq.length})</div>${uniq
    .map((w) => `<div class="calc-warning">${esc(w)}</div>`)
    .join("")}</div>`;
}

export function renderCalculator(container, nav, arg) {
  if (arg) lastCharacter = arg;
  container.innerHTML = `
    <div class="calc">
      <h2 style="margin-top:0;">Build</h2>
      <div class="calc-toolbar">
        <button data-action="back" class="btn" title=t("Back to character")>← Personagem</button>
        <strong id="calc-charname" class="calc-charname"></strong>
        <div class="poe-swap" id="calc-swap" style="display:none;"><button data-set="1" class="active">I</button><button data-set="2">II</button></div>
        <button data-action="recalc" class="btn">Recalcular</button>
        <span id="calc-status" class="calc-note"></span>
      </div>
      <div id="calc-body"><p class="calc-note">Abre uma personagem na tab Personagens e carrega em "Ver build".</p></div>
    </div>`;

  // A personagem vem sempre da tab Personagens (não há troca aqui — decisão do
  // user 2026-10-31). `charName` é o único "estado" de qual build mostrar.
  let charName = lastCharacter || null;
  const nameLabel = container.querySelector("#calc-charname");
  const body = container.querySelector("#calc-body");
  const statusEl = container.querySelector("#calc-status");
  const swap = container.querySelector("#calc-swap");
  // Listeners vão no root `.calc` (novo a cada render), NÃO no `container`
  // partilhado — senão cada reabertura do Calculator acumulava mais um
  // listener de click e o toggle do pin corria N vezes (par = volta a null =
  // "o pin deixou de funcionar"). O innerHTML limpa o root → os antigos morrem.
  const root = container.querySelector(".calc");
  let weaponSet = 1;
  let result = null;
  const tip = document.createElement("div");
  tip.className = "calc-tip";
  tip.style.display = "none";
  container.appendChild(tip);

  const setStatus = (t, err = false) => {
    statusEl.textContent = t;
    statusEl.style.color = err ? "var(--bad)" : "";
  };

  async function calculate() {
    const name = charName;
    if (!name) return;
    lastCharacter = name;
    supContribCache.clear();
    setStatus(t("calculating..."));
    try {
      result = await invoke("calculate_character", { name, weaponSet });
      // Gems cruas (p/ tooltip estilo jogo) + avisos (atributos/mana).
      let savedData = null;
      try {
        savedData = (await invoke("get_saved_character", { name }))?.data ?? null;
      } catch (err) {
        logError("calculator.saved", err);
      }
      gemMap = savedData ? buildGemMap(savedData, result.game) : new Map();
      nameLabel.textContent = `${name} · nv ${savedData?.level ?? "?"} ${savedData?.class ?? ""}`.trim();
      const src = result.source === "pack" ? ` · ${t("game data from offline pack")} (${result.fallback_reason ?? ""})` : "";
      setStatus(t("linked {at} · {n} lines used", { at: result.linked_at ?? "?", n: result.lines_used }) + src);
      body.innerHTML = `
        ${warningsHtml(result, savedData)}
        <div class="calc-layout">
          ${panelHtml(result)}
          <div class="calc-side">
            ${configHtml(result)}
            ${skillsHtml(result)}
            ${result.notes.map((n) => `<p class="calc-note warn">${esc(n)}</p>`).join("")}
            <p class="calc-note">${t("Hover a stat to see where it comes from. Resistance penalty, enemy, charges and conditions: Config panel (like PoB). Skill DPS doesn't count the enemy yet (resistances/armour).")}</p>
            ${ignoredHtml(result)}
          </div>
        </div>`;
      refreshPinHud(result);
      syncActiveBuild();
      fillSupportDeltas();
    } catch (err) {
      result = null;
      body.innerHTML = `<p class="calc-note" style="color:var(--bad);">${esc(String(err))}</p>`;
      setStatus("");
      logError("calculator.calculate", err);
    }
  }

  function loadCharacters() {
    if (charName) calculate();
    else nameLabel.textContent = "— nenhuma personagem —";
  }

  // Ponto 2: regista a build aberta + a skill fixada (pin) no backend, pra o
  // price check (janela à parte) poder comparar um item com o equipado. A skill
  // de referência vem do pin; sem pin, o backend usa a de maior DPS.
  function syncActiveBuild() {
    if (!charName) return;
    let skillGroup = null, skillName = null, skillPart = null;
    if (pinnedKey && result) {
      const sk = result.skills.find((s) => `k:${s.group}:${s.name}` === pinnedKey);
      if (sk) { skillGroup = sk.group; skillName = sk.name; skillPart = sk.part ?? null; }
    }
    invoke("set_active_build", { character: charName, weaponSet, skillGroup, skillName, skillPart }).catch(() => {});
  }

  root.addEventListener("click", (e) => {
    const b = e.target.closest("button");
    if (!b) return;
    // Pin: fixa/desafixa a skill. preventDefault p/ não abrir/fechar o <details>.
    if (b.dataset.pinKey !== undefined) {
      e.preventDefault();
      e.stopPropagation();
      const k = b.dataset.pinKey;
      pinnedKey = pinnedKey === k ? null : k;
      container.querySelectorAll("[data-pin-key]").forEach((x) => x.classList.toggle("on", x.dataset.pinKey === pinnedKey));
      refreshPinHud(result);
      syncActiveBuild();
      return;
    }
    // Volta à PERSONAGEM da build (não à lista) — senão tinha de se procurar
    // outra vez. `charName` abre direto a vista da personagem.
    if (b.dataset.action === "back") { nav?.open("characters", charName); return; }
    if (b.dataset.action === "recalc") calculate();
    if (b.dataset.action === "cfg-reset" && charName) {
      invoke("set_character_config", { name: charName, var: "", value: null })
        .then(calculate)
        .catch((err) => logError("calculator.config", err));
      return;
    }
    // Tab duma parte da skill: só redesenha a coluna das skills.
    if (b.dataset.partKey && result) {
      partTab.set(b.dataset.partKey, Number(b.dataset.partIdx));
      const side = container.querySelector(".calc-skills");
      if (side) side.outerHTML = skillsHtml(result);
      return;
    }
    if (b.dataset.set) {
      weaponSet = Number(b.dataset.set);
      swap.querySelectorAll("button").forEach((x) => x.classList.toggle("active", x === b));
      calculate();
    }
  });
  // Configuração: grava e recalcula.
  root.addEventListener("change", async (e) => {
    const el = e.target;
    if (el.dataset.action === "cfg-all") {
      showAllConfig = el.checked;
      const panel = container.querySelector(".calc-config");
      if (panel && result) panel.outerHTML = configHtml(result);
      return;
    }
    const v = el.dataset.cfg;
    if (!v || !charName) return;
    let value = null;
    if (el.dataset.kind === "check") value = el.checked;
    else if (el.tagName === "SELECT") value = JSON.parse(el.value);
    else if (el.value.trim() !== "") value = Number(el.value);
    try {
      await invoke("set_character_config", { name: charName, var: v, value });
      calculate();
    } catch (err) {
      setStatus(String(err), true);
      logError("calculator.config", err);
    }
  });
  // Contribuição % do support (item 4): quanto este support dá ao DPS da sua
  // skill (override-diff tirando o support). Lazy + cache por item_id do
  // support. `source_contribution` com owner ("support", id).
  const supContribCache = new Map();
  // Contribuição de support: motor PoB (gem_toggle_dps por nome) com fallback
  // ao calc Rust antigo. Mesma shape (Vec<StatDelta>) → supDpsIncrease igual.
  async function supContrib(x, sk) {
    try {
      const d = await invoke("pob_source_contribution", {
        name: charName, ownerType: "support", supportName: x.name, skillGroup: sk.group, gain: true, weaponSet,
      });
      // Array vazio = o motor PoB não mediu efeito (ex. build poe1) → cai no Rust.
      if (Array.isArray(d) && d.length) return d;
    } catch (e) {
      console.warn("pob_source_contribution (support) fallback:", e);
    }
    return invoke("source_contribution", {
      name: charName, ownerType: "support", ownerId: x.id,
      skillGroup: sk.group, skillName: sk.name, skillPart: sk.part ?? null, weaponSet,
    });
  }
  let lastSupKey = null;

  // DPS que cada support acrescenta à sua skill (override-diff tirando o
  // support). Mostra "+X%" inline no chip, preenchido async. delta/sem =
  // quanto MAIS dá (não a quota do total). Reusa supContribCache por item_id.
  function supDpsIncrease(deltas) {
    if (!Array.isArray(deltas)) return null;
    const d = deltas.find((x) => ["CombinedDPS", "EffectiveDPS", "DPS", "AverageDamage"].includes(x.stat));
    if (!d) return null;
    const without = d.base - d.delta;
    if (!(without > 0) || !(d.delta > 0)) return null;
    return (d.delta / without) * 100;
  }
  async function fillSupportDeltas() {
    if (!result || !charName) return;
    for (const el of body.querySelectorAll(".sup-dps[data-supdps]")) {
      const [si, xi] = el.dataset.supdps.split(":").map(Number);
      const x = result.skills?.[si]?.supports?.[xi];
      if (!x || !x.applies || !x.name) continue;
      const key = x.id || x.name;
      let deltas = supContribCache.get(key);
      if (!Array.isArray(deltas)) {
        try {
          const sk = result.skills[si];
          deltas = await supContrib(x, sk);
          supContribCache.set(key, deltas || []);
        } catch (err) {
          supContribCache.set(key, []);
          logError("calculator.supdelta", err);
          continue;
        }
      }
      const inc = supDpsIncrease(deltas);
      if (inc != null && isFinite(inc)) {
        el.textContent = ` +${inc >= 100 ? Math.round(inc) : inc.toFixed(1)}%`;
        el.classList.add("on");
      }
    }
  }
  function showSupTip(si, xi, cx, cy) {
    const x = result?.skills?.[si]?.supports?.[xi];
    if (!x) {
      tip.style.display = "none";
      return;
    }
    let html = supportTipHtml(x);
    if (x.applies && x.name && charName) {
      const sk = result.skills[si];
      const key = x.id || x.name;
      lastSupKey = key;
      html += `<div class="b">${contributionHtml(supContribCache.get(key))}</div>`;
      if (!supContribCache.has(key)) {
        supContribCache.set(key, "pending");
        supContrib(x, sk)
          .then((d) => {
            supContribCache.set(key, d || []);
            if (lastSupKey === key && tip.style.display === "block") showSupTip(si, xi, cx, cy);
          })
          .catch((err) => {
            supContribCache.set(key, []);
            logError("calculator.contrib", err);
          });
      }
    }
    tip.classList.remove("gem");
    tip.innerHTML = html;
    tip.style.display = "block";
    placeTip(tip, cx, cy);
  }

  root.addEventListener("mousemove", (e) => {
    if (!result) {
      tip.style.display = "none";
      return;
    }
    // Prioridade: support > stat (breakdown) > linha da skill (gem hover).
    const sup = e.target.closest("[data-sup]");
    const statEl = e.target.closest("[data-stat]");
    const rowEl = e.target.closest("[data-skill-row]");
    if (sup) {
      const [si, xi] = sup.dataset.sup.split(":").map(Number);
      showSupTip(si, xi, e.clientX, e.clientY);
      return;
    }
    lastSupKey = null;
    let html = "";
    if (statEl) {
      const sk = statEl.closest("[data-skill]");
      html = tipHtml(sk ? result.skills[Number(sk.dataset.skill)].stats : result.stats, statEl.dataset.stat);
    } else if (rowEl) {
      html = skillTipHtml(result.skills[Number(rowEl.dataset.skillRow)]);
    }
    if (!html) {
      tip.style.display = "none";
      return;
    }
    // Tooltip de skill usa o aspeto do jogo (.poe-tooltip) — o container não
    // deve pôr a sua própria moldura por cima.
    tip.classList.toggle("gem", !!rowEl && !sup && !statEl);
    tip.innerHTML = html;
    tip.style.display = "block";
    placeTip(tip, e.clientX, e.clientY);
  });
  root.addEventListener("mouseleave", () => (tip.style.display = "none"));
  // `toggle` não sobe na árvore — apanhado na fase de captura.
  root.addEventListener(
    "toggle",
    (e) => {
      const key = e.target.dataset?.key;
      if (key) e.target.open ? openKeys.add(key) : openKeys.delete(key);
    },
    true
  );

  // Weapon set só faz sentido com troca de armas — mostra sempre (PoE1 e
  // PoE2 têm I/II); a Rust ignora o set se não houver itens nele.
  swap.style.display = "";
  loadCharacters();
}
