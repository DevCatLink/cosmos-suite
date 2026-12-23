# galaxy-android-kit

Shared half of the Cosmos Suite phone apps (Mail, Gallery, Chat): Rust crate `galaxykit`, the Java base
classes and `apkbuild.sh`.

## Where things go
The paths in the apps' Cargo.toml expect this layout:

    apps/apkbuild.sh
    apps/galaxy-android-kit/      this folder
    apps/galaxy-update/           from the suite source (needed by the kit)
    apps/mail-android/  apps/gallery-android/  apps/chat-android/

`java/` holds the Java files every app carries a copy of (`com.galaxystudio.kit`, `com.galaxystudio.update`).
Change them here first, then copy them into the apps.

## Build
Needs a JDK (17+), `cargo install cargo-ndk --version 4.1.2`, `rustup component add rust-src`,
`rustup target add aarch64-linux-android`, and from Google: platform android-35, build-tools 35.0.1,
NDK r27d (27.3.13750724). Set `ANDROID_HOME` (and `ANDROID_NDK_HOME` if the NDK is elsewhere).

    apps/apkbuild.sh apps/gallery-android      # -> build/GalaxyGallery-unsigned.apk
    apps/apkbuild.sh --check some.apk          # signer, version, alignment of a signed APK

Raise VERSION_CODE and VERSION_NAME in `apk.conf` for every release.

## Signing
One key signs all phone apps. The key and its password never go into shared files, source archives or messages.

## A frame

    let events = kit.begin(ctx);       // app events; keyboard and updates are handled inside
    if kit.back(ctx) { .. }            // Back, after menu/dialog/keyboard had their turn
    let sc = kit.screen(ctx);          // cover (h < 520 or w < 330) / wide (w >= 600)
    let area = kit.content(ctx);       // free of system bars and keyboard
    ..                                 // the app's UI
    let answers = kit.end(ctx);        // answers.menu, answers.dialog

Nothing polls or blinks: the app draws on input, on a Java event, or after `jvm::repaint()`.

## Handing over
Put the unsigned APK in `android-unsigned/<App>/` and the changed source in
`source-updates/<App>/`, then tell the Cosmos Mail thread. Only the changed source is
fine too: the Mail thread can build it.
