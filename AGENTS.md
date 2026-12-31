# AGENTS.md — cosmic-gallery

COSMIC Gallery: a photo and video gallery for the COSMIC desktop (Wayland).
It scans the configured folders recursively and shows the library as a
virtual grid of square tiles, grouped by month and sorted by capture date.
Other tabs show censored photos (PIN-gated) and a map of geotagged photos.

Licence: GPL-3.0-or-later (`LICENSE`, `Cargo.toml`).

## Working rules

- The user tests the UI by hand. **Do not capture screenshots to verify**
  unless asked. Say what was verified by build, unit test or code reading,
  and what still needs the user's run.
- Root-cause fixes, not speculative patches. When a symptom does not reproduce
  in a test, ask for the exact steps before changing code.
- Surgical changes when asked for one. Keep the build free of warnings.
- **Distribution constraint:** the app is distributed. libcosmic cannot be
  patched or vendored, and upstream does not accept AI-written PRs. Solve
  problems inside this project, using libcosmic's public APIs.
- Prefer existing libcosmic components (dialogs, menus, dropdowns) over
  hand-built widgets. Reuse the existing dialog pattern for new modals.
- Edits to this file need the user's approval unless the user asked for it.

## Environment

- Pop!_OS 24.04, COSMIC desktop, Wayland, dark theme.
- Workspace root: `/media/dreamingmadness/Data/Workspace/Cosmic/` (NTFS3
  autofs). The project folder is `cosmic-gallery` under `Cosmic`. Verify paths
  before `cd` or patching.
- Git repository initialized on branch `main` (initial commit `1c74927`, substate/module refactor `89bb2cd`). `target/`, `dist/`, `.cache/` and `*.log` are ignored.
- rustc 1.98.1, cargo at `~/.cargo/bin/cargo`. Build offline with the existing
  `Cargo.lock`. `cargo fetch` can fail on git resolution.
- No sudo. `libheif` headers are absent, so HEIF support is loaded at runtime
  (see Decoding).
- Test media: `/media/dreamingmadness/Data/Media` (about 13–14k files, mostly
  iPhone HEIC/MOV with `IMG_####` and `IMG_E####` pairs, plus JPEGs with
  misnamed `.HEIC` extensions, and phone copies of the same files).

## Build and test

```bash
cd /media/dreamingmadness/Data/Workspace/Cosmic/cosmic-gallery
timeout 590 ~/.cargo/bin/cargo build --offline > ~/.hermes/cache/scratch/build.log 2>&1; echo BUILD=$?
timeout 590 ~/.cargo/bin/cargo test --offline --bin cosmic-gallery > ~/.hermes/cache/scratch/test.log 2>&1; echo TEST=$?
```

- Last full run: build/tests clean with 0 warnings; **105 tests pass, 3 ignored**.
  Ignored tests: `map::network_tests::downloads_a_real_tile` (needs the
  internet), and the two `labeling::tests::smoke_*` engine install/label
  smokes (need engines installed and a scratch data dir). Run ignored tests
  with `-- --ignored`.
- `src/app/tests.rs` is the headless harness around `App`: it constructs the
  real app from a `Config` via `App::from_config`, generates a scrolling
  test library, dispatches real `Message`s through `App::update`, and
  simulates the delayed scroll sync / fresh scrollable zero report. Its
  scratch `XDG_CONFIG_HOME` lives under the system temp dir, so tests do not
  touch `~/.config/cosmic-gallery` or `~/.cosmic-gallery`. Use it for
  regression tests of app state rather than changing the UI blind.
- Formatting is checked with `~/.cargo/bin/cargo fmt -- --check`; `src/app/`
  and `src/labeling/` are now folders with feature modules (see Architecture).
- A full libcosmic build is slow. Long builds may be promoted to a background
  job; poll it rather than re-running.
- `cargo test` does **not** rebuild `target/debug/cosmic-gallery`. Run
  `cargo build` before judging the running app.

## Release and packaging

- `scripts/package.sh` builds the release (thin LTO, stripped) and writes
  `dist/cosmic-gallery-<version>.zip` with a `.sha256` file beside it. By
  default the zip bundles: the binary, icon, desktop entry template,
  `install.sh`, `README.md`, `LICENSE`, static `bin/ffmpeg` + `bin/ffprobe`,
  `lib/libheif.so.1`, libheif codec plugins and the non-glibc shared
  dependencies of all of them.
- FFmpeg is reproducible: the script downloads the pinned BtbN autobuild
  `n9.0.1-11-ge47273f4d9` archive into `.cache/ffmpeg/<version>/`, verifies
  the archive SHA-256 and both binary SHA-256s, and fails the build on a
  mismatch (requires `curl`, `tar`, `xz`). `FFMPEG_DIR=<dir>` overrides it
  with an explicit static `ffmpeg`/`ffprobe` pair. `LIBHEIF_DIR=<dir>`
  overrides system libheif. `BUNDLE_TOOLS=0` packages without bundled tools
  and uses the host's ffmpeg/libheif. The full release packaging path was
  run end-to-end and verified against a throwaway home; the bundled FFmpeg
  is GPLv3 static (source-offer obligations are documented in
  `packaging/README.md`).
