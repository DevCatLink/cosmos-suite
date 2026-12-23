//! libmailjob.so: JNI for MailJobService. One call per job run: sign in to each account's inbox,
//! fetch new headers into the shared cache and return the unread ones for notifications.

use jni::objects::{JClass, JString};
use jni::sys::jstring;
use jni::JNIEnv;
use mailengine::store::Store;
use serde_json::{json, Value};

#[no_mangle]
pub extern "system" fn Java_com_galaxystudio_mail_MailJob_nativeCheck(
    mut env: JNIEnv, _cls: JClass, files: JString, secrets: JString,
) -> jstring {
    let files: String = env.get_string(&files).map(Into::into).unwrap_or_default();
    let secrets: Value = env.get_string(&secrets).ok().and_then(|s| serde_json::from_str(&String::from(s)).ok()).unwrap_or(Value::Null);
    let store = Store::new(std::path::Path::new(&files));
    let mut out = Vec::new();
    for a in store.accounts().into_iter().filter(|a| a.enabled && a.notify) {
        let Some(pw) = secrets[&a.id].as_str() else { continue };
        // errors are quiet here: the app shows them next time it's opened
        if let Ok(new) = mailengine::sync::check_inbox(&store, &a, pw) {
            for h in new.iter().take(10) {
                out.push(json!({ "acct": a.id, "email": a.email, "folder": "INBOX", "uid": h.uid,
                                 "from": h.sender(), "subject": h.subject, "date": h.date }));
            }
        }
    }
    env.new_string(Value::Array(out).to_string()).map(|s| s.into_raw()).unwrap_or(std::ptr::null_mut())
}
