#!/bin/bash
# pack.sh <out folder, new>: builds GalaxyLockBar.msix for ARM64 and x64 from finished release exes.
# Needs Microsoft.WindowsAppSDK.Widgets ($W) and libunwind.dll per architecture.
set -e
O=$1; W=${W:-/tmp/wsdk/w}; cd "$(dirname "$0")"
V=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1); [ -e "$O" ] && { echo exists; exit 1; }
for a in arm64:aarch64:${UA:-/tmp/pkdll/libunwind.dll} x64:x86_64:${UX:-/tmp/p39/x64/libunwind.dll}; do IFS=: read n r u <<< "$a"
  mkdir -p "$O/$n" "$O/stage-$n"; cp -r package/. "$O/stage-$n/"
  cp target/$r-pc-windows-gnullvm/release/GalaxyLockBar.exe "$u" "$W/runtimes-framework/win-$n/native/Microsoft.Windows.Widgets.dll" "$O/stage-$n/"
  sed -i "s/\"ARCH\"/\"$n\"/; s/VERSION\.0\"/$V.0\"/" "$O/stage-$n/AppxManifest.xml"
  python3 msix.py "$O/stage-$n" "$O/$n/GalaxyLockBar.msix"
  cp tools/*.bat "tools/HOW TO USE.md" "$O/$n/"
done
