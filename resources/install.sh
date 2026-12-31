#!/usr/bin/env bash
# Installs the COSMIC Gallery icon and desktop entry for the current user.
#
# Usage: resources/install.sh
#
# The desktop entry runs the project's own binary: target/release if it exists,
# otherwise target/debug. Build first with `cargo build` (or --release).
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
project="$(dirname "$here")"
bin="$project/target/release/cosmic-gallery"
[ -x "$bin" ] || bin="$project/target/debug/cosmic-gallery"
[ -x "$bin" ] || { echo "No built binary found; run cargo build first." >&2; exit 1; }

icon_dir="${XDG_DATA_HOME:-$HOME/.local/share}/icons/hicolor"
app_dir="${XDG_DATA_HOME:-$HOME/.local/share}/applications"

mkdir -p "$icon_dir/scalable/apps" "$app_dir"
cp "$here/icons/hicolor/scalable/apps/com.dreamingmadness.CosmicGallery.svg" "$icon_dir/scalable/apps/"
[ -f "$icon_dir/index.theme" ] || cp /usr/share/icons/hicolor/index.theme "$icon_dir/index.theme"

sed "s|@EXEC@|$bin|g" "$here/com.dreamingmadness.CosmicGallery.desktop.in" \
    > "$app_dir/com.dreamingmadness.CosmicGallery.desktop"

# A partial user icon theme makes gtk-update-icon-cache write an invalid cache,
# so drop any stale one instead; GTK and COSMIC scan the directory directly.
rm -f "$icon_dir/icon-theme.cache"
command -v update-desktop-database >/dev/null && update-desktop-database -q "$app_dir" || true

echo "Installed icon and desktop entry (Exec=$bin)"
