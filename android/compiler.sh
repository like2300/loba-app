#!/bin/sh
# Compile l'APK de Loba.
#
#   ANDROID_HOME=... ANDROID_NDK_HOME=... android/compiler.sh [arm64-v8a] [x86_64]
#
# Sans argument : arm64-v8a, pour les téléphones. x86_64 sert à l'émulateur.
# Résultat : android/app/build/outputs/apk/release/app-release.apk
#
# Pour le Play Store : LOBA_PLAY=1 android/compiler.sh
# Loba ne cherche alors pas de mise à jour, et ne demande pas l'accès à toutes les vidéos.
# Résultat : android/app/build/outputs/bundle/release/app-release.aab
set -eu
cd "$(dirname "$0")/.."
API=26 # AAudio, et NDK 30 au moins : Skia demande sa libc++.
[ $# -gt 0 ] || set -- arm64-v8a
jni=android/app/src/main/jniLibs
rm -rf "$jni"
outils=$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/linux-x86_64/bin

for abi in "$@"; do
    case $abi in
        arm64-v8a) triple=aarch64-linux-android ;;
        x86_64) triple=x86_64-linux-android ;;
        *) echo "cible inconnue : $abi" >&2; exit 1 ;;
    esac
    [ -x "android/build/ffmpeg/$abi/bin/ffmpeg" ] || ./android/ffmpeg.sh "$abi"
    maj=$(echo "$triple" | tr 'a-z-' 'A-Z_')
    bas=$(echo "$triple" | tr - _)
    env "CARGO_TARGET_${maj}_LINKER=$outils/$triple$API-clang" \
        "CARGO_TARGET_${maj}_RUSTFLAGS=-Clink-arg=-Wl,-z,max-page-size=16384 -Clink-arg=-Wl,-z,defs" \
        "CC_$bas=$outils/$triple$API-clang" "CXX_$bas=$outils/$triple$API-clang++" "AR_$bas=$outils/llvm-ar" \
        cargo build --release --lib --target "$triple"
    mkdir -p "$jni/$abi"
    cp "target/$triple/release/libloba.so" "$jni/$abi/"
    cp "android/build/ffmpeg/$abi/bin/ffmpeg" "$jni/$abi/libffmpeg.so"
    cp "android/build/ffmpeg/$abi/bin/ffprobe" "$jni/$abi/libffprobe.so"
    # Bibliothèques partagées des voix locales, quand la crate en livre.
    for lib in libsherpa-onnx-c-api.so libonnxruntime.so; do
        [ ! -f "target/$triple/release/$lib" ] || cp "target/$triple/release/$lib" "$jni/$abi/"
    done
done
# Les licences des composants sont dans l'APK.
licences=android/app/src/main/assets/licences
rm -rf "$licences"
mkdir -p "$licences"
cp paquet/licences/*.txt android/licences/*.txt LICENSE "$licences/"
python3 paquet/licences-rust.py aarch64-linux-android > "$licences/rust-crates-LICENSES.txt"
cd android
if [ -n "${LOBA_PLAY:-}" ]; then
    gradle --quiet bundleRelease
    ls -l app/build/outputs/bundle/release/*.aab
else
    gradle --quiet assembleRelease
    ls -l app/build/outputs/apk/release/*.apk
fi
