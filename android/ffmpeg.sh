#!/bin/sh
# Compile les commandes ffmpeg et ffprobe livrées avec l'app Android et l'app Windows.
#
#   android/ffmpeg.sh arm64-v8a | x86_64    pour Android (NDK dans $ANDROID_NDK_HOME)
#   android/ffmpeg.sh windows               pour Windows 64 bits (paquet mingw-w64)
#   android/ffmpeg.sh hote                  même configuration pour ce PC, pour les tests
#
# Licence : LGPL 2.1 ou plus. Ne pas ajouter --enable-gpl ni --enable-nonfree.
# Résultat : android/build/ffmpeg/<cible>/bin/{ffmpeg,ffprobe}
set -eu
FFMPEG=n9.0.3
DAV1D=1.6.0
LAME=3.100
LAME_SHA=ddfe36cab873794038ae2c1210557ad34857a4b6bdc515785d1da9e175b1da1e
CHROMAPRINT=v1.6.0
ZLIB=v1.3.1
API=26

cible=${1:?"cible : arm64-v8a, x86_64, windows ou hote"}
ici=$(cd "$(dirname "$0")" && pwd)
sources=$ici/build/sources
travail=$ici/build/ffmpeg/$cible
libs=$travail/libs
mkdir -p "$sources" "$libs"
coeurs=$(nproc)

depot() { # nom, adresse, version
    [ -d "$sources/$1" ] || git -c advice.detachedHead=false clone -q --depth 1 --branch "$3" "$2" "$sources/$1"
}
depot ffmpeg https://github.com/FFmpeg/FFmpeg "$FFMPEG"
depot dav1d https://github.com/videolan/dav1d "$DAV1D"
depot chromaprint https://github.com/acoustid/chromaprint "$CHROMAPRINT"
if [ ! -d "$sources/lame-$LAME" ]; then
    curl -fsSL -o "$sources/lame.tar.gz" "https://downloads.sourceforge.net/project/lame/lame/$LAME/lame-$LAME.tar.gz"
    echo "$LAME_SHA  $sources/lame.tar.gz" | sha256sum -c -
    tar xzf "$sources/lame.tar.gz" -C "$sources"
fi

if [ "$cible" = hote ]; then
    export CC=gcc CXX=g++ AR=ar RANLIB=ranlib STRIP=strip
    lame_hote= meson_croise= cmake_croise= ffmpeg_croise=
    cxx_libs="-lstdc++ -lm"
elif [ "$cible" = windows ]; then
    triple=x86_64-w64-mingw32
    # La variante « posix » donne les fils d'exécution de C++. Tout est lié dans le programme : aucune DLL à livrer.
    export CC=$triple-gcc-posix CXX=$triple-g++-posix AR=$triple-ar RANLIB=$triple-ranlib STRIP=$triple-strip
    lame_hote=--host=$triple
    cat > "$travail/meson.ini" <<FIN
[binaries]
c = '$CC'
cpp = '$CXX'
ar = '$AR'
strip = '$STRIP'
windres = '$triple-windres'
nasm = 'nasm'
[host_machine]
system = 'windows'
cpu_family = 'x86_64'
cpu = 'x86_64'
endian = 'little'
FIN
    meson_croise="--cross-file $travail/meson.ini"
    cmake_croise="-DCMAKE_SYSTEM_NAME=Windows -DCMAKE_C_COMPILER=$CC -DCMAKE_CXX_COMPILER=$CXX"
    ffmpeg_croise="--enable-cross-compile --target-os=mingw32 --arch=x86_64 --cross-prefix=$triple- --enable-w32threads"
    if [ ! -f "$libs/lib/libz.a" ]; then
        depot zlib https://github.com/madler/zlib "$ZLIB"
        make -s -C "$sources/zlib" -f win32/Makefile.gcc PREFIX=$triple- CC="$CC" \
            BINARY_PATH="$libs/bin" INCLUDE_PATH="$libs/include" LIBRARY_PATH="$libs/lib" install > /dev/null
    fi
    export LDFLAGS="-static"
    CFLAGS_PLUS=-DCHROMAPRINT_NODLL
    cxx_libs="-lstdc++ -lm"
else
    outils=$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/linux-x86_64/bin
    case $cible in
        arm64-v8a) arch=aarch64 cpu=armv8-a ;;
        x86_64) arch=x86_64 cpu=x86-64 ;;
        *) echo "cible inconnue : $cible" >&2; exit 1 ;;
    esac
    triple=$arch-linux-android
    export CC=$outils/$triple$API-clang CXX=$outils/$triple$API-clang++
    export AR=$outils/llvm-ar RANLIB=$outils/llvm-ranlib STRIP=$outils/llvm-strip
    lame_hote=--host=$arch-linux-gnu
    cat > "$travail/meson.ini" <<FIN
