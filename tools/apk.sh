#!/usr/bin/env bash
# Compila el APK de release (arm64, Nothing Phone 3) de una app de la suite, lo deja en
# dist/ y, si hay un móvil conectado por adb, lo instala encima (los datos se conservan).
#
#   tools/apk.sh                    oxide-kcal: compila + instala si hay dispositivo
#   tools/apk.sh forge              oxide-forge
#   tools/apk.sh [app] --no-install
set -euo pipefail

app="kcal"
install=1
for arg in "$@"; do
    case "$arg" in
        --no-install) install=0 ;;
        kcal | forge) app="$arg" ;;
        *) echo "uso: tools/apk.sh [kcal|forge] [--no-install]" >&2; exit 2 ;;
    esac
done

root="$(cd "$(dirname "$0")/.." && pwd)"
export ANDROID_HOME="${ANDROID_HOME:-$HOME/Android/Sdk}"
export ANDROID_NDK_ROOT="${ANDROID_NDK_ROOT:-$ANDROID_HOME/ndk/28.2.13676358}"
export JAVA_HOME="${JAVA_HOME:-/opt/android-studio/jbr}"
export PATH="$JAVA_HOME/bin:$ANDROID_HOME/platform-tools:$PATH"

cd "$root/apps/oxide-$app"
cargo apk build --lib --release

target_dir="$(cargo metadata --format-version 1 --no-deps | sed -n 's/.*"target_directory":"\([^"]*\)".*/\1/p')"
mkdir -p "$root/dist"
cp "$target_dir/release/apk/oxide-$app.apk" "$root/dist/oxide-$app.apk"
echo "APK: $root/dist/oxide-$app.apk"

if [[ $install == 1 ]] && adb get-state >/dev/null 2>&1; then
    adb install -r "$root/dist/oxide-$app.apk"
    adb shell am start -n "dev.oxide.$app/android.app.NativeActivity" >/dev/null
fi
