---
version: 1
slug: "src-index-html"
primary_target: "src/index.html"
related_targets: []
---

# Main window shell (src/index.html + module views)

Scope: the main ExilePanel window, all modules (Price Check, Calculator, Personagens, Stashes, Settings). Mode: Operate.
Audience/job: the author, next to the game or planning builds; reading dense numbers (stats, DPS, prices) and switching modules fast.
Constraints: plain HTML/CSS/JS, Tauri WebKitGTK; game-faithful zones stay dark and untouched by theme: item tooltips (poe-item.css), inventory grid, passive tree canvas, quick-check overlay window.
Pinned by user: visual direction = PoB Redux (reference/pob-redux-src/src/app.css), themes Dark (default) / Wraeclast / Light, Fontin SmallCaps bundled for headings.
Step plan: 1 tokens + themes + contrast/scale (this round); 2 Fontin headings; 3 Calculator Overview; 4 Ctrl+K palette.

## Direction contract

THESIS: A monochrome, hairline working surface where colour only ever means something from the game (life, mana, ES, elements, rarity, gems, currency). Refuses the gold-on-black "game launcher" chrome the app has today and the grey-card SaaS dashboard.
OWN-WORLD: oklch ladder grounds bg-0..3 at one hue per theme, hairline lines line-0..2, ink fg-0 plus ramp fg-1..4; accent = ink itself on Dark, parchment gold on Wraeclast, warm ink on Light. 26px controls, 3-5px radii, small 11-13px UI type, tabular numbers, uppercase tracked labels.
STORY: The user sees numbers first, in the game's own colours; chrome recedes to lines. They pick a theme and contrast/scale in Settings and every module follows.
FIRST VIEWPORT: Left rail (brand, modules, Settings at bottom) on bg-1 with hairline; content on bg-0; active module marked by bg-active fill + fg-0 ink, no coloured side bar.
FORM: user-pinned (PoB Redux design language); seed: none (pinned by user, roll not run).
FINISH: unreviewed and undocumented is unfinished; this build ends with the finish review, the verdict, DESIGN.md, and every shipping raster carrying its provenance