- `packaging/install.sh` (shipped in the zip) installs for the current user:
  app in `~/.local/share/cosmic-gallery`, launcher in `~/.local/bin`, desktop
  entry, icon. Tested against a throwaway home folder, not in the real one.
- `resources/install.sh` is the **development** installer. It points the
  desktop entry at `target/`. Do not ship it.
- The `target/` folder (about 1.6 GB) is Cargo's build cache. Never distribute
  it. The release binary is about 32 MB stripped.

## libcosmic pin

- Rev `c1897c01aa8a25776ceadeddcb161bb59ccffd79`. Checkout:
  `~/.cargo/git/checkouts/libcosmic-41009aea1d72760b/c1897c0/`.
- `default-features = false` with features `["winit", "tokio", "rfd",
  "wayland", "wgpu"]`.
  - `a11y` stays off: it crashes the file chooser.
  - **`wayland` is required.** Without it libcosmic compiles out its Wayland
    popup path, and popup menus fall back to an in-window overlay that the
    scroll view clips.
  - `wgpu` selects the GPU renderer. **Not yet verified on the user's machine.**
- Never `cargo add --git`. Write the rev into Cargo.toml and keep the lockfile.

## Cargo.toml facts

- Versions come from `Cargo.lock`. When adding a crate that libcosmic already
  uses, pin the same version (e.g. `ashpd = "0.11.1"`).
- `image` 0.25 with `default-features = false` and a fixed codec list. No AVIF:
  its decoder needs `nasm`, which is not installed. AVIF files are scanned but
  show no thumbnail.
- `kamadak-exif` (EXIF dates and GPS), `libloading` (runtime libheif), `libc`
  (`localtime_r`, `getuid`), `sha2` 0.11.0 (PIN digests), `trash` 5 (Move to
  Trash), `ashpd` 0.11.1 (XDG desktop portal), `reqwest` 0.12 with blocking
  and rustls (map tiles), `tokio` (`rt`, `sync`, `time`), `serde`,
  `serde_json`, `walkdir`, `exr`, `url`.
- `[profile.release]`: `lto = "thin"`, `strip = true`.
- `[profile.dev.package."*"]` and `[profile.dev.package.cosmic-gallery]` both
  use `opt-level = 3`. Without this, iced text layout and image resizing lag
  badly in dev builds.

## Architecture (source files)

`App` is a coordinator over cohesive substates (`src/app/state.rs`);
`DialogState` makes modal exclusivity explicit, and `SettingsDraft` collects
all Settings edits until Save. Feature behavior lives in `src/app/*_ops.rs`
and `src/app/update.rs`. New feature state should go into the matching
substate rather than adding flat fields to `App`.

