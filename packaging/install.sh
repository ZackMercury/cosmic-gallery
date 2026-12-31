#!/usr/bin/env bash
# Installs COSMIC Gallery for the current user, from an unpacked release zip.
#
# The app goes to ~/.local/share/cosmic-gallery, with a launcher in ~/.local/bin,
# a desktop entry and the icon. Re-running it upgrades the install.
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
share="${XDG_DATA_HOME:-$HOME/.local/share}"
app="$share/cosmic-gallery"
apps="$share/applications"
icons="$share/icons/hicolor/scalable/apps"

mkdir -p "$app" "$apps" "$icons" "$HOME/.local/bin"

install -m755 "$here/cosmic-gallery" "$app/cosmic-gallery"
# Bundled tools are optional. Copy whichever the package includes.
for dir in bin lib; do
    if [ -d "$here/$dir" ]; then
        rm -rf "$app/$dir"
        cp -rp "$here/$dir" "$app/"
    fi
done

install -m644 "$here/icons/hicolor/scalable/apps/com.dreamingmadness.CosmicGallery.svg" "$icons/"
sed "s|@EXEC@|$app/cosmic-gallery|g" "$here/com.dreamingmadness.CosmicGallery.desktop.in" \
    > "$apps/com.dreamingmadness.CosmicGallery.desktop"
ln -sf "$app/cosmic-gallery" "$HOME/.local/bin/cosmic-gallery"

if command -v update-desktop-database >/dev/null; then
    update-desktop-database -q "$apps" || true
fi

echo "Installed COSMIC Gallery to $app"
case ":$PATH:" in
    *":$HOME/.local/bin:"*) ;;
    *) echo "Note: $HOME/.local/bin is not on PATH; run the app from the launcher instead." ;;
esac
