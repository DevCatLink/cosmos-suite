# Cosmos Update on Android (phone + tablet)

For the agents building the Android companion apps (Cosmos Link, Cosmos Display, …). The phone has
no SSH key, so it reads the **same signed tree over HTTPS**:

```
https://updates.example.com/galaxy-studio/<channel>/manifest.json        (default base URL)
https://updates.example.com/galaxy-studio/<channel>/manifest.json.sig
https://updates.example.com/galaxy-studio/<channel>/<App>/<version>-android/<App>.apk
```

Same manifest format, same Ed25519 public key (compiled in), same version rules as the laptop.
Android entries have `"platform":"android"`, plus `package` and `version_code`.

## Pieces

| Piece | Where | Does |
|---|---|---|
| Rust | `galaxy_update::android` (this crate, feature `android-jni`) | signature check, picks the APK, SHA-256 check. Exports 2 JNI functions. |
| Java | `android/java/com/galaxystudio/update/GalaxyUpdate.java` (copy into the app's `java/`) | HTTPS download, daily JobScheduler job, notification, PackageInstaller. Framework APIs only, Java 8, no AndroidX. Compile-checked against android-35. |

JNI (in `com.galaxystudio.update.GalaxyUpdate`):
- `static native String nativeCheck(String manifestPath, String sigPath, String app, String currentVersion, String base, String channel)`
  returns `""` (up to date), `"ERR\t<plain message>"`, or `"OK\t<version>\t<apk url>\t<sha256>\t<size>\t<notes>"`.
- `static native boolean nativeVerifyFile(String path, String sha256)`

## Add it to an app (≈ 10 lines)

1. `Cargo.toml` of the app's cdylib:
   `galaxy_update = { path = "../galaxy-update", default-features = false, features = ["android-jni"] }`
   and reference it once so the linker keeps the JNI symbols, e.g. in `android_main`:
   `let _ = galaxy_update::android::verify_file as fn(&str, &str) -> bool;`
   (no Windows code is compiled for Android; `egui` stays off unless you want the desktop card).
2. Copy `GalaxyUpdate.java` to `<app>/java/com/galaxystudio/update/`.
3. `AndroidManifest.xml`:
   ```xml
   <uses-permission android:name="android.permission.INTERNET"/>
   <uses-permission android:name="android.permission.REQUEST_INSTALL_PACKAGES"/>
   <uses-permission android:name="android.permission.RECEIVE_BOOT_COMPLETED"/>   <!-- keeps the daily job after a reboot -->
   <uses-permission android:name="android.permission.POST_NOTIFICATIONS"/>
   <application …>
     <meta-data android:name="com.galaxystudio.update.app" android:value="Link"/>        <!-- app id in the manifest -->
     <meta-data android:name="com.galaxystudio.update.lib" android:value="galaxylink"/>  <!-- the app's .so name -->
     <service android:name="com.galaxystudio.update.GalaxyUpdate$Job" android:permission="android.permission.BIND_JOB_SERVICE" android:exported="false"/>
     <activity android:name="com.galaxystudio.update.GalaxyUpdate$InstallActivity" android:theme="@android:style/Theme.Translucent.NoTitleBar" android:excludeFromRecents="true" android:exported="false"/>
     <receiver android:name="com.galaxystudio.update.GalaxyUpdate$InstallReceiver" android:exported="false"/>
   </application>
   ```
4. In the app's Java start-up (Activity `onCreate` or the Application): `GalaxyUpdate.schedule(this);`
5. Settings → "Check now" (on a background thread): `String msg = GalaxyUpdate.checkNow(ctx);` and show `msg`.
   Base URL / channel live in SharedPreferences `galaxy_update` (`base`, `channel`); defaults
   `https://updates.example.com/galaxy-studio/` and `stable`.
   Private downloads (since 1.3.0): offer a text field for the access code and call
   `GalaxyUpdate.AccessCode.set(ctx, typed)`; false means a typing mistake. It's stored encrypted (Keystore)
   and sent only to the base URL. `AccessCode.stored(ctx)` says whether there is one.
6. `apk.conf`: bump `VERSION_CODE` **and** `VERSION_NAME` for every release; `VERSION_NAME` is what's compared.

## Rules it follows
- No polling: one periodic JobScheduler job, only on **unmetered** networks and **while charging**.
- HTTPS only; the manifest must verify with the compiled-in key, the APK must match its SHA-256,
  otherwise it's thrown away.
- Never installs silently: the notification "Update ready – tap to install" opens a headless
  activity that hands the APK to PackageInstaller; Android shows its confirm screen. All suite APKs
  are signed with the same `galaxystudio.jks`, so the update installs over the old version.
- The user must allow "Install unknown apps" for the app once (Android asks on first install).

## Publishing an APK (on the laptop)
```
GalaxyUpdate --publish "C:\path\GalaxyLink.apk" --app Link --version 1.2.0 --package com.galaxystudio.link --version-code 12 --notes "Calendar sync"
```
A single `.apk` is detected as `--platform android`; it lands in `<folder>/stable/Link/1.2.0-android/`.

## Not tested here
Nothing on a device: the Java was only compile-checked, the Rust side is unit-tested
(`android_check` in tests/update.rs). JNI table indices used: NewStringUTF 167, GetStringUTFChars 169,
ReleaseStringUTFChars 170 (from jni.h).
