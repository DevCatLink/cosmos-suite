//! Calls from Rust into the Java glue. Everything goes through one static method,
//! `com.galaxystudio.link.Bridge.call(String op, String json) -> String`, so the JNI surface
//! is a single, easy-to-audit signature; the Java side dispatches on `op`.

use std::sync::OnceLock;

use jni::objects::{GlobalRef, JClass, JString, JValue};
use jni::JavaVM;
use serde_json::Value;

static VM: OnceLock<JavaVM> = OnceLock::new();
static BRIDGE: OnceLock<GlobalRef> = OnceLock::new();

/// Called from `Native.init` on a Java thread: that thread's class loader can see our classes
/// (a native thread's FindClass would only see the system classes).
pub fn init(env: &mut jni::JNIEnv) -> jni::errors::Result<()> {
    if VM.get().is_none() {
        let _ = VM.set(env.get_java_vm()?);
    }
    if BRIDGE.get().is_none() {
        let cls: JClass = env.find_class("com/galaxystudio/link/Bridge")?;
        let _ = BRIDGE.set(env.new_global_ref(cls)?);
    }
    Ok(())
}

/// Invoke `Bridge.call(op, json)`. Returns the JSON answer (`Value::Null` if none or on error).
pub fn call(op: &str, args: &Value) -> Value {
    let (Some(vm), Some(cls)) = (VM.get(), BRIDGE.get()) else { return Value::Null };
    let mut env = match vm.attach_current_thread_as_daemon() { Ok(e) => e, Err(_) => return Value::Null };
    let res = (|| -> jni::errors::Result<Option<String>> {
        let jop = env.new_string(op)?;
        let jargs = env.new_string(args.to_string())?;
        let cls: &JClass = cls.as_obj().into();
        let r = env.call_static_method(
            cls, "call", "(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
            &[JValue::Object(&jop), JValue::Object(&jargs)],
        )?.l()?;
        let out = if r.is_null() { None } else {
            let s: String = env.get_string(&JString::from(r))?.into();
            Some(s)
        };
        env.delete_local_ref(jop)?;
        env.delete_local_ref(jargs)?;
        Ok(out)
    })();
    match res {
        Ok(Some(s)) => serde_json::from_str(&s).unwrap_or(Value::Null),
        Ok(None) => Value::Null,
        Err(e) => {
            if env.exception_check().unwrap_or(false) { let _ = env.exception_describe(); let _ = env.exception_clear(); }
            crate::log::log_warn!("Bridge.call({op}) failed: {e}");
            Value::Null
        }
    }
}

/// Fire-and-forget convenience.
pub fn tell(op: &str, args: Value) { let _ = call(op, &args); }

pub fn jstring(env: &mut jni::JNIEnv, s: &JString) -> String {
    env.get_string(s).map(Into::into).unwrap_or_default()
}
