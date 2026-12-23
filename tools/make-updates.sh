#!/bin/bash
# Puts finished builds (out/x64 and out/arm64, from build-all.sh) into a copy of the branch "updates":
#
#   tools/make-updates.sh <copy of the branch> [notes file]
#
# Only versions that aren't in the list yet are added. Lines in the notes file: "Files: what's new".
# Installed apps don't see any of it until the owner has signed the lists: see docs/UPDATES.md.
# COSMOS_OUT=/folder takes the builds from there instead of out (for example the unpacked downloads).
# COSMOS_PRIVATE_WORDS (see private_details.py) is used if it's set.
set -euo pipefail
[ $# -ge 1 ] || { sed -n '2,9s/^# \{0,1\}//p' "$0"; exit 2; }
root=$(cd "$(dirname "$0")/.." && pwd); into=$(cd "$1" && pwd); notes=${2:-/dev/null}; builds=${COSMOS_OUT:-$root/out}
target=$root/target/host; crate=$root/apps/galaxy-update/Cargo.toml
host=$(rustc -vV | sed -n 's/^host: //p')
(cd / && CARGO_TARGET_DIR="$target" cargo build --quiet --locked --release --target "$host" --manifest-path "$crate" --bin GalaxyUpdate)
updater=$target/$host/release/GalaxyUpdate
for platform in arm64 x64; do
  [ -d "$builds/$platform" ] || continue
  python3 -I "$root/tools/private_details.py" "$builds/$platform"
  for dir in "$builds/$platform"/Galaxy*/; do
    id=$(basename "$dir"); id=${id#Galaxy}; app=${id,,}
    case $id in LockBar | Move) continue ;; Display) app=display/windows ;; Update) app=galaxy-update ;; esac
    version=$(sed -n 's/^version *= *"\(.*\)"/\1/p' "$root/apps/$app/Cargo.toml" | head -1)
    note=$(sed -n "s/^$id: *//p" "$notes" | head -1)
    "$updater" --prepare "${dir%/}" --app "$id" --version "$version" --platform "$platform" --notes "$note" --complete --into "$into" | tail -1
  done
done
"$updater" --finish --into "$into"
