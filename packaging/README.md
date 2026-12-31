# COSMIC Gallery

A photo and video gallery for the COSMIC desktop. It shows your library by capture
date, in a virtual grid, with previews cached under `~/.cache/cosmic-gallery`.

Licence: GPL-3.0-or-later (see `LICENSE`).

## Install

```
unzip cosmic-gallery-*.zip
cd cosmic-gallery-*
./install.sh
```

The app goes to `~/.local/share/cosmic-gallery`, with a launcher at
`~/.local/bin/cosmic-gallery` and an entry in the application menu.

## Requirements

The release package bundles the runtime tools it needs, so only the desktop's
own pieces are required:

| Needed for | Program or library | Provided |
|---|---|---|
| Video dates, thumbnails, copy as MP4 | `ffmpeg`, `ffprobe` | bundled static builds in `bin/` |
| HEIC, HEIF and AVIF photos | libheif with its codec plugins | bundled in `lib/` |
| Window display libraries | `libxkbcommon`, `libwayland-client`, `libwayland-egl` | bundled in `lib/` |
| C/C++ runtime used by libheif | `libstdc++`, `libz`, `libffi` | bundled in `lib/` |
| Opening videos | `mpv` (optional) | system; without it the desktop's default app is used |
| Opening photos, folders and other files | `xdg-desktop-portal` | system (every major desktop provides it) |
| Moving files to the Trash | the freedesktop Trash | built in |
| Window display | glibc 2.39+, a Wayland compositor, Vulkan or OpenGL/GLES drivers, XKB data (`/usr/share/X11/xkb`) | system |
| Symbolic icons | an XDG icon theme (`Cosmic`, else `Adwaita`/`breeze`/`Pop`/`Yaru`/…) | system; COSMIC icons are used when installed, otherwise the app falls back to the first installed desktop theme |

The package is built on Pop!_OS 24.04 (glibc 2.39), so it runs on distros with
glibc 2.39 or newer. A Wayland session is required. GPU drivers (Mesa Vulkan or
EGL) and the XKB keyboard data are supplied by the host desktop; everything
else the app links or dlopens ships in `lib/` and `bin/`, so no `ffmpeg`,
`libheif` or `xkbcommon` packages need to be installed.

A tool is looked up in `bin/` and `lib/` next to the program first, then on `PATH`.
Packages built with `BUNDLE_TOOLS=0` ship neither folder and use the system's
ffmpeg and libheif instead.

## Building the package

```bash
scripts/package.sh
```

The script builds the release binary and writes `dist/cosmic-gallery-<version>.zip`
and its `.sha256` file. It downloads the pinned BtbN static `ffmpeg`/`ffprobe` archive into
`.cache/ffmpeg/<version>/` and verifies its SHA-256; `FFMPEG_DIR=/path/with/ffmpeg/and/ffprobe`
overrides it with an explicit static pair. `LIBHEIF_DIR=/path/with/libheif.so.1`
overrides the system libheif (its `libheif/plugins` or `plugins` directory beside
it is copied too). The script verifies that every non-glibc dependency of the
staged binary, libheif, plugins and bundled libraries resolves from `lib/`.

## Third-party software

The bundled `bin/` and `lib/` hold third-party programs, distributed under their
own licences:

- FFmpeg (`bin/ffmpeg`, `bin/ffprobe`), a static build configured with
  `--enable-gpl --enable-version3`: GNU GPL v3 (https://ffmpeg.org).
- libheif (`lib/libheif.so.1`, `lib/libheif/plugins/`): GNU LGPL v3
  (https://github.com/strukturag/libheif).
- shared libraries the bundled libheif needs: `lib/libde265.so.0` (LGPL v3,
  https://github.com/strukturag/libde265), `lib/libaom.so.3` (BSD-2-Clause,
  https://aomedia.googlesource.com/aom), `lib/libsharpyuv.so.0` (BSD-3-Clause,
  https://chromium.googlesource.com/webm/libwebp).
- libstdc++ (`lib/libstdc++.so.6`): GNU GPL v3 with the GCC Runtime Library
  Exception (https://gcc.gnu.org). `lib/libz.so.1`: zlib licence
  (https://zlib.net). `lib/libffi.so.8`: MIT (https://github.com/libffi/libffi).
- libxkbcommon (`lib/libxkbcommon.so.0`): MIT (https://xkbcommon.org).
  libwayland-client and libwayland-egl (`lib/libwayland-*.so.*`): MIT
  (https://wayland.freedesktop.org).

If you redistribute the package, the GPL and LGPL require that the corresponding
source code is available to the recipients: either shipped with the package or
through a written offer.

## Uninstall

```
rm -rf ~/.local/share/cosmic-gallery ~/.local/bin/cosmic-gallery
rm -f ~/.local/share/applications/com.dreamingmadness.CosmicGallery.desktop
rm -f ~/.local/share/icons/hicolor/scalable/apps/com.dreamingmadness.CosmicGallery.svg
```
