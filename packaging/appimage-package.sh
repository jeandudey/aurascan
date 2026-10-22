#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Jean-Pierre De Jesus DIAZ <me@jeandudey.tech>
# SPDX-License-Identifier: MIT
#
# Builds an AppImage out of the aurascan conda package: the package and the local packages it
# needs (pipewire, gst-plugins-bad) are published to dist/channel, installed with everything
# they depend on into dist/AppDir/usr, and packed with appimagetool.
#
# Usage: pixi run appimage-package
set -euo pipefail
cd "$(dirname "$0")/.."

CHANNEL=$PWD/dist/channel
APPDIR=$PWD/dist/AppDir

# Publishes aurascan and its source dependencies into a local channel (indexed).
(cd packages/aurascan && pixi publish --target-channel "$CHANNEL")

# The local channel goes first and strictly, so that its packages (pipewire with the GStreamer plugin,
# the patched gst-plugins-bad and hip-runtime-amd...) win over the ones of conda-forge.
micromamba create -y -p "$APPDIR/usr" --override-channels --channel-priority strict -c "file://$CHANNEL" -c conda-forge aurascan

# Everything is already in the prefix with relative RUNPATHs, so the AppDir only needs an AppRun,
# the desktop file and the icon. AppRun activates the prefix like conda does
# (etc/conda/activate.d), no variables are set by hand.
cat > "$APPDIR/AppRun" <<'APPRUN'
#!/usr/bin/env bash
export APPDIR="${APPDIR:-$(dirname "$(readlink -f "$0")")}"
export CONDA_PREFIX="$APPDIR/usr"
for script in "$CONDA_PREFIX"/etc/conda/activate.d/*.sh; do
    [ -e "$script" ] && . "$script"
done
exec "$CONDA_PREFIX/bin/aurascan" "$@"
APPRUN
chmod +x "$APPDIR/AppRun"

install -Dm644 data/tech.jeandudey.Aurascan.desktop -t "$APPDIR/usr/share/applications"
install -Dm644 data/tech.jeandudey.Aurascan.svg -t "$APPDIR/usr/share/icons/hicolor/scalable/apps"
install -m644 data/tech.jeandudey.Aurascan.desktop "$APPDIR/tech.jeandudey.Aurascan.desktop"
install -m644 data/tech.jeandudey.Aurascan.svg "$APPDIR/tech.jeandudey.Aurascan.svg"
ln -sf tech.jeandudey.Aurascan.svg "$APPDIR/.DirIcon"

ARCH=x86_64 appimagetool "$APPDIR" Aurascan-x86_64.AppImage
