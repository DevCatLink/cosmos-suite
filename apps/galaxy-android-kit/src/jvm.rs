//! JNI: calls into `KitActivity` (`uiCall` / `uiBytes`) from any thread, and the two native methods
//! Java calls here (`nativeRefresh`, `nativeEvent`).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

use jni::objects::{GlobalRef, JByteArray, JClass, JObject, JString, JValue};
use jni::{JNIEnv, JavaVM};
use serde_json::{json, Value};

static VM: OnceLock<JavaVM> = OnceLock::new();
static ACTIVITY: OnceLock<GlobalRef> = OnceLock::new();
static CTX: OnceLock<egui::Context> = OnceLock::new();
/// Insets or permissions may have changed.
static REFRESH: AtomicBool = AtomicBool::new(true);
static EVENTS: Mutex<Vec<Value>> = Mutex::new(Vec::new());

/// System bars and cut-out, plus the keyboard (`ime`, measured from the window's bottom edge), in points.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Insets { pub top: f32, pub bottom: f32, pub left: f32, pub right: f32, pub ime: f32 }

pub(crate) fn init(app: &winit::platform::android::activity::AndroidApp) {
    let Ok(vm) = (unsafe { JavaVM::from_raw(app.vm_as_ptr() as *mut jni::sys::JavaVM) }) else { return };
    if let Ok(env) = vm.attach_current_thread_permanently() {
        let act = unsafe { JObject::from_raw(app.activity_as_ptr() as jni::sys::jobject) };
        if let Ok(g) = env.new_global_ref(&act) { let _ = ACTIVITY.set(g); }
    }
    let _ = VM.set(vm);
}

pub(crate) fn set_ctx(ctx: &egui::Context) { let _ = CTX.set(ctx.clone()); }

pub(crate) fn take_refresh() -> bool { REFRESH.swap(false, Ordering::AcqRel) }

pub(crate) fn take_events() -> Vec<Value> { std::mem::take(&mut *EVENTS.lock().unwrap_or_else(|e| e.into_inner())) }

pub(crate) fn insets(ppp: f32) -> Insets {
    let v = ui_call("insets", json!({}));
    let g = |k: &str| v[k].as_f64().unwrap_or(0.0) as f32 / ppp.max(0.1);
    Insets { top: g("top"), bottom: g("bottom"), left: g("left"), right: g("right"), ime: g("ime") }
}

/// Redraw soon. Safe from any thread; call it after a worker thread has a result.
pub fn repaint() { if let Some(c) = CTX.get() { c.request_repaint(); } }

/// Runs `f` with this thread attached. A Java exception is cleared and gives None.
fn with<T>(f: impl FnOnce(&mut JNIEnv, &JObject) -> jni::errors::Result<Option<T>>) -> Option<T> {
    let (vm, act) = (VM.get()?, ACTIVITY.get()?);
    let mut env = vm.attach_current_thread_permanently().ok()?;
    // Native threads never return to Java, so local references must be freed here, also after an error.
    let r = env.with_local_frame(8, |env| f(env, act.as_obj()));
    match r {
        Ok(v) => v,
        Err(_) => {
            if env.exception_check().unwrap_or(false) { let _ = env.exception_clear(); }
            None
        }
    }
}

/// `KitActivity.uiCall(op, json)`: the parsed JSON answer, or Null.
pub fn ui_call(op: &str, args: Value) -> Value {
    with(|env, act| {
        let (jop, jargs) = (env.new_string(op)?, env.new_string(args.to_string())?);
        let o = env.call_method(act, "uiCall", "(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
                                &[JValue::Object(&jop), JValue::Object(&jargs)])?.l()?;
        if o.is_null() { return Ok(None); }
        let s: String = env.get_string(&JString::from(o))?.into();
        Ok(Some(s))
    }).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or(Value::Null)
}

/// `KitActivity.uiBytes(op, json)`: binary answers (thumbnails, attachments).
pub fn ui_bytes(op: &str, args: Value) -> Option<Vec<u8>> {
    with(|env, act| {
        let (jop, jargs) = (env.new_string(op)?, env.new_string(args.to_string())?);
        let o = env.call_method(act, "uiBytes", "(Ljava/lang/String;Ljava/lang/String;)[B",
                                &[JValue::Object(&jop), JValue::Object(&jargs)])?.l()?;
        if o.is_null() { return Ok(None); }
        Ok(Some(env.convert_byte_array(JByteArray::from(o))?))
    })
}

#[no_mangle]
pub extern "system" fn Java_com_galaxystudio_kit_KitActivity_nativeRefresh(_env: JNIEnv, _cls: JClass) {
    REFRESH.store(true, Ordering::Release);
    repaint();
}

#[no_mangle]
pub extern "system" fn Java_com_galaxystudio_kit_KitActivity_nativeEvent(mut env: JNIEnv, _cls: JClass, s: JString) {
    let Ok(s) = env.get_string(&s) else { return };
    let s: String = s.into();
    if let Ok(v) = serde_json::from_str::<Value>(&s) {
        EVENTS.lock().unwrap_or_else(|e| e.into_inner()).push(v);
        repaint();
    }
}
