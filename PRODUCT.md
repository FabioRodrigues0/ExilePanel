# Product

<!-- impeccable:product-schema 1 -->

## Platform

web

Desktop app only (Tauri webview, Linux). No web version planned.

## Users

The author is the only user for now: a Path of Exile player on Linux (Bazzite) who plays PoE1 and PoE2. Releasing to other players is undecided.

## Product Purpose

ExilePanel is one desktop app for a PoE player. It checks item prices, shows stash tabs and the account's characters, and calculates character stats and skill DPS. Success means the player stops needing several separate tools, and the numbers can be trusted: they match PoB, and later the game.

## Positioning

- **Own calculation engine on a database.** Game data lives in a database built by the companion app ExilePanelAdmin. The character import links each mod line to that data once, and the Calculator never parses text. PoB is only a bootstrap data source and a comparison oracle (`tools/pob-headless`). The goal is to go beyond what PoB marks as "not implemented", validated against the game.
- **Everything in one app.** Trade price check, stashes, characters and calculator share one backend and one database, and the account connects through the official OAuth API.

## Operating Context

- **Next to the game:** main window on a second monitor or reached with alt-tab during play.
- **Over the game:** the quick price-check window opens from a global hotkey (clipboard watcher), always-on-top near the cursor, separate from the main window.
- **Away from the game:** long build-analysis sessions in the Calculator, compared side by side with PoB.
- Both games (PoE1 and PoE2) are supported. Which game is active is a toggle in Settings.

## Capabilities and Constraints

- Main navigation: Price Check, Calculator (character stats and skills, like PoB's Calcs tab, plus a Configuração panel like PoB's Config tab), Personagens (items, passive tree, skills) and Stashes.
- Trade requests use the POESESSID cookie. OAuth (client_id `exilepanel`) covers characters and stashes. The stash API works for PoE1 only, because GGG's API doesn't expose PoE2 stashes.
- Game data comes from the ExilePanelAdmin database first, with an exported offline pack as fallback.
- Stack: Tauri, Rust backend, plain HTML/CSS/JS frontend with no framework, and SQLite. Development happens in the `exilepanel-dev` distrobox.
- The UI text is Portuguese (pt-PT). Game terms stay in English (skill, item, mod and stat names).

## Brand Commitments

- Name: ExilePanel.
- Game-faithful presentation where the game has a canonical look: item tooltips, inventory layout, passive tree and game art.
- The author asked for the app's general look to follow PoB Redux (`reference/pob-redux-src`, MIT).

## Evidence on Hand

- Real account characters (PoE1 and PoE2) imported through the API, used for testing.
- PoB headless comparisons (`tools/pob-headless/compare.sh`).
- No users, testimonials or public release yet.

## Product Principles

1. Trustworthy numbers first: match PoB, then the game, and show where a number comes from.
2. Data, not text: every calculation reads linked database rows, never mod strings.
3. One app, one database: new features become modules of the shell, not separate tools.
4. In-game use must be fast: the overlay answers with a single action and stays out of the way.
