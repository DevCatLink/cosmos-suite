#!/bin/bash
# Builds the Cosmos Suite for Windows on Linux.
#
#   tools/build-all.sh <x64|arm64> [app ...]      without app names: every app
#                                                 (lockbar: see docs/BUILDING.md)
#
# Needs Rust 1.97 or newer with the rust-src component and llvm-mingw in /opt/llvm-mingw
# (https://github.com/mstorsjo/llvm-mingw, UCRT build). Results: out/<x64|arm64>/Galaxy<App>/.
#
# Optional, for updates from your own repository or server (see docs/UPDATES.md):
#   COSMOS_UPDATE_GITHUB=owner/name (or COSMOS_UPDATE_HOST=updates.example.com)
#   COSMOS_UPDATE_KEY=/path/to/update_public.key
set -uo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
case "${1:-}" in
  x64) target=x86_64-pc-windows-gnullvm; mingw=x86_64-w64-mingw32 ;;
  arm64) target=aarch64-pc-windows-gnullvm; mingw=aarch64-w64-mingw32 ;;
  *) sed -n '2,13s/^# \{0,1\}//p' "$0"; exit 2 ;;
esac
platform=$1; shift
tc=/opt/llvm-mingw
all="files gallery music trade tasks photo motion video mail select record share taskbar desktop display index play settings write notes chat messenger lounge move galaxy-update"
apps=${*:-$all}
export PATH="$tc/bin:$PATH" RUSTC_BOOTSTRAP=1 CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$root/target/$platform}"
sysroot=$(rustc --print sysroot)
# no folder names of this PC in the programs
maps="'--remap-path-prefix=$root=cosmos','--remap-path-prefix=$HOME=home','--remap-path-prefix=$sysroot=rust'"
cc="-ffile-prefix-map=$root=cosmos -ffile-prefix-map=$HOME=home"
export CFLAGS="$cc" CXXFLAGS="$cc"
failed=

for app in $apps; do
  dir=$root/apps/$app; [ "$app" = display ] && dir=$dir/windows
  features=(); [ "$app" = galaxy-update ] && features=(--features gui)
  mkdir -p "$CARGO_TARGET_DIR"; log=$CARGO_TARGET_DIR/$app.log
  if ! (cd "$dir" && cargo build --release --locked --target "$target" "${features[@]}" --config "target.$target.rustflags=[$maps]") >"$log" 2>&1; then
    echo "$app: FAILED, see $log"; failed+=" $app"; continue
  fi
  # the guard that starts Explorer when the taskbar is missing
  if [ "$app" = taskbar ] && ! (cd "$root/apps/taskbar-guard" && cargo build --release --locked --target "$target" --config "target.$target.rustflags=[$maps]") >>"$log" 2>&1; then
    echo "$app: FAILED, see $log"; failed+=" $app"; continue
  fi
  # the instant file search, a Windows service with its own small program
  if [ "$app" = index ] && ! (cd "$root/apps/find" && cargo build --release --locked --target "$target" --config "target.$target.rustflags=[$maps]") >>"$log" 2>&1; then
    echo "$app: FAILED, see $log"; failed+=" $app"; continue
  fi
  built=$CARGO_TARGET_DIR/$target/release
  case $app in
    display) id=Display ;; galaxy-update) id=Update ;; lockbar) id=LockBar ;; *) id=${app^} ;;
  esac
  out=$root/out/$platform/Galaxy$id; rm -rf "$out"; mkdir -p "$out"
  case $app in
    video) cp "$built/splice-rs.exe" "$out/GalaxyVideo.exe" ;;
    chat) cp "$built/GalaxyChat.exe" "$built/GalaxyAI.exe" "$out/" ;;
    taskbar) cp "$built/GalaxyTaskbar.exe" "$built/GalaxyShellGuard.exe" "$out/" ;;
    index) cp "$built/GalaxyIndex.exe" "$built/GalaxyFind.exe" "$out/" ;;
    galaxy-update) cp "$built/GalaxyUpdate.exe" "$out/"; cp "$built/GalaxyUpdateCli.exe" "$out/GalaxyUpdate.com" ;;
    *) cp "$built/Galaxy$id.exe" "$out/" ;;
  esac
  for f in "$out"/*.exe "$out"/*.com; do [ -f "$f" ] && "$tc/bin/llvm-strip" "$f"; done
  cp "$tc/$mingw/bin/libunwind.dll" "$out/"
  "$root/tools/app-files.sh" "$platform" "$app" "$out" || { echo "$app: files missing"; failed+=" $app"; continue; }
  echo "$app: done"
done
[ -z "$failed" ] || { echo "Failed:$failed"; exit 1; }
