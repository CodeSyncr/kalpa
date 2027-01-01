#!/bin/sh
# Installs Kalpa Code for you alone, or for everyone when run with sudo.
#
#	./install.sh            installs it, or replaces an older one
#	./install.sh --remove   takes it away again; your settings stay
set -eu
from=$(cd "$(dirname "$0")" && pwd)
if [ "$(id -u)" = 0 ]; then
	to=/opt/kalpa-code bin=/usr/local/bin share=/usr/local/share
else
	share=${XDG_DATA_HOME:-$HOME/.local/share}
	to=$HOME/.local/lib/kalpa-code bin=$HOME/.local/bin
fi
apps=$share/applications icons=$share/icons/hicolor/512x512/apps
refresh() {
	command -v update-desktop-database >/dev/null && update-desktop-database -q "$apps" 2>/dev/null || true
	command -v gtk-update-icon-cache >/dev/null && gtk-update-icon-cache -qtf "$share/icons/hicolor" 2>/dev/null || true
}
if [ "${1:-}" = --remove ]; then
	rm -rf "$to"
	rm -f "$bin/kalpa-code" "$apps/kalpa-code.desktop" "$icons/kalpa-code.png"
	refresh
	echo "Kalpa Code is removed."
	exit
fi
[ "$(uname -m)" = x86_64 ] || { echo "This build is for x86_64 computers, and this one is $(uname -m)." >&2; exit 1; }
[ "$from" != "$to" ] || { echo "Run the install.sh from the archive, not the installed one." >&2; exit 1; }
missing=$(ldd "$from/kalpa-code" 2>&1 | grep "not found" || true)
[ -z "$missing" ] || { echo "Your system lacks what Kalpa Code needs:" >&2; echo "$missing" >&2; exit 1; }
mkdir -p "$(dirname "$to")" "$bin" "$apps" "$icons"
# The new one is whole before the old one goes.
rm -rf "$to.new"
mkdir "$to.new"
cp -R "$from/kalpa-code" "$from/assets" "$to.new/"
rm -rf "$to"
mv "$to.new" "$to"
ln -sf "$to/kalpa-code" "$bin/kalpa-code"
sed "s|@EXEC@|\"$to/kalpa-code\"|" "$from/kalpa-code.desktop" > "$apps/kalpa-code.desktop"
cp "$from/icon.png" "$icons/kalpa-code.png"
refresh
echo "Kalpa Code is installed in $to. Find it among your applications, or run: $bin/kalpa-code"
ldconfig -p 2>/dev/null | grep -q libvulkan.so.1 || [ ! -x "$(command -v ldconfig)" ] || echo "It draws with Vulkan, which wasn't found. Install your graphics card's Vulkan driver first."
