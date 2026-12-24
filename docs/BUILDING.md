# Building

`tools/build-all.sh <x64|arm64> [app …]` builds the Windows apps on Linux. It needs:

- Rust 1.97 or newer with `rust-src` (the standard library is built along, so the script sets `RUSTC_BOOTSTRAP=1`)
- llvm-mingw (UCRT) in `/opt/llvm-mingw`; the paths are in each app's `.cargo/config.toml`

x64 programs are built for `x86-64-v3` (AVX2), ARM64 programs for Cortex-A76 (Snapdragon 8cx and newer).
Programs built for one certain processor (`target-cpu` in `.cargo/config.toml`) are a little faster, but may not
start on others.

Code that several apps use is in [apps/common](../apps/common/README.md).

## The on-device engine of Cosmos AI

The writing helper needs `GalaxyAIEngine.exe`, which is llama.cpp with a small front end. Take the source from the
PyPI package `llama-cpp-python` 0.3.38 (folder `vendor/llama.cpp`), then:

    apps/chat/engine/build.sh x86_64  <llama.cpp> target/engine-x64
    apps/chat/engine/build.sh aarch64 <llama.cpp> target/engine-arm64
    apps/chat/engine/build.sh i8mm    <llama.cpp> target/engine-arm64     # faster on Snapdragon X

`build-all.sh` puts these beside `GalaxyChat.exe`. The language model isn't part of this repository; the app
downloads it when you ask for it. `apps/chat/engine/npu` is the front end for Qualcomm's GenieX on the
Snapdragon X NPU; Qualcomm's own files aren't included.

## The setup (x64)

    tools/build-all.sh x64
    python3 -I apps/installer/tools/pack.py
    cd apps/installer && RUSTC_BOOTSTRAP=1 cargo build --release --target x86_64-pc-windows-gnullvm

## Lock screen widget

`apps/lockbar` is a widget for Windows' lock screen. It ships as an MSIX package, which `pack.sh` builds and
`sign.sh` signs with a certificate made for that one build. That needs the NuGet package Microsoft.WindowsAppSDK.Widgets,
Microsoft's `makemsix` and osslsigncode, which aren't included. Windows only lists signed widgets.

## Android apps

See [apps/galaxy-android-kit/README.md](../apps/galaxy-android-kit/README.md). You need a signing key of your own.
`apps/apkbuild.sh <app folder>` builds Mail, Gallery and Cosmos AI for Android, and also Cosmos Link and Cosmos Display.

## Tests

    cd apps/galaxy-update && RUSTC_BOOTSTRAP=1 cargo test --target x86_64-unknown-linux-gnu

The other apps' tests are Windows programs. On Linux, build them with `cargo test --no-run --target
x86_64-pc-windows-gnullvm` in the app's folder and start the `.exe` with Wine. The parts in `apps/common` have
tests of their own.

Before you publish a build, `tools/private_details.py <folder>` looks for private keys and Windows user names in
it. Set `COSMOS_PRIVATE_WORDS` to a file with your own words, one regular expression per line.
