#!/usr/bin/env bash
# Builds the shipped FFmpeg (D3, packaging/ffmpeg-build.md): LGPL-2.1-or-later, shared, win64,
# cross-compiled with mingw-w64 on Ubuntu 24.04 (WSL2). One command, from the repo root in WSL:
#   bash packaging/build-ffmpeg.sh
# Output: third_party/ffmpeg-lgpl/ (bin/ffmpeg.exe, ffprobe.exe, DLLs, LICENSE.txt, PINNED.txt)
# and third_party/ffmpeg-lgpl-src/ (source archives + this script for the GitHub Release, LGPL §6).
# Both are gitignored. Needs root for apt (prints the command otherwise).
set -euo pipefail

FFMPEG_VER=8.1.3
FFMPEG_SHA=7138d28c96d9d3e3af4ee3d8cad72741f8ffb40da90c1112235dea3ecd3178a3
DAV1D_VER=1.5.5   # BSD-2-Clause, AV1 decode
DAV1D_SHA=ca96b1d0ba3f01f55de7231d775892b64994ba061aaeeaaa4f662a390b3abf9e
ZLIB_VER=1.3.1    # zlib licence, PNG
ZLIB_SHA=9a93b2b7dfdac77ceba5a558a580e74667dd6fede4585b91eefb60f03b72df23
SVTAV1_VER=4.3.0  # BSD-3-Clause-Clear + AOMedia Patent License 1.0, AV1 encode
SVTAV1_SHA=95ce8fc2381ba707e65ac8b9b2e165915bfbe9cd4d2f7b0f58d64ce31bd98f6d
OPUS_VER=1.6.1    # BSD-3-Clause, Opus encode
OPUS_SHA=6ffcb593207be92584df15b32466ed64bbec99109f007c82205f0194572411a1
PKGS="gcc libc6-dev gcc-mingw-w64-x86-64-win32 g++-mingw-w64-x86-64-win32 binutils-mingw-w64-x86-64 mingw-w64-x86-64-dev nasm meson ninja-build cmake pkg-config make xz-utils curl ca-certificates"
JOBS="${JOBS:-$(nproc)}"

repo="$(cd "$(dirname "$0")/.." && pwd)"
self="$repo/packaging/build-ffmpeg.sh"
out="${OUT:-$repo/third_party/ffmpeg-lgpl}"     # OUT/SRC_OUT: build elsewhere, then swap in
src_out="${SRC_OUT:-$repo/third_party/ffmpeg-lgpl-src}"
work="${WORK:-$HOME/editelier-ffmpeg}"   # Linux filesystem: building on /mnt/c is slow
host=x86_64-w64-mingw32
cc="$host-gcc-win32"                     # win32 thread model: no libwinpthread DLL
pfx="$work/prefix"
export SOURCE_DATE_EPOCH=1764201600 LC_ALL=C TZ=UTC

missing=$(for p in $PKGS; do dpkg -s "$p" >/dev/null 2>&1 || echo "$p"; done)
if [ -n "$missing" ]; then
  if [ "$(id -u)" = 0 ]; then
    DEBIAN_FRONTEND=noninteractive apt-get update -qq
    DEBIAN_FRONTEND=noninteractive apt-get install -y -qq --no-install-recommends $missing
  else
    echo "run: sudo apt-get install -y --no-install-recommends $missing" >&2; exit 1
  fi
fi