| File | Role |
|---|---|
| `main.rs` | Module list; `run::<App>` with a 1200×800 window and icon-theme fallback. |
| `paths.rs` | Central XDG/app path resolution (`config_file`, `cache_dir`, `data_dir`, `COSMIC_GALLERY_DATA_DIR`). |
| `icons.rs` | Icon-theme fallback (Cosmic → installed XDG theme) for non-COSMIC distros. |
| `app/mod.rs` | `App` coordinator struct, `Application` impl (header/dialog/view), constants, constructor, portal helpers, `run_load`, input tracking. |
| `app/state.rs` | Substates: `LibraryState`, `GalleryState`, `SelectionState`, `SearchState`, `LabelingState`, `MapViewState`, `SettingsState`/`SettingsDraft`, `DialogState`. |
| `app/update.rs` | Central `Message` dispatcher (still the next split candidate). |
| `app/library_ops.rs` | Scan/refresh/duplicates/favourites/censor operations and thumbnail counts. |
| `app/gallery_ops.rs` | Tabs, scroll restoration, zoom/gap/relayout, load scheduling and job spawning. |
| `app/search_ops.rs` | Search label indexing, filtering, sidebar toggle, labeling worker start/pause/resume/stop. |
| `app/selection_ops.rs` | Selection mode, photo opening/copy, tile menu popup, app picker actions. |
| `app/pin_ops.rs` | PIN dialog flow, unlock actions, app list loading/launching. |
| `app/map_ops.rs` | Map tab data loading. |
| `app/tests.rs` | **Test-only** headless harness around `App` plus scroll/dialog/settings regression tests. |
| `message.rs` | The single `Message` enum (grouping into feature enums is a planned refactor). |
| `config.rs` | `Config` (JSON), `SortOrder`, `StartPosition`, `ThemePref`, `PinRecord`, `SearchEngine`, `LabelRunState`, `VideoLabelMode`. |
| `media.rs` | Extension lists, `MediaItem`, recursive `scan_library(roots, excluded, progress)`, `is_excluded`, `sort_items`. |
| `metadata.rs` | Capture-date lookup (video ffprobe, EXIF, XMP, EXR, PNG text, filesystem fallback). |
| `geo.rs` | Location lookup and `geo.tsv` cache: EXIF GPS, XMP, ISO 6709 via ffprobe. |
| `calendar.rs` | Civil-date math, month keys and labels, local wall-clock conversion. |
| `layout.rs` | Virtual layout: month headers, rows of tiles, spacers, visible-range queries, column count. |
| `decode.rs` | Pixel decoding: full source, square crop, 50 px previews, GPU enlargement, video frames, HEIF routing. |
| `thumbs.rs` | Thumbnail helpers. |
| `cache.rs` | Cache paths and atomic writes: thumbnails, `.fail` markers, date index. |
| `heif.rs` | Runtime `dlopen` of libheif for HEIF/HEIC pixels. |
| `clip.rs` | Export and conversion (JPEG, MP4), clipboard payloads, Move to Trash, Trash restore. |
| `duplicates.rs` | iPhone `IMG_####`/`IMG_E####` pairs; phone copy groups (name, size, bytes) and keep rules. |
| `pin.rs` | PIN rules (digits, 4–12), salted SHA-256 digest, dialog state. |
| `map.rs` | Map model: Web Mercator projection, `choose_view`, tile fetch and cache, world-space clustering. |
| `labeling/mod.rs` | Search-engine facade: re-exports install/store/control/runner helpers. |
| `labeling/locations.rs` | Engine/model/log/label paths under `~/.cosmic-gallery` (via `paths.rs`). |
| `labeling/install.rs` | Engine installers (WD ViT Tagger ONNX/Python wheels, llama.cpp + Gemma 4 E4B GGUF), downloads and tar/wheel extraction. |
| `labeling/store.rs` | Append-only `labels.jsonl`: read entries, append records, update times, clear one engine. |
| `labeling/control.rs` | Install/label progress controls, run-state codes, `VideoPolicy` signatures. |
| `labeling/runner.rs` | Labeling worker orchestration, WD Python process, Gemma llama.cpp server, tag combination. |
| `labeling/tags.rs` | Tag parsing and normalization. |
| `wdtagger.py` | Bundled Python worker script for the WD ONNX tagger. |
| `apps.rs` | Photo apps from the desktop entries, `Exec=` parsing, launching a photo with an app. |
| `tools.rs` | Finds external programs and libraries: `bin/` and `lib/` beside the binary, else `PATH`. |
| `profile.rs` | **TEMPORARY** main-thread timing (`GALLERY_PROFILE=1`); call sites in `app/update.rs` and `app/mod.rs`. Remove. |
| `ui/iced.rs` | UI-toolkit adapter: keyed hosts (`id_container`), always-present vertical/horizontal placeholder slots, shared IDs. Encapsulates iced tree-identity rules for a future cross-platform frontend. |
| `ui/mod.rs` | Top-level view: header start/end, tabs, scanning and empty states, notices, label progress banner, search sidebar slot, stable gallery host. |
| `ui/gallery.rs` | The virtual grid: rows, tiles, placeholders, click and right-click wiring, Alt+hover tag tooltip. |
| `ui/search.rs` | Left search sidebar: search field, label match/labeled counts, filtered results empty state. |
| `ui/menu.rs` | Header three-dot menu: Settings, Sort, Startup position. |
| `ui/context.rs` | Tile context menu (gallery-owned popup) and the delete confirmation. |
| `ui/settings.rs` | Settings dialog: folders, excluded folders, theme, photo app, gap, duplicates, PIN, cache, Search subpanel. |
| `ui/timestamp.rs` | "Change timestamp to" dialog: calendar requiring an explicit day, time field, selected-date readout. |
| `ui/duplicates.rs` | Modals for iPhone duplicates and for phone copies. |
| `ui/pin.rs` | PIN dialog (set, change, unlock). |
| `ui/photo_app.rs` | "Open photos with" picker. |
| `ui/map.rs` | Map canvas: tiles, clusters, photo thumbnails, zoom, drag, click. |

## Tabs and header

- Four tabs: **Recents** (default), **Favourites** (only stars, no PIN),
  **Censored/Private** (PIN-gated), **Map**.
- Tile context menu has **Add to Favourites** / **Remove from Favourites**
  (`Message::ToggleFavourite`), persisted in `Config::favourites`.
  In Recents a favourited tile shows a small white heart badge top-right;
  the heart is not drawn in the Favourites tab (`App::shows_favourite_heart`).
- Header start has a **magnifier** button that toggles the left search sidebar.
  It is hidden unless a search engine is selected and installed.
- Header three-dot menu: **Settings**, **Sort** (Ascending, Descending;
  checkable), **Startup position** (Oldest, Recent; checkable).
- Startup position maps to the top of the list through `StartPosition::at_top`,
  so it depends on the sort order.
- Config defaults: sort **Ascending**, startup **Recent**, theme Match desktop,
  gap 1 px.

## Library, layout and zoom

