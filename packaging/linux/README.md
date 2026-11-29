# Ícone e atalho Linux (app GPUI)

O binário GPUI corre como cliente X11/XWayland com `app_id` / `WM_CLASS`
`exilepanel-gpui`. O ícone da janela (`_NET_WM_ICON`) vai embutido no
binário a partir de `assets/branding/icon/icon_256.png`. No Wayland nativo
o GPUI não aplica esse campo — o ambiente de trabalho usa o ficheiro
`.desktop` e os ícones hicolor, desde que o `app_id` coincida com
`StartupWMClass` e com o nome do ficheiro (`exilepanel-gpui.desktop`).

## Instalar localmente

Na raiz do repo:

```sh
./packaging/linux/install-desktop.sh
```

Isto instala, no teu utilizador:

- `~/.local/bin/exilepanel-gpui` — launcher que corre o build
  `~/.cache/exilepanel-target/release/app-gpui` (ou `debug/` se ainda
  não houver release)
- `~/.local/share/applications/exilepanel-gpui.desktop`
- `~/.local/share/icons/hicolor/<tamanho>/apps/exilepanel-gpui.png`
  (16, 32, 48, 64, 128, 256, 512 e 1024)

Garante que `~/.local/bin` está no `PATH` se quiseres lançar o comando
no terminal. O atalho do menu usa o caminho absoluto do launcher.

Depois de instalar (ou de trocar o ícone), se o menu ou a barra de
tarefas ficarem com o ícone antigo, faz logout/login ou corre:

```sh
touch ~/.local/share/icons/hicolor ~/.local/share/applications
gtk-update-icon-cache -f -t ~/.local/share/icons/hicolor || true
update-desktop-database ~/.local/share/applications || true
```

## Compilar o binário

```sh
distrobox enter exilepanel-dev -- bash -lc 'export PATH=$HOME/.rustup/toolchains/1.95.0-x86_64-unknown-linux-gnu/bin:$PATH; export CARGO_TARGET_DIR=$HOME/.cache/exilepanel-target; cd /var/home/fabio/Documents/ExilePanel/ExilePanel/app-gpui && cargo build --release'
```

## Tauri

Os ícones do bundle Tauri estão em `src-tauri/icons/` (o mesmo conjunto
roxo). Para os regenerar a partir do master 1024px:

```sh
cargo tauri icon assets/branding/icon/icon_1024.png -o /tmp/exilepanel-tauri-icons
```

Depois copia `icon.icns` e os `Square*Logo.png` / `StoreLogo.png` para
`src-tauri/icons/`. Os PNG 32/128/256/512 e o `icon.ico` devem vir
directamente de `assets/branding/icon/` (já têm os tamanhos certos).
