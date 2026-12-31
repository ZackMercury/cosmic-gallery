#!/usr/bin/env bash
# Builds a release of COSMIC Gallery and packs it into dist/cosmic-gallery-<version>.zip.
#
# Everything the app needs at runtime is bundled so the zip works on other
# Wayland distros without installing a toolchain:
#   bin/ffmpeg, bin/ffprobe      static builds (glibc-only dependencies)
#   lib/libheif.so.1             the HEIC/HEIF/AVIF decoder
#   lib/libheif/plugins/*.so     its codec plugins (libde265 for HEIC, aom for AVIF)
#   lib/*.so*                    libheif's codec libraries, libstdc++/libz,
#                                libxkbcommon and libwayland-client/egl
# The app binary is linked with RPATH $ORIGIN/lib, so the dlopen'ed libheif,
# its plugins and the Wayland client libraries resolve from the package lib/.
#
# FFmpeg is reproducible: by default the pinned BtbN release below is
# downloaded into .cache/ffmpeg/<version>/ and verified against its SHA-256.
# Override the sources if needed:
#   FFMPEG_DIR=/dir/with/ffmpeg/and/ffprobe   copied to bin/ (must be a static pair)
#   LIBHEIF_DIR=/dir/with/libheif.so.1        copied to lib/ (with libheif/plugins
#                                             or plugins/ beside it, if present)
#   BUNDLE_TOOLS=0                            package without bundled tools; the
#                                             system's ffmpeg and libheif are used
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"

command -v zip >/dev/null || { echo "zip is required" >&2; exit 1; }
command -v ldd >/dev/null || { echo "ldd is required" >&2; exit 1; }

version="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
name="cosmic-gallery-$version"
stage="dist/$name"
zip_path="dist/$name.zip"

# Libraries provided by glibc/ld.so on every Linux system. These are never
# bundled: the package targets the build machine's glibc (see README).
is_glibc_lib() {
    case "$1" in
        linux-vdso.so*|ld-linux*.so*|libc.so*|libm.so*|libmvec.so*|libdl.so*|\
        libpthread.so*|librt.so*|libresolv.so*) return 0 ;;
    esac
    return 1
}

# libgcc_s ships with glibc on every distro and is also a NEEDED entry of the
# static FFmpeg builds, so leave it with the system.
is_system_lib() {
    is_glibc_lib "$1" && return 0
    case "$1" in libgcc_s.so*) return 0 ;; esac
    return 1
}

# The shared libraries a binary needs, one per line: the resolved path, or the
# bare name when it cannot be found. Resolves against the staged lib/ first.
ldd_deps() {
    LD_LIBRARY_PATH="${stage}/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}" \
        ldd "$1" 2>/dev/null | while read -r name arrow target _; do
        if [ "$arrow" = "=>" ]; then
            if [ "$target" = "not" ]; then
                echo "$name"
            else
                echo "$target"
            fi
        fi
    done
}

# True when the binary needs nothing beyond system libraries (a static build,
# or one linked only against glibc/libgcc_s).
portable_bin() {
    local dep
    while read -r dep; do
        [ -z "$dep" ] && continue
        is_system_lib "$(basename "$dep")" || return 1
    done < <(LD_LIBRARY_PATH= ldd "$1" 2>/dev/null | while read -r name arrow target _; do
        if [ "$arrow" = "=>" ]; then
            if [ "$target" = "not" ]; then echo "$name"; else echo "$target"; fi
        fi
    done)
    return 0
}

# Copies every non-system shared library needed by the given files into lib/,
# recursively so transitive dependencies are bundled too.
copy_deps() {
    local -a queue=("$@")
    local target dep name
    while [ "${#queue[@]}" -gt 0 ]; do
        target="${queue[0]}"
        queue=("${queue[@]:1}")
        [ -e "$target" ] || continue
        while read -r dep; do
            [ -z "$dep" ] && continue
            name="$(basename "$dep")"
            is_system_lib "$name" && continue
            [ -e "$stage/lib/$name" ] && continue
            if [ ! -e "$dep" ]; then
                echo "missing dependency $dep (needed by $target)" >&2
                exit 1
            fi
            cp -L "$dep" "$stage/lib/$name"
            queue+=("$stage/lib/$name")
        done < <(ldd_deps "$target")
    done
}

# Pinned FFmpeg build (BtbN autobuild, GPL, static). The archive has both
# ffmpeg and ffprobe; hashes are checked at every step so a corrupt or changed
# upstream artifact fails the build instead of silently shipping.
FFMPEG_VERSION="n9.0.1-11-ge47273f4d9"
FFMPEG_URL="https://github.com/BtbN/FFmpeg-Builds/releases/download/autobuild-2026-08-31-13-27/ffmpeg-n9.0.1-11-ge47273f4d9-linux64-gpl-9.0.tar.xz"
FFMPEG_ARCHIVE_SHA256="182c1b509720e939bb47bfb47dc29cc0c298640401128e3dce8627d10707eb5a"
FFMPEG_BIN_SHA256="771831e48242e0dfb9640a73dabbf29c6d2188bcf217f65909c9e2567696e180"
FFPROBE_BIN_SHA256="59e81a320a5da37e8f12b61035bb88479cc54d7331f2f5a6f0a9db9b798e56c0"
FFMPEG_CACHE="${FFMPEG_CACHE:-$root/.cache/ffmpeg/$FFMPEG_VERSION}"