- Scan results go to `App::library.all` (every file). `App::library.items` is
  the visible list, derived by `refresh_items()`: it applies the duplicate
  filter, the censored filter, the search filter and the sort, while preserving
  the exact scroll offset (clamped to the new bottom). Tile indices refer to
  `library.items`.
- Items are grouped by month (`January 2026`). A row never spans two months.
- `Layout` is a flat list of `Entry::Header` / `Entry::Row`, with each entry's
  top y. Only the entries near the scroll position become widgets. Spacers
  above and below keep the scrollbar at the full library length.
- Tile size is `App::gallery.tile`, from `TILE = 200` and zoom. Ctrl+wheel steps
  the size by 1.1×, within 120–480. The top visible item stays at the top.
- **Gap** between tiles is `App::gallery.gap`, from `Config::gap` (default
  1 px, slider 0–32). Column count is `columns_for(width, tile, gap)`. The
  grid is centred as a block of whole columns.
- Settings changes apply on **Save** and are discarded on **Cancel**. Settings
  edits live in `App::settings.draft` (`SettingsDraft`), copied from `Config`
  on open; `SettingsDraft::from_config` is the single loader.

## Loading pipeline

- Two windows are maintained. The **viewport** (visible rows) holds full
  tiles. The **window** (one viewport above and two below) holds 50 px
  previews. Anything that leaves a window is dropped from memory, and its
  pending load is cancelled.
- Load kinds (`LoadKind`): `TinyCached` (visible, read the preview from disk),
  `TinyDecode` (off-screen preview, decoded if not cached), `Full` (visible,
  full square tile plus its preview).
- `run_load` (`src/app/mod.rs`) is the single entry point:
  - Cached previews are read first, in `spawn_blocking`, with **no permit and
    no waiting**. A 50 px PNG read takes about 2 ms.
  - Only source decodes take a permit from `gate()` (`GATE_PERMITS = 4`).
    Visible decodes are counted in `visible_pending`, and off-screen decodes
    wait until that count is zero.
  - Each decode has `JOB_TIMEOUT = 20 s`. A stuck decode gives up its permit
    and the tile shows its extension.
- Each load has a `job` id stored in `inflight`. A late result from a
  cancelled load is ignored, so it cannot clear the live entry or mark the
  tile failed.
- Full source decodes take 120–725 ms (HEIC about 310 ms, video frame about
  725 ms). That is why previews must never wait behind them.
- The "needs caching" count is refreshed every 2 s while stale, then stops.
- Caches live under `$XDG_CACHE_HOME/cosmic-gallery` (default `~/.cache`):
  - `thumbs/<xx>/<key>.png`: 50×50 previews, keyed by path, mtime and size.
  - `thumbs/<xx>/<key>.fail`: marks a file that could not be decoded. Such
    files are excluded from the "needs caching" count. Deleting the marker
    makes the file retry.
  - `dates.tsv`: capture-date index.
  - `geo.tsv`: location index.
  - `exports/<key>/<name>`: copies made from the context menu, under their
    real names.
  - `clips/<hash>.mp4`: converted videos.
  - `osm/`: map tiles.

## Decoding

- Square crop to `min(width, height)`, centred. EXIF orientation is applied
  for JPEG and TIFF.
- `FULL_MAX_SIDE = 400`. Tiles are 200 logical px, so 400 is 2× for HiDPI.
- `GPU_MIN_SIDE = 256`. iced's atlas misplaces tiles whose shorter side is
  under about 64 px. Smaller images are enlarged in memory before upload. The
  disk cache keeps the original size.
- HEIF family is routed by **file contents** (`ftyp` brand), not extension.
  368 phone files are JPEGs named `.HEIC`; they decode as JPEG.
- HEIF pixels come from the system libheif (1.17.6 at runtime) through
  `dlopen`. The binding uses `heif_image_get_plane_readonly`, because the
  `_readonly2` symbol is missing in 1.17.6. `tools::library` looks for a bundled
  copy in `lib/` first.
- Videos: one frame via ffmpeg, to a PNG pipe.
- A decode that fails is marked with a `.fail` file. A decode that hits the
  20 s timeout is also marked, so it does not retry. Known trade-off.

## Dates and location

- `metadata::capture_wall` order: video `creation_time` (ignoring values
  before 1971), EXIF `DateTimeOriginal` / `DateTimeDigitized` / `DateTime`,
  then XMP, EXR `capDate`, PNG `Creation Time`, then filesystem birth or mtime.
- Location (`geo.rs`): EXIF GPS (JPEG, TIFF, PNG `eXIf`, WebP, HEIC, AVIF), XMP
  `exif:GPSLatitude`/`GPSLongitude`, and ISO 6709 tags via ffprobe for MOV, MP4,
  3GP, MKV and WebM. Null island (0, 0) and out-of-range values are rejected.
- Library counts from the last probe: HEIC 2898 of 2927 have a location, MOV
  692 of 755, JPG 291 of 4361. MP4 and PNG files carry no location tags in this
  library.
