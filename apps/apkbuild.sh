#!/bin/bash
# Builds and signs the Cosmos Suite phone apps without Gradle. See galaxy-android-kit/README.md.
#
#   apkbuild.sh <project dir> [--debug]        -> <project>/build/<NAME>-unsigned.apk (aligned, not signed)
#   apkbuild.sh --sign <unsigned.apk> <out.apk>  signs with the suite key 
#   apkbuild.sh --check <signed.apk>             shows signer, version, alignment
#
# Project: apk.conf (NAME, MIN_SDK, TARGET_SDK, VERSION_CODE, VERSION_NAME), AndroidManifest.xml, res/,
# java/, Cargo.toml (+ .cargo/config.toml). Every library cargo-ndk produces goes into the APK.
# Needs: ANDROID_HOME (platforms;android-35, build-tools;35.0.1), ANDROID_NDK_HOME (r27d), a JDK (17+),
# cargo-ndk, and rustup's rust-src for the aarch64-linux-android target.
# Signing reads the key from outside the project: GALAXY_KEYSTORE, GALAXY_KEYSTORE_PASS_FILE, GALAXY_KEY_ALIAS.
set -euo pipefail

die() { echo "apkbuild: $*" >&2; exit 1; }
usage() { sed -n '4,6s/^# *//p' "$0"; exit 2; }

: "${ANDROID_HOME:=$HOME/android-sdk}"
BT="$ANDROID_HOME/build-tools/${BUILD_TOOLS:-35.0.1}"
PLATFORM="$ANDROID_HOME/platforms/${PLATFORM:-android-35}/android.jar"
ALIGN=(-P 16 4) # libraries on 16 KB pages (Android 15+), everything else on 4 bytes

need() { [ -e "$1" ] || die "missing $1"; }

check() {
    need "$1"
    "$BT/zipalign" -c "${ALIGN[@]}" "$1" || die "$1 is not aligned"
    "$BT/apksigner" verify --min-sdk-version 34 --print-certs "$1" | grep -E 'certificate (DN|SHA-256)' || die "$1 has no valid signature"
    "$BT/aapt2" dump badging "$1" | sed -n "1p"
}

sign() {
    local in=$1 out=$2 ks=${GALAXY_KEYSTORE:-} pw=${GALAXY_KEYSTORE_PASS_FILE:-}
    need "$in"
    [ -n "$ks" ] && [ -n "$pw" ] || die "set GALAXY_KEYSTORE and GALAXY_KEYSTORE_PASS_FILE"
    need "$ks"; need "$pw"
    # the key must never end up in shared files
    for f in "$ks" "$pw"; do case "$(realpath "$f")" in /mnt/*) die "the key must not be in shared files: $f" ;; esac; done
    "$BT/zipalign" -c "${ALIGN[@]}" "$in" || die "$in is not aligned; build it with this script"
    "$BT/apksigner" sign --ks "$ks" --ks-pass "file:$pw" --ks-key-alias "${GALAXY_KEY_ALIAS:-galaxystudio}" \
        --v1-signing-enabled false --v2-signing-enabled false --v3-signing-enabled true --v4-signing-enabled false \
        --out "$out" "$in"
    check "$out"
}

case "${1:-}" in
    --sign) [ $# = 3 ] || usage; sign "$2" "$3"; exit ;;
    --check) [ $# = 2 ] || usage; check "$2"; exit ;;
    ""|-*) usage ;;
esac

P=$(cd "$1" && pwd); shift
PROFILE=release
for a in "$@"; do case "$a" in --debug) PROFILE=debug ;; *) usage ;; esac; done

NAME= MIN_SDK= TARGET_SDK= VERSION_CODE= VERSION_NAME=
need "$P/apk.conf"; . "$P/apk.conf"
for v in NAME MIN_SDK TARGET_SDK VERSION_CODE VERSION_NAME; do [ -n "${!v}" ] || die "$v is missing in apk.conf"; done
need "$PLATFORM"; need "$BT/aapt2"; need "$P/AndroidManifest.xml"
if [ -z "${ANDROID_NDK_HOME:-}" ]; then ANDROID_NDK_HOME=$(ls -d "$ANDROID_HOME"/ndk/* 2>/dev/null | sort -V | tail -1) || true; fi
[ -d "${ANDROID_NDK_HOME:-}" ] || die "Android NDK not found (ANDROID_NDK_HOME)"
export ANDROID_NDK_HOME

B="$P/build"
rm -rf "$B/jniLibs" "$B/gen" "$B/classes" "$B/apk"
mkdir -p "$B/jniLibs" "$B/gen" "$B/classes" "$B/apk"

echo; echo "== cargo ndk build ($PROFILE)"
# std is built from source (.cargo/config.toml), which needs the unstable switch on a stable toolchain
flags=(); [ "$PROFILE" = release ] && flags=(--release)
(cd "$P" && RUSTC_BOOTSTRAP=1 cargo ndk -t arm64-v8a --platform "$MIN_SDK" -o "$B/jniLibs" build "${flags[@]}" \
    --config "target.aarch64-linux-android.rustflags=['--remap-path-prefix=$HOME=/b']") # no paths of the build machine in the libraries
ls "$B"/jniLibs/arm64-v8a/lib*.so >/dev/null 2>&1 || die "cargo produced no library"

echo; echo "== aapt2"
"$BT/aapt2" compile --dir "$P/res" -o "$B/res.zip"
dbg=(); [ "$PROFILE" = debug ] && dbg=(--debug-mode)
"$BT/aapt2" link -o "$B/base.apk" -I "$PLATFORM" --manifest "$P/AndroidManifest.xml" --java "$B/gen" \
    --min-sdk-version "$MIN_SDK" --target-sdk-version "$TARGET_SDK" --version-code "$VERSION_CODE" --version-name "$VERSION_NAME" \
    "${dbg[@]}" "$B/res.zip"

echo; echo "== javac + d8"
cp_="$PLATFORM"; [ -e "$BT/core-lambda-stubs.jar" ] && cp_="$cp_:$BT/core-lambda-stubs.jar"
find "$P/java" "$B/gen" -name '*.java' -print0 | xargs -0 javac -nowarn -Xlint:-options -encoding UTF-8 -source 8 -target 8 -bootclasspath "$cp_" -d "$B/classes"
find "$B/classes" -name '*.class' -print0 | xargs -0 "$BT/d8" --release --min-api "$MIN_SDK" --lib "$PLATFORM" --output "$B/apk"

echo; echo "== zip + zipalign"
mkdir -p "$B/apk/lib"; cp -r "$B/jniLibs/arm64-v8a" "$B/apk/lib/"
cp "$B/base.apk" "$B/unaligned.apk"
(cd "$B/apk" && zip -qXD ../unaligned.apk classes*.dex && zip -qXD0r ../unaligned.apk lib) # libraries stay uncompressed: Android maps them directly
OUT="$B/$NAME-unsigned.apk"
"$BT/zipalign" -f "${ALIGN[@]}" "$B/unaligned.apk" "$OUT"
"$BT/zipalign" -c "${ALIGN[@]}" "$OUT"
rm -f "$B/unaligned.apk" "$B/base.apk" "$B/res.zip"
"$BT/aapt2" dump badging "$OUT" | sed -n 1p
ls -l "$OUT"
