# COSMIC Gallery

<img width="1265" height="752" alt="image" src="https://github.com/user-attachments/assets/e6a35342-f38d-40df-a1f9-e09c0f4fb857" />

A photo and video gallery for the COSMIC desktop on Wayland. It scans your
chosen folders, groups media by capture month, and displays it in a fast
virtual grid.

## Features

- Virtual grid sorted by capture date, with zoom and adjustable tile spacing
- HEIC/HEIF, JPEG, PNG, TIFF, WebP, and video support
- Cached thumbnails for fast scrolling
- Change photo and video timestamps with an explicit-day calendar dialog
- Hide or remove iPhone `IMG_####` / `IMG_E####` duplicates and duplicate copies
- Add/remove favourites
- Copy as file or copy for chat; move to Trash and undo deletes
- Open photos and videos with your preferred desktop app
- Map view for geotagged photos, via OpenStreetMap
- Optional search using local AI taggers (by choice) WD ViT Tagger or Gemma 4 E4B (llama.cpp)
  to label media and filter it
- ffmpeg and libheif are bundled with the app

## Requirements

Runs on a Wayland desktop with glibc 2.39+. Release packages bundle FFmpeg and
libheif; desktop integration uses `xdg-desktop-portal`.
Looks its best on COSMIC DE (with frosted glass effect support)

## AI Use Disclaimer

Created with the help of AI Agents.
Contributions are welcome. However, large AI Generated PRs are not going to be merged.

## Licence

GPL-3.0-or-later