- **Timestamp editing** (`ui/timestamp.rs`, `stamp.rs`): the calendar moves
  months with `prev_month`/`next_month`, which clears `day_selected` and
  disables Apply; a day must be clicked in the visible month before the date
  can be applied. This prevents accidentally applying the old selected day
  (for example writing 2024-11-01 when the user only browsed August 2003).
  The dialog shows a `Selected date:` readout or "Pick a day above to enable
  Apply." After stamping, `labeling::update_label_times()` refreshes label
  records' mtime/size so tags/search survive the file rewrite.

## Search and labeling (`labeling/`, `ui/search.rs`, `ui/settings.rs`)

- **Search engine setting** (`Config::search_engine`): `None` (default),
  `WaifuDiffusion` (WD ViT Tagger v3 ONNX), `Gemma4B` (Gemma 4 E4B via
  llama.cpp). With `None`, nothing is installed/run, `~/.cosmic-gallery` is
  not created, and the header magnifier + sidebar stay hidden.
- **Runtimes/models live under** `~/.cosmic-gallery/apps/` (`wdtagger` Python
  worker, `llama.cpp` CUDA runtime) and `~/.cosmic-gallery/models/`
  (`wdtagger` ONNX + `selected_tags.csv`, `gemma4b` `IQ2_M` quant +
  `mmproj-F16`). `COSMIC_GALLERY_DATA_DIR` overrides the root for tests.
- **Settings → Search** subpanel: engine dropdown, **Download and install
  engine**, **Label the media**, **Pause**, **Stop/Resume** (stopped does not
  auto-resume; paused resumes after restart), video policy controls (first
  frame vs sampled frames, interval 1–60 s, max 1–32), **Clear labels**, and
  **Relabel everything**.
- **Progress bar** appears at the top of the app only while labeling is
  active/paused; shows done/total/percentage plus the current file path.
  `Config::label_state` persists the job state across restarts.
- Labels are stored append-only in `~/.cosmic-gallery/labels.jsonl`, one
  JSON record per file: `path`, `mtime`, `size`, `engine`, `tags`,
  `video_policy` (`"first"` or `"sample:{secs}:{frames}"`). Multiple engines
  can coexist; clearing/relabeling one engine preserves the others.
- **Timestamp edits preserve labels:** `labeling::update_label_times()` updates
  stored records' `mtime`/`size` after a timestamp rewrite, so tags and search
  remain valid without relabeling. `reset_search_label_cache()` only clears
  the in-memory index; it never deletes label records.
- Search sidebar (left panel, not an overlay) is only available when the
  selected engine is installed. Query terms are ANDed case-insensitively over
  tags; reading `labels.jsonl` is incremental so live labeling updates search.
- **Alt+hover** on a tile shows a tooltip with all tags for that file.

## Scroll preservation and harness (`src/app/tests.rs`)

- **Rule:** any operation that is not the user scrolling must preserve the
  scroll position exactly — censoring/uncensoring in Recents, timestamp edits,
  sort changes, duplicate visibility toggles, delete/undo, tab switches,
  search-query changes, sidebar toggle, zoom/gap changes, rescan/startup.
- `refresh_items()` keeps the exact `gallery.scroll_y` (not the old top-item path,
  which caused jumps when a timestamped item moved months) and clamps only to
  the new content bottom.
- `restore_scroll()` sets `gallery.scroll_y` + `gallery.scroll_restore` target and returns an
  immediate `scroll_to` task plus a 30 ms delayed `Message::ScrollSync`, so a
  freshly recreated scrollable gets the offset after the new frame exists.
  `Message::Scrolled` ignores a spurious `y = 0` while a non-zero
  `scroll_restore` target is pending.
- The iced tree-identity rules are encapsulated in `src/ui/iced.rs`:
  `iced::keyed_host(_, ...)` wraps `widget::id_container` with the shared
  `gallery-host` / `main-content` IDs, and `iced::vertical_slot` /
  `iced::horizontal_slot` keep an always-present 0.001 px placeholder when
  hidden. `ui/mod.rs` builds the tree from those helpers: notices are
  collapsed into one slot above the gallery (so the gallery's child index
  never shifts), the sidebar has an always-present slot, and the label
  progress bar has a vertical slot when hidden. **Why 0.001:**
  `Length::Fixed(0.0)` is treated as "void" by iced and dropped by
  `Column::push`/`Row::push`, removing the slot and recreating the scrollable
  (offset resets to 0). Plain `container(...).id(...)` does not key state
  either; it must be `id_container`.
- Censor/Uncensor in Recents no longer rebuilds the grid at all; only
  `blurred`/full tile loads change. Private-tab changes rebuild with offset
  preserved.
- Per-tab offsets live in `App::gallery.saved_scroll`; a tab's first visit opens at
  the top, returning tabs restore their saved offset.
