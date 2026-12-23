//! libgalaxygallery.so: Cosmos Gallery for the phone (NativeActivity + egui/glow) in the ":ui"
//! process. Nothing runs when the app is closed; redraws only on input, new thumbnails or
//! MediaStore changes.

mod app;
mod media;
mod thumbs;
mod viewer;

#[no_mangle]
fn android_main(app: winit::platform::android::activity::AndroidApp) {
    galaxykit::run(app, "Cosmos Gallery", |_ctx, files| app::App::new(files));
}
