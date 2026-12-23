//! libgalaxymail.so: Cosmos Mail for the phone (NativeActivity + egui/glow) in the ":ui" process.
//! IMAP IDLE runs only while it's on screen; the background check is MailJobService + libmailjob.

mod app;
mod compose;
mod reader;
mod setup;
mod worker;

#[no_mangle]
fn android_main(app: winit::platform::android::activity::AndroidApp) {
    galaxykit::run(app, "Cosmos Mail", |_ctx, files| app::App::new(files));
}
