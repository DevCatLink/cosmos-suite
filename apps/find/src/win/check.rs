//! The list holds the names of everyone's files. An answer may only have those that the person asking
//! could see in Explorer too, so each folder is opened in their name first.

use std::collections::HashMap;
use std::ffi::c_void;
use std::fs::{File, OpenOptions};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;

use windows::Win32::Foundation::HANDLE;
use windows::Win32::Security::RevertToSelf;
use windows::Win32::System::Pipes::ImpersonateNamedPipeClient;

/// While this exists, the thread acts as the person at the other end of the pipe.
pub struct Acting(());

impl Acting {
    pub fn new(pipe: HANDLE) -> windows::core::Result<Acting> { unsafe { ImpersonateNamedPipeClient(pipe)?; } Ok(Acting(())) }
}
impl Drop for Acting {
    // going on with the wrong rights would be worse than ending; Windows starts the service again
    fn drop(&mut self) { if unsafe { RevertToSelf() }.is_err() { std::process::abort(); } }
}

/// The root folder of a drive, opened by the service itself. Folders are opened starting from it: a path
/// with a drive letter could be bent by the person asking, because everyone may redefine letters for
/// themselves.
pub struct Root { dir: File, seen: HashMap<u32, bool> }

#[repr(C)]
struct UnicodeString { len: u16, max: u16, text: *const u16 }
#[repr(C)]
struct ObjectAttributes { len: u32, root: *mut c_void, name: *const UnicodeString, attrs: u32, sd: *const c_void, qos: *const c_void }

#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtCreateFile(h: *mut *mut c_void, access: u32, oa: *const ObjectAttributes, io: *mut [usize; 2], size: *const i64, attrs: u32, share: u32, disposition: u32, options: u32, ea: *const c_void, ea_len: u32) -> i32;
    fn NtClose(h: *mut c_void) -> i32;
}

impl Root {
    pub fn open(letter: char) -> std::io::Result<Root> {
        const BACKUP_SEMANTICS: u32 = 0x0200_0000;
        let dir = OpenOptions::new().access_mode(0x0010_0080).share_mode(7).custom_flags(BACKUP_SEMANTICS).open(format!(r"\\.\{letter}:\"))?;
        Ok(Root { dir, seen: HashMap::new() })
    }

    /// May the person asking list this folder? `path` is below the root, "" is the root.
    pub fn may_list(&mut self, _: &Acting, rec: u32, path: &str) -> bool {
        if let Some(&b) = self.seen.get(&rec) { return b; }
        let text: Vec<u16> = path.encode_utf16().collect();
        let bytes = text.len() * 2;
        let ok = bytes < u16::MAX as usize && {
            let name = UnicodeString { len: bytes as u16, max: bytes as u16, text: text.as_ptr() };
            let oa = ObjectAttributes { len: size_of::<ObjectAttributes>() as u32, root: self.dir.as_raw_handle(), name: &name, attrs: 0x40, sd: std::ptr::null(), qos: std::ptr::null() };
            let (mut h, mut io) = (std::ptr::null_mut(), [0usize; 2]);
            // FILE_LIST_DIRECTORY | SYNCHRONIZE; open existing; directory, synchronous
            let r = unsafe { NtCreateFile(&mut h, 0x0010_0001, &oa, &mut io, std::ptr::null(), 0, 7, 1, 0x21, std::ptr::null(), 0) };
            if r >= 0 { unsafe { NtClose(h); } }
            r >= 0
        };
        self.seen.insert(rec, ok);
        ok
    }
}