sha256_of() {
    sha256sum "$1" | awk '{print $1}'
}

# Downloads and verifies the pinned FFmpeg archive into FFMPEG_CACHE.
fetch_pinned_ffmpeg() {
    local base="$FFMPEG_CACHE" archive tmp top
    if [ -x "$base/bin/ffmpeg" ] && [ -x "$base/bin/ffprobe" ] \
        && [ "$(sha256_of "$base/bin/ffmpeg")" = "$FFMPEG_BIN_SHA256" ] \
        && [ "$(sha256_of "$base/bin/ffprobe")" = "$FFPROBE_BIN_SHA256" ]; then
        ffmpeg_src="$base/bin/ffmpeg"
        ffprobe_src="$base/bin/ffprobe"
        return 0
    fi
    command -v curl >/dev/null || { echo "curl is required to fetch FFmpeg" >&2; return 1; }
    command -v tar >/dev/null || { echo "tar is required to unpack FFmpeg" >&2; return 1; }
    mkdir -p "$base/bin"
    archive="$root/.cache/ffmpeg/ffmpeg-$FFMPEG_VERSION.tar.xz"
    if [ ! -f "$archive" ] || [ "$(sha256_of "$archive")" != "$FFMPEG_ARCHIVE_SHA256" ]; then
        echo "Downloading pinned FFmpeg: $FFMPEG_URL"
        curl -fL --retry 3 -o "$archive.part" "$FFMPEG_URL"
        mv "$archive.part" "$archive"
        if [ "$(sha256_of "$archive")" != "$FFMPEG_ARCHIVE_SHA256" ]; then
            echo "FFmpeg archive checksum mismatch for $archive" >&2
            return 1
        fi
    fi
    tmp="$(mktemp -d)"
    tar -xJf "$archive" -C "$tmp"
    top="$(find "$tmp" -mindepth 1 -maxdepth 1 -type d | head -1)"
    if [ -z "$top" ] || [ ! -x "$top/bin/ffmpeg" ] || [ ! -x "$top/bin/ffprobe" ]; then
        echo "FFmpeg archive did not contain bin/ffmpeg and bin/ffprobe" >&2
        rm -rf "$tmp"
        return 1
    fi
    install -m755 "$top/bin/ffmpeg" "$base/bin/ffmpeg"
    install -m755 "$top/bin/ffprobe" "$base/bin/ffprobe"
    rm -rf "$tmp"
    if [ "$(sha256_of "$base/bin/ffmpeg")" != "$FFMPEG_BIN_SHA256" ] \
        || [ "$(sha256_of "$base/bin/ffprobe")" != "$FFPROBE_BIN_SHA256" ]; then
        echo "FFmpeg binary checksum mismatch after unpacking" >&2
        return 1
    fi
    ffmpeg_src="$base/bin/ffmpeg"
    ffprobe_src="$base/bin/ffprobe"
}

# Finds a static (glibc-only) ffmpeg/ffprobe pair. An explicit FFMPEG_DIR
# wins; otherwise the pinned, checksum-verified archive is used.
find_static_ffmpeg() {
    ffmpeg_src=""
    ffprobe_src=""
    if [ -n "${FFMPEG_DIR:-}" ]; then
        ffmpeg_src="$FFMPEG_DIR/ffmpeg"
        ffprobe_src="$FFMPEG_DIR/ffprobe"
    else
        fetch_pinned_ffmpeg || return 1
    fi
    if [ ! -x "$ffmpeg_src" ] || [ ! -x "$ffprobe_src" ] \
        || ! portable_bin "$ffmpeg_src" || ! portable_bin "$ffprobe_src"; then
        echo "FFmpeg pair must be executable static builds: $ffmpeg_src" >&2
        return 1
    fi
    return 0
}

# Locates a shared library currently installed on the build machine.
find_system_lib() {
    local name="$1" path
    path="$(ldconfig -p 2>/dev/null | awk -v n="$name" '
        $1 == n { for (i = 1; i <= NF; i++) if ($i == "=>") { print $(i + 1); exit } }
    ')"
    if [ -n "$path" ] && [ -e "$path" ]; then
        echo "$path"
        return 0
    fi
    for path in "/lib/x86_64-linux-gnu/$name" "/usr/lib/x86_64-linux-gnu/$name" \
                "/lib64/$name" "/usr/lib64/$name"; do
        [ -e "$path" ] && { echo "$path"; return 0; }
    done
    return 1
}

cargo build --release

rm -rf "$stage" "$zip_path" "$zip_path.sha256"
mkdir -p "$stage/icons/hicolor/scalable/apps"

