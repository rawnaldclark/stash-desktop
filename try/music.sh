#!/usr/bin/env bash
# One song of 40 seconds in each format, each a tone of its own, tagged like music: music.sh <folder>
set -euo pipefail
mkdir -p "$1"; cd "$1"
one() { ffmpeg -hide_banner -loglevel error -y -f lavfi -i "sine=frequency=$2:sample_rate=$3:duration=40,volume=0.8" -ac 2 -metadata title="$1" -metadata artist="Try Artist" -metadata album="Try Album" -metadata track="$5" "${@:6}" "$4"; }
one "Flac plain" 440 44100 1.flac 1 -sample_fmt s16
one "Hires flac" 550 96000 2.flac 2 -sample_fmt s32 -bits_per_raw_sample 24
one "Mpeg layer" 660 44100 3.mp3 3 -b:a 320k
one "Apple audio" 770 44100 4.m4a 4 -c:a aac -b:a 256k
one "Opus small" 880 48000 5.opus 5 -c:a libopus -b:a 128k
one "Vorbis old" 990 44100 6.ogg 6 -c:a libvorbis -q:a 6
one "Wave raw" 1100 44100 7.wav 7
one "Lossless apple" 1210 44100 8.m4a 8 -c:a alac
echo '{"Flac plain":440,"Hires flac":550,"Mpeg layer":660,"Apple audio":770,"Opus small":880,"Vorbis old":990,"Wave raw":1100,"Lossless apple":1210}' > songs.json
ls -l
