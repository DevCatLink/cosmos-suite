#!/bin/bash
# pack.sh <out folder, new>: builds GalaxyLockBar.msix for ARM64 and x64 from finished release exes; sign.sh comes next.
# Needs: W        the unpacked NuGet package Microsoft.WindowsAppSDK.Widgets
#        A64, X64 folders with GalaxyLockBar.exe and the libunwind.dll of the same build
#        makemsix in PATH, from Microsoft's https://github.com/microsoft/msix-packaging (makelinux.sh --pack).
#        Other ZIP writers won't do: Windows' signature check expects the exact ZIP64 records Microsoft's tools write
#        and says 0x8007000B "bad format" otherwise.
#
# The .winmd belongs next to the DLL: Windows reads from it how to hand IWidgetProvider's calls to our process.
# Without it the widget starts, but "add widget" never arrives (0x8000000F in lockbar.log).
set -e
O=$1; cd "$(dirname "$0")"; : "${O:?}" "${W:?}" "${A64:?}" "${X64:?}"
V=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1); [ -e "$O" ] && { echo exists; exit 1; }
for a in "arm64:$A64" "x64:$X64"; do n=${a%%:*}; d=${a#*:}
  mkdir -p "$O/$n" "$O/stage-$n"; cp -r package/. "$O/stage-$n/"
  cp "$d/GalaxyLockBar.exe" "$d/libunwind.dll" "$W/runtimes-framework/win-$n/native/Microsoft.Windows.Widgets.dll" "$W/metadata/Microsoft.Windows.Widgets.winmd" "$O/stage-$n/"
  sed -i "s/\"ARCH\"/\"$n\"/; s/VERSION\.0\"/$V.0\"/" "$O/stage-$n/AppxManifest.xml"
  makemsix pack -d "$O/stage-$n" -p "$O/$n/GalaxyLockBar.msix"
  cp tools/*.bat "tools/HOW TO USE.md" "$O/$n/"
done