mkdir -p "$work/dl" "$pfx"
fetch() { # url sha
  local f="$work/dl/${1##*/}"
  [ -f "$f" ] || curl -fsSL --retry 3 -o "$f" "$1"
  echo "$2  $f" | sha256sum -c --quiet - || { rm -f "$f"; echo "SHA-256 mismatch: $1" >&2; exit 1; }
}
fetch "https://ffmpeg.org/releases/ffmpeg-$FFMPEG_VER.tar.xz" "$FFMPEG_SHA"
fetch "https://downloads.videolan.org/pub/videolan/dav1d/$DAV1D_VER/dav1d-$DAV1D_VER.tar.xz" "$DAV1D_SHA"
fetch "https://github.com/madler/zlib/releases/download/v$ZLIB_VER/zlib-$ZLIB_VER.tar.gz" "$ZLIB_SHA"
fetch "https://gitlab.com/AOMediaCodec/SVT-AV1/-/archive/v$SVTAV1_VER/SVT-AV1-v$SVTAV1_VER.tar.gz" "$SVTAV1_SHA"
fetch "https://downloads.xiph.org/releases/opus/opus-$OPUS_VER.tar.gz" "$OPUS_SHA"
rm -rf "$work/build" "$pfx" && mkdir -p "$work/build" "$pfx"
cd "$work/build"
for f in "$work"/dl/*; do tar xf "$f"; done

# zlib (static)
make -C "zlib-$ZLIB_VER" -f win32/Makefile.gcc PREFIX="$host-" CC="$cc" libz.a >/dev/null
install -Dm644 "zlib-$ZLIB_VER/libz.a" "$pfx/lib/libz.a"
install -Dm644 -t "$pfx/include" "zlib-$ZLIB_VER/zlib.h" "zlib-$ZLIB_VER/zconf.h"

# dav1d (static)
cat > cross.txt <<EOF
[binaries]
c = '$cc'
ar = '$host-ar'
strip = '$host-strip'
windres = '$host-windres'
[host_machine]
system = 'windows'
cpu_family = 'x86_64'
cpu = 'x86_64'
endian = 'little'
EOF
meson setup "dav1d-$DAV1D_VER/b" "dav1d-$DAV1D_VER" --cross-file cross.txt --prefix="$pfx" \
  --libdir=lib --buildtype=release --default-library=static -Denable_tools=false -Denable_tests=false >/dev/null
ninja -C "dav1d-$DAV1D_VER/b" install >/dev/null

# SVT-AV1 (static, encoder only; no LTO so the objects link into avcodec)
cmake -S "SVT-AV1-v$SVTAV1_VER" -B "SVT-AV1-v$SVTAV1_VER/b" -G Ninja -DCMAKE_SYSTEM_NAME=Windows \
  -DCMAKE_SYSTEM_PROCESSOR=x86_64 -DCMAKE_C_COMPILER="$cc" -DCMAKE_CXX_COMPILER="$host-g++-win32" \
  -DCMAKE_RC_COMPILER="$host-windres" -DCMAKE_ASM_NASM_COMPILER=nasm -DCMAKE_BUILD_TYPE=Release \
  -DCMAKE_INSTALL_PREFIX="$pfx" -DCMAKE_INSTALL_LIBDIR=lib -DBUILD_SHARED_LIBS=OFF -DBUILD_APPS=OFF \
  -DBUILD_TESTING=OFF -DSVT_AV1_LTO=OFF -DEXCLUDE_HASH=ON -DREPRODUCIBLE_BUILDS=ON >/dev/null
ninja -C "SVT-AV1-v$SVTAV1_VER/b" -j"$JOBS" install >/dev/null

# libopus (static)
(cd "opus-$OPUS_VER" && ./configure --host="$host" CC="$cc" --prefix="$pfx" --disable-shared \
  --enable-static --disable-doc --disable-extra-programs >/dev/null && make -j"$JOBS" install >/dev/null)

# FFmpeg: allow-list build. No gpl/version3/nonfree; no h264/hevc/aac software codecs, parsers or
# hwaccels (Media Foundation handles those, D3); no network. Keep in sync with packaging/ffmpeg-build.md.
CONFIGURE=(
  --target-os=mingw32 --arch=x86_64 --cross-prefix="$host-" --cc="$cc"
  --pkg-config=pkg-config --pkg-config-flags=--static
  --extra-cflags="-I$pfx/include" --extra-ldflags="-L$pfx/lib -static-libgcc"
  --enable-shared --disable-static --disable-debug --disable-doc
  --disable-ffplay --disable-avdevice --disable-network --disable-autodetect --disable-everything
  --enable-w32threads --enable-zlib --enable-libdav1d --enable-libsvtav1 --enable-libopus
  --enable-protocol=file,pipe
  --enable-demuxer=mov,matroska,wav,w64,ogg,flac,mp3,aac,mpegts,avi,image2,png_pipe,jpeg_pipe,rawvideo,pcm_f32le,pcm_s16le
  --enable-muxer=mov,mp4,matroska,webm,wav,ogg,opus,flac,rawvideo,pcm_f32le,pcm_s16le,null,image2,framemd5
  --enable-decoder=libdav1d,ffv1,vp8,vp9,theora,opus,vorbis,flac,mp3,mp3float,png,mjpeg,rawvideo,'pcm_*'
  --enable-encoder=ffv1,opus,libopus,libsvtav1,flac,png,rawvideo,wrapped_avframe,'pcm_*'
  --enable-parser=av1,vp8,vp9,opus,vorbis,flac,mpegaudio,png,mjpeg
  --enable-filter=aresample,aformat,anull,null,format,scale,setpts,asetpts,trim,atrim,select,aselect,fps,volume,pad,crop,transpose,hflip,vflip,atempo
)
cd "ffmpeg-$FFMPEG_VER"
PKG_CONFIG_LIBDIR="$pfx/lib/pkgconfig" ./configure --prefix="$pfx/ffmpeg" "${CONFIGURE[@]}" | tail -3
make -j"$JOBS" install >"$work/make.log" 2>&1 || { tail -30 "$work/make.log"; exit 1; }
cd ..

rm -rf "$out" "$src_out" && mkdir -p "$out/bin" "$src_out"
cp "$pfx"/ffmpeg/bin/{ffmpeg,ffprobe}.exe "$pfx"/ffmpeg/bin/*.dll "$out/bin/"
{
  cat "ffmpeg-$FFMPEG_VER/COPYING.LGPLv2.1"
  printf '\n\n----- dav1d %s (statically linked into avcodec), BSD-2-Clause -----\n\n' "$DAV1D_VER"
  cat "dav1d-$DAV1D_VER/COPYING"
  printf '\n\n----- zlib %s (statically linked), zlib licence -----\n\n' "$ZLIB_VER"
  sed -n '/Copyright (C)/,/madler@alumni.caltech.edu/p' "zlib-$ZLIB_VER/zlib.h"
  printf '\n\n----- SVT-AV1 %s (statically linked into avcodec), BSD-3-Clause-Clear -----\n\n' "$SVTAV1_VER"
  cat "SVT-AV1-v$SVTAV1_VER/LICENSE.md"
  printf '\n\n----- SVT-AV1 %s: Alliance for Open Media Patent License 1.0 -----\n\n' "$SVTAV1_VER"
  cat "SVT-AV1-v$SVTAV1_VER/PATENTS.md"
  printf '\n\n----- libopus %s (statically linked into avcodec), BSD-3-Clause -----\n\n' "$OPUS_VER"
  cat "opus-$OPUS_VER/COPYING"
} > "$out/LICENSE.txt"
cp "SVT-AV1-v$SVTAV1_VER/PATENTS.md" "$out/SVT-AV1-PATENTS.txt"
printf 'ffmpeg-%s LGPLv2.1 shared (packaging/build-ffmpeg.sh; dav1d %s, zlib %s, SVT-AV1 %s, libopus %s; %s)\n' \
  "$FFMPEG_VER" "$DAV1D_VER" "$ZLIB_VER" "$SVTAV1_VER" "$OPUS_VER" "$($cc --version | head -1)" > "$out/PINNED.txt"
cp "$work"/dl/* "$self" "$src_out/"
grep 'define FFMPEG_CONFIGURATION' "ffmpeg-$FFMPEG_VER/config.h" > "$src_out/CONFIGURE.txt"

# Guard: the DLLs import only Windows system DLLs and each other.
deps=$("$host-objdump" -p "$out"/bin/* | sed -n 's/^\s*DLL Name: //p' | sort -u)
echo "$deps" | grep -viE '^(av[a-z]+|sw[a-z]+)-[0-9]+\.dll$|^(kernel32|user32|advapi32|bcrypt|ole32|shell32|ws2_32|msvcrt|api-ms-win-.*)\.dll$' \
  && { echo "unexpected DLL imports (above)" >&2; exit 1; }
echo "FFmpeg $FFMPEG_VER -> $out; sources -> $src_out"