[binaries]
c = '$CC'
cpp = '$CXX'
ar = '$AR'
strip = '$STRIP'
nasm = 'nasm'
[host_machine]
system = 'android'
cpu_family = '$arch'
cpu = '$arch'
endian = 'little'
FIN
    meson_croise="--cross-file $travail/meson.ini"
    cmake_croise="-DCMAKE_TOOLCHAIN_FILE=$ANDROID_NDK_HOME/build/cmake/android.toolchain.cmake -DANDROID_ABI=$cible -DANDROID_PLATFORM=android-$API -DANDROID_STL=c++_static"
    ffmpeg_croise="--enable-cross-compile --target-os=android --arch=$arch --cpu=$cpu --enable-jni --enable-mediacodec"
    # Android 15 utilise parfois des pages de 16 Ko.
    export LDFLAGS="-Wl,-z,max-page-size=16384"
    cxx_libs="-static-libstdc++ -lc++_static -lc++abi -lm"
fi
export PKG_CONFIG_LIBDIR=$libs/lib/pkgconfig

if [ ! -f "$libs/lib/libmp3lame.a" ]; then
    mkdir -p "$travail/lame" && cd "$travail/lame"
    "$sources/lame-$LAME/configure" $lame_hote --prefix="$libs" --disable-shared --enable-static \
        --disable-frontend --disable-decoder --with-pic CFLAGS="-O3 -w" > /dev/null
    make -s -j"$coeurs" install > /dev/null
fi
if [ ! -f "$libs/lib/libdav1d.a" ]; then
    meson setup "$travail/dav1d" "$sources/dav1d" $meson_croise --prefix="$libs" --libdir=lib \
        --buildtype=release --default-library=static -Denable_tools=false -Denable_tests=false > /dev/null
    ninja -C "$travail/dav1d" install > /dev/null
fi
if [ ! -f "$libs/lib/libchromaprint.a" ]; then
    cmake -S "$sources/chromaprint" -B "$travail/chromaprint" $cmake_croise -DCMAKE_BUILD_TYPE=Release \
        -DCMAKE_INSTALL_PREFIX="$libs" -DCMAKE_INSTALL_LIBDIR=lib -DBUILD_SHARED_LIBS=OFF \
        -DBUILD_TOOLS=OFF -DBUILD_TESTS=OFF -DFFT_LIB=kissfft \
        -DKISSFFT_SOURCE_DIR="$sources/chromaprint/src/3rdparty/kissfft" > /dev/null
    cmake --build "$travail/chromaprint" -j "$coeurs" --target install > /dev/null
fi

# Tous les lecteurs de formats internes à FFmpeg, mais seulement les sorties que Loba écrit.
mkdir -p "$travail/ffmpeg" && cd "$travail/ffmpeg"
"$sources/ffmpeg/configure" $ffmpeg_croise --prefix="$travail" \
    --cc="$CC" --cxx="$CXX" --ar="$AR" --ranlib="$RANLIB" --strip="$STRIP" \
    --pkg-config=pkg-config --pkg-config-flags=--static \
    --extra-cflags="-I$libs/include ${CFLAGS_PLUS:-}" --extra-ldflags="-L$libs/lib ${LDFLAGS:-}" --extra-libs="$cxx_libs" \
    --enable-pic --disable-autodetect --enable-zlib \
    --disable-doc --disable-debug --disable-ffplay --disable-network --disable-avdevice \
    --enable-libmp3lame --enable-libdav1d --enable-chromaprint \
    --disable-encoders --enable-encoder=aac,libmp3lame,rawvideo,pcm_s16le,pcm_f32le,ass,ssa,srt,subrip \
    --disable-muxers --enable-muxer=matroska,mp3,ass,srt,rawvideo,pcm_s16le,pcm_f32le,wav,chromaprint,null \
    --disable-protocols --enable-protocol=file,pipe,fd \
    --disable-filters \
    --enable-filter=aresample,atempo,pan,aformat,amultiply,asplit,amix,alimiter,anull,atrim,asetpts \
    --enable-filter=scale,fps,crop,format,color,overlay,null,trim,setpts,transpose,hflip,vflip,rotate \
    > configure.log 2>&1 || { tail -n 20 configure.log ffbuild/config.log; exit 1; }
make -s -j"$coeurs" install > make.log 2>&1 || { tail -30 make.log; exit 1; }
exe=
[ "$cible" != windows ] || exe=.exe
"$STRIP" "$travail/bin/ffmpeg$exe" "$travail/bin/ffprobe$exe"
ls -l "$travail/bin"
