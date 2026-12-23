//! liblinkcore.so: the Cosmos Link service core (see engine.rs). JNI entry points for
//! `com.galaxystudio.link.Native`. The UI process never loads this library.

mod log;
mod cal;
mod engine;
mod files;
mod jvm;
#[cfg(test)]
mod laptop_sim;
mod link;
mod net;
mod notif;
mod relay;
mod store;

use std::sync::atomic::Ordering;
use std::sync::Mutex;
use std::thread::JoinHandle;

use jni::objects::{JByteArray, JClass, JString};
use jni::sys::{jboolean, JNI_FALSE, JNI_TRUE};
use jni::JNIEnv;

use crate::engine::{post, Ev, RUNNING};

static CORE_THREAD: Mutex<Option<JoinHandle<()>>> = Mutex::new(None);

/// `static native boolean init(String filesDir, String deviceName, String model, String appVersion)`
/// Starts the core thread (once; later calls while it runs are no-ops).
#[no_mangle]
pub extern "system" fn Java_com_galaxystudio_link_Native_init(
    mut env: JNIEnv, _cls: JClass, dir: JString, name: JString, model: JString, app_v: JString,
) -> jboolean {
    if let Err(e) = jvm::init(&mut env) { crate::log::log_warn!("jvm init: {e}"); return JNI_FALSE; }
    let mut thread = CORE_THREAD.lock().unwrap();
    // A core that is still shutting down (service stopped and started again quickly): let it finish.
    if engine::QUITTING.load(Ordering::Acquire) {
        if let Some(t) = thread.take() { let _ = t.join(); }
    }
    if RUNNING.swap(true, Ordering::AcqRel) { return JNI_TRUE; }
    let dir = jvm::jstring(&mut env, &dir);
    let (name, model, app_v) = (jvm::jstring(&mut env, &name), jvm::jstring(&mut env, &model), jvm::jstring(&mut env, &app_v));
    let core = match engine::Core::new(std::path::Path::new(&dir), name, model, app_v) {
        Ok(c) => c,
        Err(e) => { crate::log::log_warn!("core init: {e}"); RUNNING.store(false, Ordering::Release); return JNI_FALSE; }
    };
    let spawned = std::thread::Builder::new().name("link-core".into()).spawn(move || {
        core.run();
        RUNNING.store(false, Ordering::Release);
        engine::QUITTING.store(false, Ordering::Release);
    });
    match spawned {
        Ok(t) => { *thread = Some(t); JNI_TRUE }
        Err(_) => { RUNNING.store(false, Ordering::Release); JNI_FALSE }
    }
}

/// `static native void cmd(String json)`: a `linkshared::Cmd`.
#[no_mangle]
pub extern "system" fn Java_com_galaxystudio_link_Native_cmd(mut env: JNIEnv, _cls: JClass, json: JString) {
    let s = jvm::jstring(&mut env, &json);
    match serde_json::from_str::<linkshared::Cmd>(&s) {
        Ok(c) => post(Ev::Cmd(c)),
        Err(e) => crate::log::log_warn!("Native.cmd: {e}: {s}"),
    }
}

/// `static native void notif(String json, byte[] iconPng)`: a posted notification (icon may be null).
#[no_mangle]
pub extern "system" fn Java_com_galaxystudio_link_Native_notif(mut env: JNIEnv, _cls: JClass, json: JString, icon: JByteArray) {
    let s = jvm::jstring(&mut env, &json);
    let icon = if icon.is_null() { None } else { env.convert_byte_array(&icon).ok().filter(|b| !b.is_empty()) };
    match serde_json::from_str::<notif::NotifIn>(&s) {
        Ok(n) => post(Ev::Notif(n, icon)),
        Err(e) => crate::log::log_warn!("Native.notif: {e}"),
    }
}

/// `static native boolean running()`
#[no_mangle]
pub extern "system" fn Java_com_galaxystudio_link_Native_running(_env: JNIEnv, _cls: JClass) -> jboolean {
    if RUNNING.load(Ordering::Acquire) { JNI_TRUE } else { JNI_FALSE }
}
