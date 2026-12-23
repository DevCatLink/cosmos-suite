//! The few calls into Java (static methods of DisplayActivity) and the one call back
//! (`nativeText`), with raw JNI: no Java-side work besides the glue class.

use std::ffi::CString;
use std::sync::Mutex;

use jni_sys::*;

static TEXT: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// A Java string, read as UTF-16: JNI's own "UTF-8" writes emoji in a form that isn't UTF-8.
unsafe fn string(env: *mut JNIEnv, s: jstring) -> Option<String> {
    if s.is_null() { return None; }
    let n = ((**env).v1_1.GetStringLength)(env, s);
    let p = ((**env).v1_1.GetStringChars)(env, s, std::ptr::null_mut());
    if p.is_null() { return None; }
    let t = String::from_utf16_lossy(std::slice::from_raw_parts(p, n as usize));
    ((**env).v1_1.ReleaseStringChars)(env, s, p);
    Some(t)
}

/// Soft-keyboard text that arrived without a key code (Java `dispatchKeyEvent` ACTION_MULTIPLE).
#[no_mangle]
pub extern "system" fn Java_com_galaxystudio_display_DisplayActivity_nativeText(env: *mut JNIEnv, _cls: jclass, s: jstring) {
    let Some(t) = (unsafe { string(env, s) }) else { return };
    TEXT.lock().unwrap().push(t);
    crate::wake();
}

pub fn take_text() -> Vec<String> { std::mem::take(&mut *TEXT.lock().unwrap()) }

/// Runs `f` with an attached JNIEnv and the DisplayActivity class.
fn with_class<R>(app: &android_activity::AndroidApp, f: impl FnOnce(*mut JNIEnv, jclass) -> R) -> Option<R> {
    unsafe {
        let vm = app.vm_as_ptr() as *mut JavaVM;
        let act = app.activity_as_ptr() as jobject;
        if vm.is_null() || act.is_null() { return None; }
        let mut env: *mut JNIEnv = std::ptr::null_mut();
        if ((**vm).v1_1.AttachCurrentThread)(vm, &mut env as *mut *mut JNIEnv as *mut *mut std::ffi::c_void, std::ptr::null_mut()) != JNI_OK { return None; }
        let cls = ((**env).v1_1.GetObjectClass)(env, act);
        if cls.is_null() { return None; }
        let r = f(env, cls);
        if ((**env).v1_2.ExceptionCheck)(env) == JNI_TRUE { ((**env).v1_1.ExceptionClear)(env); }
        ((**env).v1_1.DeleteLocalRef)(env, cls);
        Some(r)
    }
}

fn method(env: *mut JNIEnv, cls: jclass, name: &str, sig: &str) -> Option<jmethodID> {
    let (n, s) = (CString::new(name).ok()?, CString::new(sig).ok()?);
    let m = unsafe { ((**env).v1_1.GetStaticMethodID)(env, cls, n.as_ptr(), s.as_ptr()) };
    if m.is_null() { unsafe { ((**env).v1_1.ExceptionClear)(env); } None } else { Some(m) }
}

/// 0 = sensor, 1 = landscape, 2 = portrait.
pub fn set_orientation(app: &android_activity::AndroidApp, mode: i32) {
    with_class(app, |env, cls| unsafe {
        if let Some(m) = method(env, cls, "setOrientation", "(I)V") { ((**env).v1_1.CallStaticVoidMethod)(env, cls, m, mode as jint); }
    });
}

/// Announce this tablet to Windows as a wireless display ("name|port|guid"), or stop with "".
pub fn announce(app: &android_activity::AndroidApp, what: &str) {
    let utf16: Vec<u16> = what.encode_utf16().collect();
    with_class(app, |env, cls| unsafe {
        let Some(m) = method(env, cls, "announce", "(Ljava/lang/String;)V") else { return };
        let s = ((**env).v1_1.NewString)(env, utf16.as_ptr(), utf16.len() as jsize);
        if s.is_null() { return; }
        ((**env).v1_1.CallStaticVoidMethodA)(env, cls, m, [jvalue { l: s }].as_ptr());
        ((**env).v1_1.DeleteLocalRef)(env, s);
    });
}

pub fn pss_kb(app: &android_activity::AndroidApp) -> i32 {
    with_class(app, |env, cls| unsafe {
        method(env, cls, "pssKb", "()I").map(|m| ((**env).v1_1.CallStaticIntMethod)(env, cls, m)).unwrap_or(0)
    }).unwrap_or(0)
}

fn static_string(app: &android_activity::AndroidApp, name: &str) -> Option<String> {
    with_class(app, |env, cls| unsafe {
        let m = method(env, cls, name, "()Ljava/lang/String;")?;
        let s = ((**env).v1_1.CallStaticObjectMethod)(env, cls, m) as jstring;
        let out = string(env, s);
        if !s.is_null() { ((**env).v1_1.DeleteLocalRef)(env, s); }
        out
    }).flatten()
}

/// The `galaxydisplay://pair?…` link the app was opened with (taken once).
pub fn take_intent_uri(app: &android_activity::AndroidApp) -> Option<String> { static_string(app, "takeIntentUri") }

pub fn model(app: &android_activity::AndroidApp) -> String { static_string(app, "model").unwrap_or_else(|| "Galaxy Tab".into()) }