- Harness tests cover all of the above through `App::update` with a generated
  200-item library and a scratch `XDG_CONFIG_HOME`. There is also a widget-tree
  regression test (`view_tree_keys_the_gallery_host_across_a_notice_appearing_above_it`)
  that diffs two `ui::view` trees and checks the keyed gallery node is the same
  allocation after a notice appears. They test state/tree identity/task
  sequencing, not pixels; live UI verification still requires the user's run.

## Map tab (`map.rs`, `ui/map.rs`)

- Tiles come from `https://tile.openstreetmap.org` with the user agent
  `COSMIC-Gallery/0.1 (local desktop photo viewer)`. Fetch uses one shared
  `reqwest` blocking client, 20 s timeout. Tiles are cached in `osm/`.
- Attribution "Map data © OpenStreetMap contributors" is drawn on the canvas.
- `MAX_ZOOM = 22` is the view's limit. `TILE_MAX_ZOOM = 19` is the deepest
  OpenStreetMap level. Deeper views fetch level 19 and scale it up
  (`map::tile_level`).
- **Clustering** (`map::clusters`) runs in world space at the current zoom, in
  40 px cells. Panning never regroups photos. A cluster is drawn at its first
  member's own position, so it does not drift as members change.
- Clicking a single photo opens it. Clicking a cluster zooms in one level. At
  `MAX_ZOOM`, clicking a cluster opens its first photo, because photos taken at
  the same spot never separate.
- Wheel zooms anchored on the cursor. Drag pans, and a photo stays under the
  cursor. Both are covered by tests that send simulated events to the canvas
  (`ui/map.rs`, `interaction_tests`).
- Photos are drawn as their 50 px previews with a white frame. Photos without a
  cached preview are orange dots.
- Censored photos are **never** shown on the map.

## Censoring and PIN (`pin.rs`, `ui/pin.rs`)

- A censored file is listed in `Config::censored`. It shows as a heavily blurred
  preview (`App::blurred`), and it is hidden from the map.
- Censor and Uncensor are in the tile context menu. They switch: only one shows.
- Opening, copying or uncensoring a censored file needs the PIN. The PIN dialog
  has `Unlock::{Open, Copy, Uncensor}`.
- The Censored tab asks for the PIN each time it opens. The tab switches only
  after the PIN is accepted.
- PIN: digits only, 4–12 long. The config stores only a salted SHA-256 digest
  (`PinRecord`). The salt comes from `/dev/urandom`, with a time-based fallback.
  The PIN itself is never stored.
- Settings has a PIN row: "Set PIN…" when none is set, "Change PIN…" otherwise.
  Change asks for the current PIN first.

## Photo opening (`apps.rs`, `tools.rs`)

- Photos open with the app saved in `Config::photo_app` (a desktop file id).
- With no saved app, the first photo shows the "Open photos with" picker
  (`ui/photo_app.rs`). The choice is saved. The photo waits in the open
  `DialogState::AppPicker` dialog until the picker is answered.
- With a saved app that is no longer installed, the picker appears again.
- Settings has an "Open photos with" dropdown. It is a draft, applied on Save.
- If no photo app is installed at all, the photo opens through the desktop
  portal (`ashpd` `OpenFileRequest::send_file`, with no `ask` option set).
- Photo apps come from the desktop entries (`XDG_DATA_HOME`, `XDG_DATA_DIRS`,
  including flatpak exports). An entry qualifies if it is an Application, is not
  hidden, and declares an image MIME type. Entries whose program is
  `/usr/bin/false` (snapd placeholders) are skipped.
- `Exec=` is parsed without a shell: double and single quotes, escapes, and
  field codes `%f %F %u %U`. The `@@u … @@` markers used by Chromium are
  dropped. A file path is appended when the entry has no field code.
- Videos: if `mpv` is available, it runs with `--hwdec=no`. The NVDEC path
  corrupted some HEVC frames (colour streaks that flicker). Without mpv, videos
  go through the same picker or portal path.
- **Not yet verified in the window:** the picker, the Settings dropdown, and a
  photo opening through a saved app.

## Tools and bundling (`tools.rs`)

- `tools::program(name)`: `bin/<name>` beside the binary if present, else the
  bare name (`PATH`). Used for `ffmpeg`, `ffprobe`, `mpv`.
- `tools::available(name)`: true when bundled or found on `PATH`.
- `tools::library(name)`: `lib/<name>` beside the binary if present, else the
  bare name. Used for `libheif.so.1`.
- The app no longer calls `gio`, `curl`, `xdg-open` or any `/usr/bin` path.
  Trash uses the `trash` crate; tiles use `reqwest`; photos use the portal.
- Required at runtime: `ffmpeg` and `ffprobe` (video dates, thumbnails, copy as
  MP4, locations), `libheif.so.1` (HEIC), and the desktop portal
  (`xdg-desktop-portal`, which COSMIC provides). `mpv` is optional.

## Menus, dialogs and input

