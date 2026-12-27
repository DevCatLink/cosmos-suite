#!/bin/bash
# Adds what belongs beside an app's exe: how-to, licence texts and the few libraries and data files.
# Called by build-all.sh:  app-files.sh <x64|arm64> <app folder name> <output folder>
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd); platform=$1 app=$2 out=$3; a=$root/apps/$app
for f in "$a/HOW TO USE.md" "$a/dist/HOW TO USE.md"; do [ -f "$f" ] && cp "$f" "$out/"; done
case $app in
  lounge|messenger|music) cp "$a/assets/webview2/$platform/WebView2Loader.dll" "$out/" ;;
  chat)
    cp "$a/LICENSES.txt" "$out/"
    cp "$root/apps/lounge/assets/webview2/$platform/WebView2Loader.dll" "$out/"
    # the engine for the on-device model is built by apps/chat/engine/build.sh
    for f in "${COSMOS_ENGINE_DIR:-$root/target/engine-$platform}"/GalaxyAIEngine*; do [ -f "$f" ] && cp "$f" "$out/"; done
    # ARM: Large on the NPU, in its own folder because GenieX has another ggml-base.dll
    if [ "$platform" = arm64 ] && [ -d "${COSMOS_ENGINE_DIR:-$root/target/engine-$platform}/npu-large" ]; then cp -r "${COSMOS_ENGINE_DIR:-$root/target/engine-$platform}/npu-large" "$out/"; fi
    # Microsoft's C# compiler, from apps/chat/csharp/get.sh
    c=${COSMOS_CSHARP_DIR:-$root/target/csharp}; if [ -d "$c" ]; then mkdir -p "$out/csharp"; cp "$c"/* "$out/csharp/"; cp "$a/csharp/Support.cs" "$a/csharp/app.manifest" "$out/csharp/"; fi ;;
  share) cp "$a/dist/LICENSE.txt" "$a/dist/THIRD-PARTY-NOTICES.txt" "$out/" ;;
  taskbar) # contains Cosmos Share, so the same licence
    cp "$root/apps/share/dist/LICENSE.txt" "$root/apps/share/dist/THIRD-PARTY-NOTICES.txt" "$out/"; cp -r "$a/identity" "$out/" ;;
  play) cp "$a/LICENSE.txt" "$a/dist/SOURCE.txt" "$a/dist/THIRD-PARTY.txt" "$out/" ;;
  write) cp -r "$a/german" "$a/licences" "$out/" ;;
  files) mkdir -p "$out/licences"; cp "$a/vendor/unrar/license.txt" "$out/licences/unrar.txt" ;;
  display) mkdir -p "$out/licences"; cp "$a/windows/assets/vdd/LICENSE.txt" "$out/licences/virtual-display-driver.txt" ;;
esac
[ -f "$out/LICENSE.txt" ] || cp "$root/LICENSE" "$out/LICENSE.txt"
python3 -I "$root/tools/third_party.py" "$platform" "$app" "$out"
