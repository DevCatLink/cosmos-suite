//! Minimal logcat logger (tag "GalaxyLink"); avoids pulling a logging framework into the service.
//! Off Android (host unit tests) it writes to stderr.

#[cfg(target_os = "android")]
pub fn write(prio: i32, msg: &str) {
    extern "C" {
        fn __android_log_write(prio: i32, tag: *const libc::c_char, text: *const libc::c_char) -> i32;
    }
    if let Ok(text) = std::ffi::CString::new(msg.replace('\0', " ")) {
        unsafe { __android_log_write(prio, c"GalaxyLink".as_ptr(), text.as_ptr()) };
    }
}

#[cfg(not(target_os = "android"))]
pub fn write(prio: i32, msg: &str) { eprintln!("[{prio}] {msg}"); }

macro_rules! log_info { ($($a:tt)*) => { $crate::log::write(4, &format!($($a)*)) } }
macro_rules! log_warn { ($($a:tt)*) => { $crate::log::write(5, &format!($($a)*)) } }
pub(crate) use {log_info, log_warn};
