// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // Força GTK/webview a correr como cliente X11 em vez de Wayland nativo.
    // O jogo (via Proton/XWayland) escreve o Ctrl+C no clipboard X11; sob
    // Wayland nativo o compositor (GNOME/Mutter) só entrega clipboard novo a
    // quem tem foco no momento, e não faz bridge automático pro lado
    // Wayland — o resultado era a app ler sempre o conteúdo antigo. Correndo
    // como cliente X11 também, lê o mesmo clipboard que o jogo escreve.
    #[cfg(target_os = "linux")]
    unsafe {
        std::env::set_var("GDK_BACKEND", "x11");
    }

    // tokio-console: regista subscriber tracing global ANTES do Tauri criar
    // o runtime. Porta via env TOKIO_CONSOLE_BIND (default 127.0.0.1:6669).
    console_subscriber::init();

    app_lib::run();
}
