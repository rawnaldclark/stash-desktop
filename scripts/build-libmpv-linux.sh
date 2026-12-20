#!/usr/bin/env bash
# Builds the libmpv the Linux build of Stash carries: build-libmpv-linux.sh <folder>
# Leaves <folder>/libmpv.so.2.
#
# Why Stash carries one: Tuning needs mpv's `pitch` property (0.38 and later; Ubuntu 24.04 has 0.37), and mpv 0.41
# (Ubuntu 26.04) drops 256 frames each time the filter list changes mid-song, which the equalizer does. 0.40 has the
# property, keeps the frames, and builds against Ubuntu 24.04's own FFmpeg and libplacebo, so nothing else is carried.
#
# Needs: git meson ninja-build pkg-config, and the -dev packages of FFmpeg (libavcodec libavfilter libavformat
# libavutil libswresample libswscale), libass, libplacebo, liblua5.2, PulseAudio, ALSA and PipeWire.
set -euo pipefail
OUT=${1:?the folder to put libmpv.so.2 in}
TAG=v0.40.0
COMMIT=e48ac7ce08462f5e33af6ef9deeac6fa87eef01e

WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT
git clone -q --depth 1 -b "$TAG" https://github.com/mpv-player/mpv "$WORK/mpv"
GOT=$(git -C "$WORK/mpv" rev-parse HEAD)
[ "$GOT" = "$COMMIT" ] || { echo "mpv $TAG is $GOT, not the commit this script pins ($COMMIT)"; exit 1; }

# A music player's engine: the library only, no window systems, no discs. Lua stays: the `ytdl` option Stash turns
# off only exists with it.
meson setup "$WORK/build" "$WORK/mpv" --prefix="$WORK/out" --libdir=lib --buildtype=release \
  -Dlibmpv=true -Dcplayer=false -Dlua=lua5.2 -Djavascript=disabled \
  -Dx11=disabled -Dwayland=disabled -Dgl=disabled -Dvulkan=disabled -Ddrm=disabled \
  -Dlibarchive=disabled -Dcdda=disabled -Ddvdnav=disabled -Dlibbluray=disabled -Dmanpage-build=disabled > "$WORK/setup.log" \
  || { cat "$WORK/setup.log"; exit 1; }
ninja -C "$WORK/build" install > "$WORK/build.log" || { tail -50 "$WORK/build.log"; exit 1; }

mkdir -p "$OUT"
cp -L "$WORK/out/lib/libmpv.so.2" "$OUT/libmpv.so.2"
strip --strip-unneeded "$OUT/libmpv.so.2"
ls -l "$OUT/libmpv.so.2"
