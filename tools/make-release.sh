#!/bin/bash
# Packs out/x64 and out/arm64 (from build-all.sh) into ZIPs for a release:
#
#   tools/make-release.sh <version> <output folder>
#
# One ZIP per app and platform, one with all apps per platform, and SHA256SUMS.txt.
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd); version=$1; mkdir -p "$2"; dest=$(cd "$2" && pwd)
names=(Video:Studio Chat:AI)
for platform in x64 arm64; do
  cd "$root/out/$platform"; rm -rf GalaxyLockBar # needs its MSIX package
  for dir in Galaxy*/; do
    id=${dir#Galaxy}; id=${id%/}; name=$id
    for n in "${names[@]}"; do [ "${n%:*}" = "$id" ] && name=${n#*:}; done
    app=$id; case $id in Display) app=display/windows ;; Update) app=galaxy-update ;; esac
    v=$(sed -n 's/^version *= *"\(.*\)"/\1/p' "$root/apps/${app,,}/Cargo.toml" | head -1)
    rm -f "$dest/Cosmos-$name-$v-$platform.zip"; zip -qr -9 "$dest/Cosmos-$name-$v-$platform.zip" "${dir%/}"
  done
  all=$dest/Cosmos-Suite-$version-$platform.zip; rm -f "$all"; zip -qr -9 "$all" Galaxy*/
done
cd "$dest"; sha256sum -- *.zip > SHA256SUMS.txt
