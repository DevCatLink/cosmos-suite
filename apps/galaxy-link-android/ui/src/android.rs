//! JNI for the UI process: calls into MainActivity.uiCall, plus the two native methods Java calls
//! here (nativeRefresh, ScanActivity.decode).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

use jni::objects::{GlobalRef, JByteBuffer, JClass, JObject, JString, JValue};
use jni::sys::{jint, jstring};
use jni::{JNIEnv, JavaVM};
use serde_json::Value;

static VM: OnceLock<JavaVM> = OnceLock::new();
static ACTIVITY: OnceLock<GlobalRef> = OnceLock::new();
static CTX: OnceLock<egui::Context> = OnceLock::new();
/// Set by Java when insets or permissions may have changed (resume, permission dialog).
pub static REFRESH: AtomicBool = AtomicBool::new(true);

pub fn init(app: &winit::platform::android::activity::AndroidApp) {
    let Ok(vm) = (unsafe { JavaVM::from_raw(app.vm_as_ptr() as *mut jni::sys::JavaVM) }) else { return };
    if let Ok(env) = vm.attach_current_thread_permanently() {
        let act = unsafe { JObject::from_raw(app.activity_as_ptr() as jni::sys::jobject) };
        if let Ok(g) = env.new_global_ref(&act) { let _ = ACTIVITY.set(g); }
    }
    let _ = VM.set(vm);
}

pub fn set_ctx(ctx: &egui::Context) { let _ = CTX.set(ctx.clone()); }

/// `MainActivity.uiCall(op, json)`; returns the parsed JSON answer or Null.
pub fn ui_call(op: &str, args: Value) -> Value {
    let (Some(vm), Some(act)) = (VM.get(), ACTIVITY.get()) else { return Value::Null };
    let Ok(mut env) = vm.attach_current_thread_permanently() else { return Value::Null };
    let r = (|| -> jni::errors::Result<Option<String>> {
        let jop = env.new_string(op)?;
        let jargs = env.new_string(args.to_string())?;
        let o = env.call_method(act.as_obj(), "uiCall", "(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
                                &[JValue::Object(&jop), JValue::Object(&jargs)])?.l()?;
        let out = if o.is_null() { None } else { Some(env.get_string(&JString::from(o))?.into()) };
        env.delete_local_ref(jop)?;
        env.delete_local_ref(jargs)?;
        Ok(out)
    })();
    match r {
        Ok(Some(s)) => serde_json::from_str(&s).unwrap_or(Value::Null),
        Ok(None) => Value::Null,
        Err(_) => {
            if env.exception_check().unwrap_or(false) { let _ = env.exception_clear(); }
            Value::Null
        }
    }
}

#[no_mangle]
pub extern "system" fn Java_com_galaxystudio_link_MainActivity_nativeRefresh(_env: JNIEnv, _cls: JClass) {
    REFRESH.store(true, Ordering::Release);
    if let Some(c) = CTX.get() { c.request_repaint(); }
}

/// QR decode of a camera luma plane (rqrr). Returns the text of the first code found, or null.
#[no_mangle]
pub extern "system" fn Java_com_galaxystudio_link_ScanActivity_decode(
    env: JNIEnv, _cls: JClass, buf: JByteBuffer, w: jint, h: jint, stride: jint,
) -> jstring {
    let (w, h, stride) = (w.max(0) as usize, h.max(0) as usize, stride.max(0) as usize);
    let (Ok(ptr), Ok(cap)) = (env.get_direct_buffer_address(&buf), env.get_direct_buffer_capacity(&buf)) else { return std::ptr::null_mut() };
    if w == 0 || h == 0 || stride < w || cap < stride * (h - 1) + w { return std::ptr::null_mut(); }
    let data = unsafe { std::slice::from_raw_parts(ptr, cap) };
    let mut img = rqrr::PreparedImage::prepare_from_greyscale(w, h, |x, y| data[y * stride + x]);
    for grid in img.detect_grids() {
        if let Ok((_, text)) = grid.decode() {
            return env.new_string(text).map(|s| s.into_raw()).unwrap_or(std::ptr::null_mut());
        }
    }
    std::ptr::null_mut()
}
