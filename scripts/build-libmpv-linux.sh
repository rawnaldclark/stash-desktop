#!/usr/bin/env bash
# Builds the libmpv the Linux build of Stash carries: build-libmpv-linux.sh <folder>
# Leaves <folder>/libmpv.so.2: mpv 0.42, the release the Windows and macOS builds are tested on too. And
# <folder>/pulse/libmpv.so.2, the same one without PipeWire, for the AppImage: a library cannot be loaded where one it
# names is missing, and an AppImage leaves PipeWire's to the system. Stash takes that one where the first does not load.
#
# Why Stash carries one: a distribution's mpv may not do. 0.37 (Ubuntu 24.04) has no `pitch` property, which Tuning
# needs; up to 0.41 a seek while paused says a place before the one asked for, and going back to the first song while
# paused is lost; 0.41 (Ubuntu 26.04) drops 256 frames each time the filter list changes mid-song, which the equalizer
# does. mpv 0.42 wants a newer libplacebo than Ubuntu 24.04 has, so that one is built first and linked in: the file
# left needs nothing the system's own libmpv2 package does not bring.
#
# Needs: git meson ninja-build pkg-config python3, and the -dev packages of FFmpeg (libavcodec libavfilter libavformat
# libavutil libswresample libswscale), libass, liblua5.2, PulseAudio, ALSA and PipeWire.
set -euo pipefail
OUT=${1:?the folder to put libmpv.so.2 in}
MPV_TAG=v0.42.0
MPV_COMMIT=b0841e8c4d156b8403dc1876c4cbd9011eb583f3
PLACEBO_TAG=v7.387.0
PLACEBO_COMMIT=275f7dea27924cdd34ab2e6c20e448b6bc4fab65

WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT
# fetch <repository> <tag> <commit> <folder> [git clone arguments]: the tag, only if it still is the commit pinned.
fetch() {
  git clone -q --depth 1 -b "$2" "${@:5}" "$1" "$4"
  local got
  got=$(git -C "$4" rev-parse HEAD)
  [ "$got" = "$3" ] || { echo "$1 $2 is $got, not the commit this script pins ($3)"; exit 1; }
}
# quietly <log> <command...>: the command's output only if it fails.
quietly() {
  local log=$1
  shift
  "$@" > "$log" 2>&1 || { tail -60 "$log"; exit 1; }
}

# libplacebo, as a static library with no graphics API: mpv asks for it even to play music only.
fetch https://github.com/haasn/libplacebo "$PLACEBO_TAG" "$PLACEBO_COMMIT" "$WORK/placebo" --recursive --shallow-submodules
quietly "$WORK/placebo-setup.log" meson setup "$WORK/placebo-build" "$WORK/placebo" --prefix="$WORK/deps" --libdir=lib \
  --buildtype=release --default-library=static -Dvulkan=disabled -Dopengl=disabled -Dd3d11=disabled -Ddemos=false \
  -Dtests=false -Dlcms=disabled -Ddovi=disabled -Dlibdovi=disabled -Dxxhash=disabled -Dshaderc=disabled \
  -Dglslang=disabled -Dunwind=disabled
quietly "$WORK/placebo-build.log" ninja -C "$WORK/placebo-build" install
# What a static libplacebo needs itself (the C++ library, for one) is linked into libmpv with it.
PC="$WORK/deps/lib/pkgconfig/libplacebo.pc"
PRIVATE=$(sed -n 's/^Libs\.private: *//p' "$PC")
sed -i "s|^Libs: \(.*\)$|Libs: \1 $PRIVATE|" "$PC"

# A music player's engine: the library only, no window systems, no discs. Lua stays: the `ytdl` option Stash turns
# off only exists with it. The libplacebo inside is not shown to others: the system's FFmpeg loads its own, older one.
fetch https://github.com/mpv-player/mpv "$MPV_TAG" "$MPV_COMMIT" "$WORK/mpv"
export PKG_CONFIG_PATH="$WORK/deps/lib/pkgconfig${PKG_CONFIG_PATH:+:$PKG_CONFIG_PATH}"
# engine <folder> [meson options]: libmpv.so.2 in that folder.
engine() {
  local out=$1
  shift
  rm -rf "$WORK/mpv-build" "$WORK/out"
  quietly "$WORK/mpv-setup.log" meson setup "$WORK/mpv-build" "$WORK/mpv" --prefix="$WORK/out" --libdir=lib \
    --buildtype=release -Dlibmpv=true -Dcplayer=false -Dlua=lua5.2 -Djavascript=disabled \
    -Dx11=disabled -Dwayland=disabled -Dgl=disabled -Dvulkan=disabled -Ddrm=disabled \
    -Dlibarchive=disabled -Dcdda=disabled -Ddvdnav=disabled -Dlibbluray=disabled -Dmanpage-build=disabled \
    -Dc_link_args=-Wl,--exclude-libs,libplacebo.a "$@"
  quietly "$WORK/mpv-build.log" ninja -C "$WORK/mpv-build" install

  mkdir -p "$out"
  cp -L "$WORK/out/lib/libmpv.so.2" "$out/libmpv.so.2"
  strip --strip-unneeded "$out/libmpv.so.2"
  if readelf -d "$out/libmpv.so.2" | grep -E "NEEDED.*placebo" || ldd "$out/libmpv.so.2" | grep "not found"; then
    echo "libmpv.so.2 asks for a libplacebo itself, or for a library that is not here"
    exit 1
  fi
  if nm -D --defined-only "$out/libmpv.so.2" | grep -m 3 " pl_"; then
    echo "libmpv.so.2 shows its libplacebo to others"
    exit 1
  fi
  ls -l "$out/libmpv.so.2"
}
engine "$OUT" -Dpipewire=enabled -Dpulse=enabled
engine "$OUT/pulse" -Dpipewire=disabled -Dpulse=enabled
if readelf -d "$OUT/pulse/libmpv.so.2" | grep -i "NEEDED.*pipewire"; then
  echo "the libmpv without PipeWire asks for it"
  exit 1
fi
