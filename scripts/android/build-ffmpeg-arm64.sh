#!/usr/bin/env bash
# MSYS2: build the export encoders from cached source archives for arm64-v8a.
# Usage: bash build-ffmpeg-arm64.sh /d/Desktop/temp_dir
# Uses a separate source/build/prefix tree so existing x86_64 output is preserved.
set -euo pipefail
WORKSPACE="${1:?Pass the workspace path in MSYS2 syntax}"
export PATH="/usr/bin:/bin:/usr/local/bin:$PATH"
NDKBIN="$WORKSPACE/_android/sdk/ndk/27.2.12479018/toolchains/llvm/prebuilt/windows-x86_64/bin"
ARCHIVES="$WORKSPACE/_rt/ff/src"
ROOT="$WORKSPACE/_rt/ff/arm64"
SRC="$ROOT/src"
PREFIX="$ROOT/prefix"
export CC="$NDKBIN/aarch64-linux-android24-clang"
export CXX="$NDKBIN/aarch64-linux-android24-clang++"
export AR="$NDKBIN/llvm-ar"
export RANLIB="$NDKBIN/llvm-ranlib"
export STRIP="$NDKBIN/llvm-strip"
export NM="$NDKBIN/llvm-nm"
export CFLAGS="-O2 -fPIC"
export CXXFLAGS="$CFLAGS"
export TMPDIR="$ROOT/tmp"
export TEMP="$TMPDIR" TMP="$TMPDIR"
export PKG_CONFIG_PATH="$PREFIX/lib/pkgconfig"
mkdir -p "$SRC" "$PREFIX/lib/pkgconfig" "$TMPDIR" "$ROOT/logs"

extract() {
  if [[ ! -d "$SRC/$2" ]]; then
    tar -xzf "$ARCHIVES/$1" -C "$SRC"
  fi
}
extract lame-master.tar.gz deprecated-lame-mirror-master
extract libogg-1.3.5.tar.gz ogg-1.3.5
extract libvorbis-1.3.7.tar.gz libvorbis-1.3.7
extract opus-1.5.2.tar.gz opus-1.5.2
extract ffmpeg-7.1.1.tar.gz FFmpeg-n7.1.1

build_autotools() {
  local name="$1" host="$2"
  shift 2
  echo "Building $name for arm64-v8a"
  cd "$SRC/$name"
  ./configure --prefix="$PREFIX" --host="$host" --build=x86_64-pc-linux-gnu \
    --disable-shared --enable-static "$@"
  make -j8
  make install
}
trap 'echo "Build failed; see $ROOT/logs" >&2' ERR
# LAME's old config.sub does not know aarch64; use Opus's current canonicalizer.
cp "$SRC/opus-1.5.2/config.sub" "$SRC/deprecated-lame-mirror-master/config.sub"
export ac_cv_header_xmmintrin_h=no
build_autotools deprecated-lame-mirror-master aarch64-unknown-linux-gnu \
  --disable-frontend --disable-gtktest --disable-decoder > "$ROOT/logs/lame.log" 2>&1

echo "Building libogg for arm64-v8a"
mkdir -p "$PREFIX/include/ogg" "$ROOT/ogg-build"
cat > "$PREFIX/include/ogg/config_types.h" <<'EOF'
#ifndef __CONFIG_TYPES_H__
#define __CONFIG_TYPES_H__
#include <stdint.h>
typedef int16_t ogg_int16_t;
typedef uint16_t ogg_uint16_t;
typedef int32_t ogg_int32_t;
typedef uint32_t ogg_uint32_t;
typedef int64_t ogg_int64_t;
typedef uint64_t ogg_uint64_t;
#endif
EOF
cp "$SRC/ogg-1.3.5/include/ogg/ogg.h" "$SRC/ogg-1.3.5/include/ogg/os_types.h" "$PREFIX/include/ogg/"
for unit in bitwise framing; do
  "$CC" $CFLAGS -I"$PREFIX/include" -c "$SRC/ogg-1.3.5/src/$unit.c" -o "$ROOT/ogg-build/$unit.o"
done
"$AR" rcs "$PREFIX/lib/libogg.a" "$ROOT/ogg-build/bitwise.o" "$ROOT/ogg-build/framing.o"
"$RANLIB" "$PREFIX/lib/libogg.a"
write_pc() {
  cat > "$PREFIX/lib/pkgconfig/$1.pc" <<EOF
prefix=$PREFIX
libdir=\${prefix}/lib
includedir=\${prefix}/include
Name: $1
Description: $1 static Android arm64 build
Version: $2
Libs: -L\${libdir} $3
Cflags: -I\${includedir}$4
EOF
}
write_pc ogg 1.3.5 '-logg' ''
build_autotools libvorbis-1.3.7 aarch64-unknown-linux-gnu --with-ogg="$PREFIX" --disable-docs \
  > "$ROOT/logs/vorbis.log" 2>&1
build_autotools opus-1.5.2 aarch64-unknown-linux-gnu --disable-doc --disable-extra-programs \
  > "$ROOT/logs/opus.log" 2>&1
# FFmpeg probes pkg-config without --static, so expose private archive dependencies.
write_pc vorbis 1.3.7 '-lvorbis -logg -lm' ''
write_pc vorbisenc 1.3.7 '-lvorbisenc -lvorbis -logg -lm' ''
write_pc opus 1.5.2 '-lopus -lm' '/opus'

echo "Building ffmpeg for arm64-v8a"
cd "$SRC/FFmpeg-n7.1.1"
./configure --prefix="$PREFIX" --arch=aarch64 --target-os=android --enable-cross-compile \
  --cc="$CC" --cxx="$CXX" --ar="$AR" --ranlib="$RANLIB" --strip="$STRIP" \
  --extra-cflags="-I$PREFIX/include" --extra-ldflags="-L$PREFIX/lib -Wl,-z,max-page-size=16384" \
  --enable-static --disable-shared --disable-doc --disable-x86asm --disable-asm \
  --disable-autodetect --disable-network --disable-everything \
  --enable-protocol=file,pipe \
  --enable-demuxer=wav,flac,mp3,aac,mov,ogg,matroska,asf,ape,wv,pcm_s16le,pcm_s24le,pcm_s32le,pcm_f32le \
  --enable-encoder=flac,alac,aac,pcm_s16le,pcm_s24le,pcm_f32le,libmp3lame,libvorbis,libopus \
  --enable-decoder=pcm_s8,pcm_u8,pcm_s16le,pcm_s16be,pcm_s24le,pcm_s24be,pcm_s32le,pcm_s32be,pcm_f32le,pcm_f32be,pcm_f64le,pcm_f64be,flac,mp3,mp3float,aac,alac,vorbis,opus,libopus,wmav1,wmav2,wmapro,wmalossless,ape,wavpack \
  --enable-parser=aac,aac_latm,flac,mpegaudio,opus,vorbis \
  --enable-muxer=wav,flac,mp3,ipod,ogg,opus,mp4,adts,pcm_s16le \
  --enable-libmp3lame --enable-libvorbis --enable-libopus \
  --enable-filter=aresample,anull,atrim,concat --enable-swresample --pkg-config=pkg-config \
  > "$ROOT/logs/ffmpeg-configure.log" 2>&1
make -j8 > "$ROOT/logs/ffmpeg-make.log" 2>&1
mkdir -p "$PREFIX/bin"
cp ffmpeg "$PREFIX/bin/libffmpeg.so"
"$NDKBIN/llvm-readelf" -h "$PREFIX/bin/libffmpeg.so"
echo "Built: $PREFIX/bin/libffmpeg.so"
