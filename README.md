# COSMIC Gallery

A photo and video gallery for the COSMIC desktop on Wayland. It scans your
chosen folders, groups media by capture month, and displays it in a fast
virtual grid.

## Features

- Virtual grid sorted by capture date, with zoom and adjustable tile spacing
- Recents, Favourites, Private (PIN-protected), and Map tabs
- HEIC/HEIF, JPEG, PNG, TIFF, WebP, and video support
- Cached thumbnails for fast scrolling
- Change photo and video timestamps with an explicit-day calendar dialog
- Hide or remove iPhone `IMG_####` / `IMG_E####` duplicates and duplicate copies
- Add/remove favourites and show a heart badge in Recents
- Copy as file or copy for chat; move to Trash and undo deletes
- Open photos and videos with your preferred desktop app
- Map view for geotagged photos, with OpenStreetMap tiles
- Optional local AI search using WD ViT Tagger or Gemma 4 E4B (llama.cpp)
  to label media and filter it from the left search sidebar
- Reproducible release packaging with bundled static FFmpeg and libheif

## Requirements

Runs on a Wayland desktop with glibc 2.39+. Release packages bundle FFmpeg and
libheif; desktop integration uses `xdg-desktop-portal`.

## Licence

GPL-3.0-or-later
