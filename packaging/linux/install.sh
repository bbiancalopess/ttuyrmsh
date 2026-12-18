#!/bin/sh
# Installs ttuyrmsh for you alone, no root: the programs in ~/.local/bin,
# the app in your menu. `./install.sh --uninstall` takes it away again
# (your sign-in and cache stay: `ttuyrmsh logout` forgets the sign-in).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
bin="$HOME/.local/bin"
apps="${XDG_DATA_HOME:-$HOME/.local/share}/applications"
icons="${XDG_DATA_HOME:-$HOME/.local/share}/icons/hicolor/256x256/apps"

if [ "${1:-}" = "--uninstall" ]; then
  rm -f "$bin/ttuyrmsh" "$bin/ttuyrmsh-gui" "$apps/ttuyrmsh.desktop" "$icons/ttuyrmsh-gui.png"
  echo "ttuyrmsh removed."
  exit 0
fi

mkdir -p "$bin" "$apps" "$icons"
install -m 755 "$here/ttuyrmsh" "$here/ttuyrmsh-gui" "$bin/"
install -m 644 "$here/ttuyrmsh-gui.png" "$icons/"
# the full path: a menu may not look in ~/.local/bin
sed "s|^Exec=ttuyrmsh-gui|Exec=$bin/ttuyrmsh-gui|" "$here/ttuyrmsh.desktop" > "$apps/ttuyrmsh.desktop"
command -v update-desktop-database >/dev/null && update-desktop-database "$apps" 2>/dev/null || true

echo "ttuyrmsh installed: open it from your menu, or run ttuyrmsh-gui (ttuyrmsh is the terminal app)."
# the window needs WebKitGTK 4.1, which most desktops have
if ! ldconfig -p 2>/dev/null | grep -q libwebkit2gtk-4.1; then
  echo
  echo "The window needs WebKitGTK 4.1, not found here. Install it, then open ttuyrmsh:"
  echo "  Ubuntu/Debian: sudo apt install libwebkit2gtk-4.1-0"
  echo "  Fedora:        sudo dnf install webkit2gtk4.1"
  echo "  Arch:          sudo pacman -S webkit2gtk-4.1"
fi