install -m755 target/release/cosmic-gallery "$stage/cosmic-gallery"
install -m644 resources/icons/hicolor/scalable/apps/com.dreamingmadness.CosmicGallery.svg \
    "$stage/icons/hicolor/scalable/apps/"
install -m644 resources/com.dreamingmadness.CosmicGallery.desktop.in "$stage/"
install -m755 packaging/install.sh "$stage/"
install -m644 packaging/README.md "$stage/"
install -m644 LICENSE "$stage/"

if [ "${BUNDLE_TOOLS:-1}" != 0 ]; then
    # --- ffmpeg and ffprobe: static builds only, so child processes need
    # nothing from the host beyond glibc.
    if ! find_static_ffmpeg; then
        echo "Could not prepare the pinned static ffmpeg/ffprobe build." >&2
        echo "Provide FFMPEG_DIR=/dir/with/ffmpeg/and/ffprobe or set BUNDLE_TOOLS=0." >&2
        exit 1
    fi
    echo "Bundling ffmpeg: $ffmpeg_src"
    mkdir -p "$stage/bin"
    install -m755 "$ffmpeg_src" "$ffprobe_src" "$stage/bin/"

    # --- libheif with its codec plugins and their libraries.
    libheif_so=""
    plugins_src=""
    if [ -n "${LIBHEIF_DIR:-}" ]; then
        libheif_so="$(ls "$LIBHEIF_DIR"/libheif.so.1 2>/dev/null | head -1 || true)"
        [ -n "$libheif_so" ] || libheif_so="$(ls "$LIBHEIF_DIR"/libheif.so* 2>/dev/null | head -1 || true)"
        if [ -z "$libheif_so" ]; then
            echo "No libheif.so* in LIBHEIF_DIR=$LIBHEIF_DIR" >&2
            exit 1
        fi
        for candidate in "$LIBHEIF_DIR/libheif/plugins" "$LIBHEIF_DIR/plugins"; do
            if [ -d "$candidate" ]; then
                plugins_src="$candidate"
                break
            fi
        done
    else
        libheif_so="$(find_system_lib libheif.so.1 || true)"
        if [ -z "$libheif_so" ]; then
            echo "libheif.so.1 not found on the system." >&2
            echo "Install libheif, set LIBHEIF_DIR=/dir/with/libheif.so.1," >&2
            echo "or set BUNDLE_TOOLS=0 to package without bundled tools." >&2
            exit 1
        fi
        plugins_src="$(dirname "$libheif_so")/libheif/plugins"
        [ -d "$plugins_src" ] || plugins_src=""
    fi
    mkdir -p "$stage/lib"
    # The app loads libheif by this exact name.
    install -m644 "$libheif_so" "$stage/lib/libheif.so.1"
    if [ -n "$plugins_src" ]; then
        mkdir -p "$stage/lib/libheif/plugins"
        cp -L "$plugins_src"/*.so "$stage/lib/libheif/plugins/"
    fi

    # App binary dependencies (libxkbcommon), libheif, plugins and every
    # transitive dependency.
    copy_deps "$stage/cosmic-gallery" "$stage/lib/libheif.so.1" \
        "$stage"/lib/libheif/plugins/*.so

    # Wayland client libraries are loaded with dlopen by winit at runtime; they
    # do not appear in the app's ldd output, so copy them explicitly.
    for wayland_lib in libwayland-client.so.0 libwayland-egl.so.1; do
        wayland_path="$(find_system_lib "$wayland_lib" || true)"
        if [ -z "$wayland_path" ]; then
            echo "Warning: $wayland_lib not found on the build machine; relying on the host's Wayland libraries." >&2
        else
            install -m644 "$wayland_path" "$stage/lib/$wayland_lib"
            copy_deps "$stage/lib/$wayland_lib"
        fi
    done

    # --- Verify every non-system dependency and plugin can resolve from lib/.
    missing=0
    for target in "$stage/cosmic-gallery" "$stage/lib/libheif.so.1" \
                  "$stage"/lib/*.so* "$stage"/lib/libheif/plugins/*.so; do
        [ -e "$target" ] || continue
        while read -r dep; do
            [ -z "$dep" ] && continue
            dep_name="$(basename "$dep")"
            is_system_lib "$dep_name" && continue
            if [ ! -e "$stage/lib/$dep_name" ]; then
                echo "Bundle check failed: $dep_name (needed by $target) is not in lib/" >&2
                missing=1
            fi
        done < <(ldd_deps "$target")
    done
    [ "$missing" = 0 ] || exit 1
fi

(cd dist && zip -qr "$name.zip" "$name")
(cd dist && sha256sum "$name.zip" > "$name.zip.sha256")

echo "Wrote $zip_path ($(du -h "$zip_path" | cut -f1))"
if [ -d "$stage/lib" ]; then
    echo "Bundled libraries:"
    ls -1 "$stage/lib" | sed 's/^/  /'
fi
unzip -l "$zip_path" | sed -n '1,40p'
