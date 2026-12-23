//! libgalaxylink.so: the Cosmos Link UI (NativeActivity + egui/glow) in the ":ui" process.
//! It holds no connection itself: it renders the core's state (local socket) and sends commands.
//! Redraws only on input or when the core pushes a new state; nothing animates while idle.

mod android;
mod app;
mod client;
mod icons;
mod theme;

use winit::platform::android::activity::AndroidApp;

#[no_mangle]
fn android_main(app: AndroidApp) {
    android::init(&app);
    let files = app.internal_data_path().unwrap_or_else(|| "/data/data/com.galaxystudio.link/files".into());
    let opts = eframe::NativeOptions { android_app: Some(app), ..Default::default() };
    let _ = eframe::run_native("Cosmos Link", opts, Box::new(move |cc| {
        theme::fonts(&cc.egui_ctx);
        theme::apply(&cc.egui_ctx);
        android::set_ctx(&cc.egui_ctx);
        let client = client::Client::start(files, cc.egui_ctx.clone());
        Ok(Box::new(app::App::new(client)))
    }));
}
