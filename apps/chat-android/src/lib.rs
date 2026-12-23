//! libgalaxychat.so: Cosmos AI's home screen (NativeActivity + egui/glow, ":ui" process).
//! The claude.ai pages themselves run in per-account Java processes (AccountActivity).

mod app;

#[no_mangle]
fn android_main(app: winit::platform::android::activity::AndroidApp) {
    galaxykit::run(app, "Cosmos AI", |_ctx, files| app::App::new(files));
}
