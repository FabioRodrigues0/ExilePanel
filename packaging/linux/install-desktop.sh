#!/bin/sh
# Instala o atalho e os ícones hicolor no prefixo do utilizador (~/.local).
# Corre a partir de qualquer sítio: resolve o repo relativamente a este script.
set -eu

SCRIPT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
REPO_ROOT=$(CDPATH= cd -- "$SCRIPT_DIR/../.." && pwd)
BRAND="$REPO_ROOT/assets/branding/icon"

PREFIX="${XDG_DATA_HOME:-$HOME/.local/share}"
BIN_DIR="${EXILEPANEL_BIN_DIR:-$HOME/.local/bin}"
ICON_NAME=exilepanel-gpui

if [ ! -f "$BRAND/icon_256.png" ]; then
  echo "ícones de marca não encontrados em $BRAND" >&2
  exit 1
fi

install -d "$BIN_DIR"
install -m 0755 "$SCRIPT_DIR/exilepanel-gpui" "$BIN_DIR/exilepanel-gpui"

# Ícones hicolor: usar os PNG já gerados na marca (não redimensionar).
# 1024 não é um tamanho hicolor standard, mas alguns temas aceitam-no.
for size in 16 32 48 64 128 256 512 1024; do
  src="$BRAND/icon_${size}.png"
  if [ -f "$src" ]; then
    dest_dir="$PREFIX/icons/hicolor/${size}x${size}/apps"
    install -d "$dest_dir"
    install -m 0644 "$src" "$dest_dir/${ICON_NAME}.png"
  fi
done

install -d "$PREFIX/applications"
desktop_out="$PREFIX/applications/${ICON_NAME}.desktop"
# Exec com caminho absoluto: o PATH dum atalho de ambiente de trabalho
# muitas vezes não inclui ~/.local/bin.
sed "s|^Exec=exilepanel-gpui$|Exec=$BIN_DIR/exilepanel-gpui|" \
  "$SCRIPT_DIR/exilepanel-gpui.desktop" > "$desktop_out"
chmod 0644 "$desktop_out"

if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database "$PREFIX/applications" >/dev/null 2>&1 || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
  gtk-update-icon-cache -f -t "$PREFIX/icons/hicolor" >/dev/null 2>&1 || true
fi
if command -v xdg-desktop-menu >/dev/null 2>&1; then
  xdg-desktop-menu forceupdate >/dev/null 2>&1 || true
fi

echo "Instalado:"
echo "  atalho  $desktop_out"
echo "  launcher $BIN_DIR/exilepanel-gpui"
echo "  ícones  $PREFIX/icons/hicolor/*/apps/${ICON_NAME}.png"
echo "WM_CLASS / app_id: exilepanel-gpui (tem de coincidir com StartupWMClass)."
