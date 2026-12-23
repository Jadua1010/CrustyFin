#!/bin/sh
# Installs JaduaMediaClient for the current user: the app command, an app menu entry and the
# dock icon. Run it from the extracted release folder. `./install.sh --uninstall` removes them.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
bin="${XDG_BIN_HOME:-$HOME/.local/bin}/JaduaMediaClient"
legacy_bin="${XDG_BIN_HOME:-$HOME/.local/bin}/crustyfin"
data="${XDG_DATA_HOME:-$HOME/.local/share}"
icon="$data/icons/hicolor/1024x1024/apps/JaduaMediaClient.png"
legacy_icon="$data/icons/hicolor/1024x1024/apps/crustyfin.png"
# Window lists that look an icon up by the window's app ID (wf-shell's, for one) need it named
# after that ID, in a size folder the hicolor theme lists. The 1024px image is scaled to fit.
app_id_icon="$data/icons/hicolor/512x512/apps/com.crustyfin.desktop.png"
launcher="$data/applications/com.crustyfin.desktop.desktop"

refresh_menus() {
	update-desktop-database "$data/applications" >/dev/null 2>&1 || true
	gtk-update-icon-cache -q -t "$data/icons/hicolor" >/dev/null 2>&1 || true
}

if [ "${1:-}" = "--uninstall" ]; then
    rm -f "$bin" "$legacy_bin" "$icon" "$legacy_icon" "$app_id_icon" "$launcher"
	refresh_menus
    echo "JaduaMediaClient removed. Your settings and sign-ins were kept."
	exit 0
fi

rm -f "$legacy_bin" "$legacy_icon"
install -Dm755 "$here/JaduaMediaClient" "$bin"
install -Dm644 "$here/JaduaMediaClient.png" "$icon"
install -Dm644 "$here/JaduaMediaClient.png" "$app_id_icon"

# Desktop sessions often don't search ~/.local/bin, so the launcher names the exact files.
escape() { printf '%s' "$1" | sed 's/[\\&|]/\\&/g'; }
mkdir -p "$(dirname "$launcher")"
sed -e "s|^Exec=.*|Exec=\"$(escape "$bin")\"|" \
	-e "s|^Icon=.*|Icon=$(escape "$icon")|" \
	"$here/com.crustyfin.desktop.desktop" >"$launcher"
chmod 644 "$launcher"
refresh_menus

echo "JaduaMediaClient installed. Open it from your app menu, or run: $bin"
