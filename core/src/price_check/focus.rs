// Deteção de foco da janela do jogo em Linux — via xdotool, mesma
// abordagem do reference/poe2-currency-overlay-src/linux-focus.js. Diferença:
// eles precisam de cache (poll repetido durante keystroke synthesis); nós só
// chamamos isto UMA vez por hotkey, só pra anotar a mensagem de erro quando
// não se encontra item novo no clipboard — não vale a pena a complexidade
// deles aqui.
use std::process::Command;

const GAME_CLASS_MATCH: &[&str] = &["steam_app_2694490", "pathofexile"];
const GAME_TITLE_MATCH: &str = "path of exile 2";

// None = não deu pra saber (xdotool ausente/falhou); Some(true/false) = confirmado.
pub fn game_has_focus() -> Option<bool> {
    let id = run_xdotool(&["getactivewindow"])?;
    let id = id.trim();
    if id.is_empty() {
        return None;
    }

    if let Some(class) = run_xdotool(&["getwindowclassname", id]) {
        let class_lower = class.to_lowercase();
        if GAME_CLASS_MATCH.iter().any(|m| class_lower.contains(m)) {
            return Some(true);
        }
    }

    if let Some(title) = run_xdotool(&["getwindowname", id]) {
        if title.to_lowercase().contains(GAME_TITLE_MATCH) {
            return Some(true);
        }
    }

    Some(false)
}

fn run_xdotool(args: &[&str]) -> Option<String> {
    let output = Command::new("xdotool").args(args).output().ok()?;
    if !output.status.success() {
        return None;
    }
    String::from_utf8(output.stdout).ok()
}

// Histórico de tentativas de sintetizar o Ctrl+C sozinho (2026-09-07), todas
// abandonadas — ver SPEC.md M2:
// 1. `xdotool key ctrl+c` (XTEST, sem --clearmodifiers) — causou side effect real
//    (Ctrl+Click a mover item pra stash, stuck modifier).
// 2. `/dev/uinput` via ydotool — plumbing confirmado 100% (daemon, permissões,
//    libinput a ver o device), testado A/B contra PoE1 (funcionou, copiou item
//    completo) vs PoE2 (nunca chegou, nem pra texto normal) — PoE2 especificamente
//    ignora/filtra o dispositivo virtual. PoE1 aceita, PoE2 não.
// 3. `xdotool key --clearmodifiers ctrl+c` (XTEST) — chega ao PoE2 (confirmado
//    pelos 2 apps de referência), mas no Mutter/GNOME deste sistema todo XTEST-
//    sobre-XWayland passa pelo portal RemoteDesktop a cada press — não é só popup
//    incómodo, ativa a partilha de ecrã real do GNOME (disruptivo, já confirmado
//    2x). Inviável pra um hotkey repetido.
// Solução adotada: nenhuma síntese. Ver mod.rs `start_clipboard_watcher` — vigia o
// clipboard e reage ao Ctrl+C manual que o jogador já faz (mesma técnica do Exiled
// Exchange 2, o overlay PoE2 mais usado em Linux).
