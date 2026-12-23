#!/bin/bash
# Paths of the build machine are cut out of the exe (--remap-path-prefix).
# build.sh — release build of GalaxyUpdate.exe (window + CLI) and GalaxyUpdate.com, under the shared
# build lock (one big build at a time on the 2-core box), then deliver to outputs.
#   tools/build.sh            build + deliver
#   tools/build.sh --no-copy  build only
set -e
cd "$(dirname "$0")/.."
log=/tmp/galaxy-update-build.log
flock /tmp/galaxy-build.lock env RUSTC_BOOTSTRAP=1 CARGO_BUILD_JOBS=1 nice -n 10 \
  cargo build --release --target aarch64-pc-windows-gnullvm --features gui --config "target.aarch64-pc-windows-gnullvm.rustflags=['--remap-path-prefix=$HOME=/b','--remap-path-prefix=$PWD=/b/galaxy-update']" --message-format short > "$log" 2>&1 \
  || { tail -40 "$log"; echo "BUILD FAILED (log: $log)"; exit 1; }
rel=target/aarch64-pc-windows-gnullvm/release
# the apps only trust updates signed with the owner's key: make sure it's compiled in
python3 -I -c "import sys; k=open('keys/update_public.key','rb').read(); sys.exit(0 if k in open('$rel/GalaxyUpdate.exe','rb').read() else 1)" \
  || { echo "PUBLIC KEY MISSING in GalaxyUpdate.exe"; exit 1; }
grep -c "warning" "$log" | sed 's/^/warnings: /'
[ "$1" = "--no-copy" ] && exit 0
out="outputs/GalaxyUpdate"
mkdir -p "$out"
cp "$rel/GalaxyUpdate.exe" "$out/GalaxyUpdate.new.exe"
cp "$rel/GalaxyUpdate.exe" "$out/GalaxyUpdate.exe"
cp "$rel/GalaxyUpdateCli.exe" "$out/GalaxyUpdate.com"
ls -la "$out"
