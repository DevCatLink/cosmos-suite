//! Windows file / folder pickers (IFileOpenDialog).

use std::path::PathBuf;

use windows::core::HSTRING;
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_INPROC_SERVER};
use windows::Win32::UI::Shell::*;

fn run(owner: Option<HWND>, folders: bool, title: &str) -> Vec<PathBuf> {
    unsafe {
        let Ok(d): windows::core::Result<IFileOpenDialog> = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER) else { return vec![] };
        let mut opts = d.GetOptions().unwrap_or_default() | FOS_FORCEFILESYSTEM;
        opts |= if folders { FOS_PICKFOLDERS } else { FOS_ALLOWMULTISELECT | FOS_FILEMUSTEXIST };
        let _ = d.SetOptions(opts);
        let _ = d.SetTitle(&HSTRING::from(title));
        if d.Show(owner).is_err() { return vec![]; }
        let Ok(items) = d.GetResults() else { return vec![] };
        let n = items.GetCount().unwrap_or(0);
        let mut out = vec![];
        for i in 0..n {
            if let Ok(it) = items.GetItemAt(i) {
                if let Ok(p) = it.GetDisplayName(SIGDN_FILESYSPATH) {
                    if let Ok(s) = p.to_string() { out.push(PathBuf::from(s)); }
                    CoTaskMemFree(Some(p.0 as _));
                }
            }
        }
        out
    }
}

pub fn pick_files(owner: Option<HWND>) -> Vec<PathBuf> { run(owner, false, "Send with Cosmos Share") }

pub fn pick_folder(owner: Option<HWND>, title: &str) -> Option<PathBuf> { run(owner, true, title).into_iter().next() }