- **Tile context menu** (`ui/context.rs`): the gallery draws its own popup.
  Size is fixed at 220×108 px (`MENU_W`, `MENU_H`), items 212×32 px. Items:
  Copy as file, Copy for chat, Censor or Uncensor (whichever applies), Delete….
  - It opens on right-button **release** (a press would be swallowed by the
    dismiss handler). The anchor is the window cursor position, from the static
    `CURSOR`, written by a raw-event subscription.
  - Why not libcosmic's `ContextMenu`: it anchors the popup on the child cursor,
    which iced shifts by the scroll offset. After scrolling, the popup lands at
    the bottom of the screen.
  - It closes after a choice, on a press outside, on Esc, or when the
    compositor closes it. A tile press while the menu is open only closes it.
- **Keyed children:** iced matches a child's state by index unless it has a
  custom `Id`. Plain `container(...).id(...)` is **transparent to the widget
  tree** (its `Widget::id` returns the content's id), so it does **not** key
  state. Use `ui::iced::keyed_host` (which wraps `widget::id_container`) for
  `gallery-host` and `main-content`; `keyed::Column` panics when rows shift in
  this revision. **Gallery rows must stay a plain transparent
  `container(child).width(Fill)`** — wrapping rows in `id_container` crashed
  entering select mode (tile/tooltip tree interaction).
- **Zero-size slots are dropped:** iced's `Column::push`/`Row::push` skip a
  child whose `size_hint().is_void()`; `Length::Fixed(0.0)` counts as void. To
  keep a fixed slot in the tree use `ui::iced::vertical_slot` /
  `ui::iced::horizontal_slot` (0.001 px placeholder), otherwise the sibling
  index shifts and stateful widgets lose their state.
- **Delete key** acts on the tile under the pointer (`hovered`). It opens the
  same confirmation as the menu's Delete. **Enter** confirms a pending delete.
- **Undo (Ctrl+Z)** restores the last deletions. The stack holds up to
  `UNDO_LIMIT = 20` entries and is cleared on each launch.
- **Dialogs** use `Application::dialog()`, backed by the `DialogState` enum
  and `App::settings.open`/`SettingsDraft`. Checked in this order: PIN, iPhone
  duplicates, phone copies, photo-app picker, timestamp, Settings, single
  delete confirmation, selection delete confirmation. Only one `DialogState`
  modal shows at a time; opening one replaces the previous one and closing a
  different dialog kind leaves the active one intact. The duplicates modals
  open from Settings and replace it; Cancel returns to Settings.
- **Keyboard and wheel:** `track_input` handles Esc, Delete, Enter, Ctrl
  (`ModifiersChanged` into `CTRL_HELD`), Alt (`AltChanged` for the tile tag
  tooltip), Ctrl+wheel zoom, and button presses.
- **Alt+hover tag tooltip:** holding Alt shows a tooltip (`tooltip::Position::
  FollowCursor`) with the file's labels on the hovered tile; the tooltip
  wrapper stays in the widget tree so hover state is not lost.
- **Timestamp dialog:** uses libcosmic's calendar widget; month navigation
  clears the day selection and disables Apply until a day is clicked. Time is
  parsed as HH:MM; the selected date is shown above the time field.
- **Toasts** report copy, delete and open results.

## Trash and undo

- Delete uses the `trash` crate (freedesktop Trash). Batch deletes run one file
  at a time; a file that vanished counts as deleted.
- Undo restores with `clip::restore_from_trash(original)`. It reads the
  freedesktop metadata directly (`trash_roots()`, `percent_decode`) and matches
  on the original path only. It **refuses** when more than one Trash entry
  matches the path, rather than guessing.
- Why not `gio trash --restore`: `gio` escapes non-ASCII paths and recreated a
  Cyrillic folder under a literal `\xd0\xa1…` name in a test. Cosmic Files
  failed to restore the same entry.
- The Trash of a mounted volume is found under `/media/<user>/<mount>/.Trash-<uid>`
  and `/run/media/…`.

## Copy and clipboard (`clip.rs`)

- **Copy as file** (JPEG for images at quality 92, transparency flattened onto
  white; H.264 MP4 with AAC audio for videos, via ffmpeg): writes the file into
  `exports/<key>/<real name>`, then puts its path on the clipboard as
  `text/uri-list` and `x-special/gnome-copied-files`.
- **Copy for chat:** a full-resolution PNG for images. For videos, the MP4's
  file path.
- The clipboard is served by the gallery process. Closing the gallery before
  pasting clears it. The export file stays on disk.
- **Unverified:** pasting into a browser, Discord or Fluxer. Video in chat may
  not work at all.

## Duplicates (`duplicates.rs`)

Two separate features. Do not merge them.

- **iPhone pairs.** An original `IMG_####` and a cropped `IMG_E####` with the
  same number, extension and folder. Files without a partner are never touched.
  - **Hide** (Settings checkbox, `hide_iphone_dupes`) removes the cropped member
    from `items`.
  - **Remove duplicates…** (Settings button) offers **Prioritize full
    resolution**, **Prioritize cropped**, and **Cancel**. Only complete pairs
    are touched.
  - Notice above the grid: "Found N iPhone aspect ratio duplicates…".
- **Phone copies.** The same file in more than one folder (e.g. `IMG_1640.PNG`
  in `101APPLE/` and `101APPLE2/`). Groups are found by name and size, then
  confirmed by comparing bytes in chunks, on a background thread after each scan
  and after each removal.
  - Keep rule: the copy in the **larger** or **smaller** folder (by media
    count). The user has not confirmed the rule (open question).
  - **Hide duplicate copies** (Settings checkbox, `hide_duplicate_copies`) keeps
    the larger-folder copy. **Remove copies…** opens the modal.
  - Notice: "Found N duplicate copies…".
  - Open question: whether the `Downloads/01-MacTahoe` icon PNGs should be
    excluded from the search.

## Config

- File: `$XDG_CONFIG_HOME/cosmic-gallery/config.json` (falls back to `~/.config`); resolved by `src/paths.rs::config_file()` alongside cache/data dirs.
- Fields: `media_locations`, `excluded_locations`, `sort` (default Ascending),
  `startup` (default Recent), `theme` (MatchDesktop, Dark, Light; default Match
  desktop), `gap` (default 1), `hide_iphone_dupes`, `hide_duplicate_copies`,
  `censored` (paths), `favourites` (paths), `pin` (digest record, or none),
  `photo_app` (desktop id, or none), `search_engine` (default None),
  `label_state` (Idle/Running/Paused/
  Stopped), `video_label_mode` (FirstFrame/SampleFrames, default FirstFrame),
  `video_sample_secs` (default 5), `video_max_frames` (default 8).
- The struct has `#[serde(default)]`, so older configs load. An older single
  `media_location` field still migrates.
- Settings: changes apply on Save. Theme changes call `set_theme`.

## Open items

- **Not verified in the window** (built and unit-tested only): the map (zoom,
  drag, clusters, clicks), the tabs, PIN set/change/unlock, censoring, Enter to
  confirm delete, Ctrl+Z undo, the photo-app picker and dropdown, opening a
  photo through the portal, the Settings scroll, the scroll preservation
  changes (state covered by `src/app/tests.rs`, not yet observed live), the search
  sidebar/engines end to end, the Alt+hover tag tooltip, and the taskbar name
  ("COSMIC Gallery"). The taskbar may need `cosmic-panel` restarted, which
  hides the panel briefly.
- **GPU renderer (`wgpu`)** enabled but unverified on the user's machine. Check
  that tile alignment still matches the CPU renderer.
- **Refactor follow-ups:** `src/app/update.rs` (about 1,296 lines / ~140 message
  arms) and `src/message.rs` (one ~285-line enum) are the next split: group
  messages and route to feature handlers; also planned are the favourites/
  censored membership index, labeling job-state extraction, settings UI split,
  platform/portal module, and removing `ui/settings.rs`'s single large view.
- **Temporary code to remove:** `src/profile.rs` and its two `profile::scope`
  calls in `src/app/update.rs` and `src/app/mod.rs` (`view`).
- **Two install scripts** exist: `resources/install.sh` (development, points at
  `target/`) and `packaging/install.sh` (shipped). Consider removing the
  development one.
- **Cosmetic:** the `expect` messages in `clip.rs` tests still say "gio trash"
  and "gio restore". The code no longer uses `gio`.
- **AV1 screen recording** (`~/Videos/screenrecording-2026-09-27_14-49-23.mp4`)
  fails in the app's decode after about 3 s, though ffmpeg extracts a frame. It
  is marked undecodable. Cause unknown.
- **Undecodable MOV files:** `Phone cup/101APPLE/IMG_1317.MOV` has no `moov`
  atom, and `Repaired/IMG_1108.MOV` is 1.2 KB. Both are marked undecodable.
- **AVIF thumbnails:** not decoded (no `nasm`). Shown without a thumbnail.
- **Thumbnail slowness:** the 50 px previews were reported as slow to load. The
  cause is not confirmed; a probe was run and its numbers were not kept.
- **Context-menu look:** the popup size and fixed item sizes were set by
  reading code. The user called an earlier version "garbage". Look is deferred.
- **Full-resolution load time:** four decode slots, so a screen of HEIC photos
  takes a few seconds to sharpen. Raising `GATE_PERMITS` is a one-line change
  with a CPU cost; not decided.
- **Scroll preservation harness:** `src/app/tests.rs` now tests censor, timestamp,
  sort, delete, search, tab-switch (+ spurious zero/sync) and startup. The
  remaining risk is pixel/layout-level verification in the live window.
- **Labeling counts / search coverage:** when a timestamp changes, labels are
  kept via `update_label_times`; newly added files still need **Label the
  media** to be picked up (the count difference is expected).
- **Clipboard paste** into browsers, Discord and Fluxer: untested.
- **mpv HEVC corruption:** the decoder output matches with `--hwdec=no` and
  `auto`; the video output differs at some timepoints. The `--hwdec=no` setting
  in `src/app/update.rs` is a workaround. Recording it as a documented decision
  needs the user's approval.
