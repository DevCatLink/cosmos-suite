//! File operations through Windows' own engine (IFileOperation): the same progress window,
//! conflict dialog ("Replace or skip"), Recycle Bin behaviour and Explorer undo record as File
//! Explorer. Each operation runs on its own STA thread so the window never blocks; a progress sink
//! reports exactly which items were created where, which our own Undo/Redo needs.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::*;
use windows::core::{HRESULT, HSTRING, PCWSTR, Ref, implement};

#[derive(Clone, Debug)]
pub enum Kind {
    Copy { src: Vec<PathBuf>, dst: PathBuf },
    Move { src: Vec<PathBuf>, dst: PathBuf },
    /// Each item to an exact path (Undo of a move, Redo of a copy).
    MoveTo { pairs: Vec<(PathBuf, PathBuf)> },
    CopyTo { pairs: Vec<(PathBuf, PathBuf)> },
    Recycle { paths: Vec<PathBuf> },
    DeletePermanent { paths: Vec<PathBuf> },
    Rename { path: PathBuf, new_name: String },
    /// Several at once, all or nothing (fs/batch.rs, not Windows' engine: it can't swap names).
    RenameAll { pairs: Vec<(PathBuf, PathBuf)> },
    NewFolder { dir: PathBuf, name: String },
    /// A shortcut in `dst` to each of them.
    Shortcuts { src: Vec<PathBuf>, dst: PathBuf },
    /// Recycle Bin items back to where they came from: ($R path, original path).
    Restore { items: Vec<(PathBuf, PathBuf)> },
    /// Everything in the Recycle Bin (Windows asks first).
    EmptyBin,
}

impl Kind {
    pub fn verb(&self) -> &'static str {
        match self {
            Kind::Copy { .. } | Kind::CopyTo { .. } => "Copy",
            Kind::Move { .. } | Kind::MoveTo { .. } => "Move",
            Kind::Recycle { .. } => "Delete",
            Kind::DeletePermanent { .. } => "Permanent delete",
            Kind::Rename { .. } | Kind::RenameAll { .. } => "Rename",
            Kind::NewFolder { .. } => "New folder",
            Kind::Shortcuts { .. } => "Creating the shortcut",
            Kind::Restore { .. } => "Restore",
            Kind::EmptyBin => "Emptying the Recycle Bin",
        }
    }
}

/// Why the operation ran: a user action (`Drag` = by drag & drop, which offers an Undo toast), or
/// our own Undo / Redo of an earlier one.
#[derive(Clone, Debug)]
pub enum Tag { User, Drag, Undo(crate::app::UndoRec), Redo }

pub struct Done {
    pub kind: Kind,
    pub tag: Tag,
    /// (source, result) for renames, moves, copies. Only what was asked for, not every file in a folder.
    pub pairs: Vec<(PathBuf, PathBuf)>,
    /// The part of it that Undo may touch: `pairs` without anything that replaced a file or went
    /// into a folder that was already there. Undoing those would take the user's own files along.
    pub undoable: Vec<(PathBuf, PathBuf)>,
    /// New folders / files created.
    pub created: Vec<PathBuf>,
    /// Items deleted or recycled.
    pub deleted: Vec<PathBuf>,
    pub aborted: bool,
    pub error: Option<String>,
    /// System time (FILETIME) when it started: finds our own deletions in the Recycle Bin.
    pub started_ft: u64,
}

#[derive(Default)]
struct Log {
    pairs: Vec<(PathBuf, PathBuf)>,
    created: Vec<PathBuf>,
    deleted: Vec<PathBuf>,
    /// Targets (lower case) that existed before Windows got to them.
    taken: HashSet<String>,
}

#[implement(IFileOperationProgressSink)]
struct Sink(Arc<Mutex<Log>>);

fn path_of(i: &Ref<IShellItem>) -> Option<PathBuf> {
    let item = i.as_ref()?;
    unsafe {
        let s = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let r = s.to_string().ok();
        CoTaskMemFree(Some(s.0 as _));
        r.map(PathBuf::from)
    }
}

/// Did Windows really do it? "Skip" in its conflict dialog is reported as a success too.
fn done(hr: HRESULT) -> bool {
    const USER_IGNORED: i32 = 0x0027_0005; // COPYENGINE_S_USER_IGNORED
    hr.is_ok() && hr.0 != USER_IGNORED
}

fn lower(p: &Path) -> String { p.to_string_lossy().to_lowercase() }

impl Sink {
    /// About to copy or move `item` into `dir`: is something there already?
    fn before(&self, item: &Ref<IShellItem>, dir: &Ref<IShellItem>, name: &PCWSTR) {
        let Some(dir) = path_of(dir) else { return };
        let name = if name.is_null() { None } else { unsafe { name.to_string() }.ok().filter(|n| !n.is_empty()) };
        let Some(name) = name.or_else(|| Some(path_of(item)?.file_name()?.to_string_lossy().into_owned())) else { return };
        let to = dir.join(name);
        if std::fs::symlink_metadata(&to).is_ok() { self.0.lock().unwrap().taken.insert(lower(&to)); }
    }

    fn after(&self, item: &Ref<IShellItem>, hr: HRESULT, new: &Ref<IShellItem>) {
        if done(hr) { if let (Some(a), Some(b)) = (path_of(item), path_of(new)) { self.0.lock().unwrap().pairs.push((a, b)); } }
    }
}

/// `pairs` without what lies inside another pair's folder (that one brings it along).
fn tops(pairs: &[(PathBuf, PathBuf)]) -> Vec<(PathBuf, PathBuf)> {
    let all: HashSet<String> = pairs.iter().map(|p| lower(&p.1)).collect();
    pairs.iter().filter(|p| !p.1.ancestors().skip(1).any(|a| all.contains(&lower(a)))).cloned().collect()
}

/// The pairs that made something new, see `Done::undoable`.
fn undoable(pairs: &[(PathBuf, PathBuf)], taken: &HashSet<String>) -> Vec<(PathBuf, PathBuf)> {
    let new: Vec<_> = pairs.iter().filter(|p| !taken.contains(&lower(&p.1))).cloned().collect();
    tops(&new)
}

impl IFileOperationProgressSink_Impl for Sink_Impl {
    fn StartOperations(&self) -> windows::core::Result<()> { Ok(()) }
    fn FinishOperations(&self, _: HRESULT) -> windows::core::Result<()> { Ok(()) }
    fn PreRenameItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> windows::core::Result<()> { Ok(()) }
    fn PostRenameItem(&self, _: u32, item: Ref<IShellItem>, _: &PCWSTR, hr: HRESULT, new: Ref<IShellItem>) -> windows::core::Result<()> {
        self.after(&item, hr, &new);
        Ok(())
    }
    fn PreMoveItem(&self, _: u32, item: Ref<IShellItem>, dir: Ref<IShellItem>, name: &PCWSTR) -> windows::core::Result<()> { self.before(&item, &dir, name); Ok(()) }
    fn PostMoveItem(&self, _: u32, item: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR, hr: HRESULT, new: Ref<IShellItem>) -> windows::core::Result<()> {
        self.after(&item, hr, &new);
        Ok(())
    }
    fn PreCopyItem(&self, _: u32, item: Ref<IShellItem>, dir: Ref<IShellItem>, name: &PCWSTR) -> windows::core::Result<()> { self.before(&item, &dir, name); Ok(()) }
    fn PostCopyItem(&self, _: u32, item: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR, hr: HRESULT, new: Ref<IShellItem>) -> windows::core::Result<()> {
        self.after(&item, hr, &new);
        Ok(())
    }
    fn PreDeleteItem(&self, _: u32, _: Ref<IShellItem>) -> windows::core::Result<()> { Ok(()) }
    fn PostDeleteItem(&self, _: u32, item: Ref<IShellItem>, hr: HRESULT, _: Ref<IShellItem>) -> windows::core::Result<()> {
        if done(hr) { if let Some(a) = path_of(&item) { self.0.lock().unwrap().deleted.push(a); } }
        Ok(())
    }
    fn PreNewItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> windows::core::Result<()> { Ok(()) }
    fn PostNewItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR, _: &PCWSTR, _: u32, hr: HRESULT, new: Ref<IShellItem>) -> windows::core::Result<()> {
        if done(hr) { if let Some(a) = path_of(&new) { self.0.lock().unwrap().created.push(a); } }
        Ok(())
    }
    fn UpdateProgress(&self, _: u32, _: u32) -> windows::core::Result<()> { Ok(()) }
    fn ResetTimer(&self) -> windows::core::Result<()> { Ok(()) }
    fn PauseTimer(&self) -> windows::core::Result<()> { Ok(()) }
    fn ResumeTimer(&self) -> windows::core::Result<()> { Ok(()) }
}

pub struct Ops { tx: Sender<Done>, rx: Receiver<Done>, pub running: usize }

impl Ops {
    pub fn new() -> Ops { let (tx, rx) = channel(); Ops { tx, rx, running: 0 } }

    pub fn start(&mut self, hwnd: HWND, kind: Kind, tag: Tag) {
        let tx = self.tx.clone();
        let h = hwnd.0 as isize;
        self.running += 1;
        let (failed, kind2, tag2) = (self.tx.clone(), kind.clone(), tag.clone());
        let thread = std::thread::Builder::new().name("fileop".into()).spawn(move || {
            unsafe { let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED); }
            let started_ft = now_ft();
            let log = Arc::new(Mutex::new(Log::default()));
            let r = { let _free = crate::fs::size::Pause::new(); run(HWND(h as _), &kind, &log) };
            let l = std::mem::take(&mut *log.lock().unwrap());
            let (aborted, error) = match r { Ok(a) => (a, None), Err(e) => (false, Some(e)) };
            // Restore: the $I headers of restored items are no longer needed
            if let Kind::Restore { items } = &kind {
                for (r_path, _) in items {
                    if l.pairs.iter().any(|(a, _)| lower(a) == lower(r_path)) { if let Some(i) = super::recycle::i_of(r_path) { let _ = std::fs::remove_file(i); } }
                }
            }
            if let Kind::DeletePermanent { paths } = &kind {
                for p in paths { if l.deleted.iter().any(|d| lower(d) == lower(p)) { if let Some(i) = super::recycle::i_of(p) { let _ = std::fs::remove_file(i); } } }
            }
            let _ = tx.send(Done { kind, tag, undoable: undoable(&l.pairs, &l.taken), pairs: tops(&l.pairs), created: l.created, deleted: l.deleted, aborted, error, started_ft });
            unsafe { CoUninitialize(); }
            crate::wake();
        });
        if let Err(e) = thread {
            let _ = failed.send(Done { kind: kind2, tag: tag2, pairs: Vec::new(), undoable: Vec::new(), created: Vec::new(), deleted: Vec::new(), aborted: false, error: Some(e.to_string()), started_ft: 0 });
            crate::wake();
        }
    }

    pub fn poll(&mut self) -> Vec<Done> {
        let v: Vec<Done> = self.rx.try_iter().collect();
        self.running = self.running.saturating_sub(v.len());
        v
    }
}

pub fn now_ft() -> u64 {
    let ft = unsafe { windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime() };
    (ft.dwHighDateTime as u64) << 32 | ft.dwLowDateTime as u64
}

fn item(p: &Path) -> Result<IShellItem, String> {
    super::shell_item(p).ok_or_else(|| format!("{} can't be found.", p.display()))
}

/// Is `a` directly in the folder `b`?
pub fn same_dir(a: &Path, b: &Path) -> bool { a.parent().is_some_and(|p| p.as_os_str().eq_ignore_ascii_case(b.as_os_str())) }

/// Ok(aborted by the user?) / Err(message).
fn run(hwnd: HWND, kind: &Kind, log: &Arc<Mutex<Log>>) -> Result<bool, String> {
    let err = |e: windows::core::Error| e.message().to_string();
    if let Kind::EmptyBin = kind { return super::recycle::empty(hwnd); }
    if let Kind::RenameAll { pairs } = kind {
        crate::fs::batch::rename_all(pairs)?;
        log.lock().unwrap().pairs = pairs.clone();
        return Ok(false);
    }
    if let Kind::Shortcuts { src, dst } = kind {
        for s in src { let made = super::extra::create_shortcut(s, dst)?; log.lock().unwrap().created.push(made); }
        return Ok(false);
    }
    // cut and pasted into the same folder: nothing to do, and Windows calls an empty job an error
    if let Kind::Move { src, dst } = kind && src.iter().all(|s| same_dir(s, dst)) { return Ok(false); }
    unsafe {
        let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL).map_err(err)?;
        let _ = op.SetOwnerWindow(hwnd);
        let sink: IFileOperationProgressSink = Sink(log.clone()).into();
        let cookie = op.Advise(&sink).map_err(err)?;
        let base = FOF_ALLOWUNDO.0 | FOF_NOCONFIRMMKDIR.0 | FOFX_ADDUNDORECORD.0;
        let mut flags = base;
        match kind {
            Kind::Copy { src, dst } => {
                if src.iter().any(|s| same_dir(s, dst)) { flags |= FOF_RENAMEONCOLLISION.0; }
                let d = item(dst)?;
                for s in src { op.CopyItem(&item(s)?, &d, PCWSTR::null(), None).map_err(err)?; }
            }
            Kind::Move { src, dst } => {
                let d = item(dst)?;
                for s in src { if !same_dir(s, dst) { op.MoveItem(&item(s)?, &d, PCWSTR::null(), None).map_err(err)?; } }
            }
            Kind::MoveTo { pairs } | Kind::CopyTo { pairs } => {
                for (from, to) in pairs {
                    let Some(dir) = to.parent() else { continue };
                    let _ = std::fs::create_dir_all(dir);
                    let name = HSTRING::from(to.file_name().unwrap_or_default());
                    if matches!(kind, Kind::MoveTo { .. }) { op.MoveItem(&item(from)?, &item(dir)?, &name, None).map_err(err)?; }
                    else { op.CopyItem(&item(from)?, &item(dir)?, &name, None).map_err(err)?; }
                }
            }
            Kind::Recycle { paths } => {
                flags = FOF_ALLOWUNDO.0 | FOF_NOCONFIRMATION.0 | FOF_WANTNUKEWARNING.0 | FOFX_RECYCLEONDELETE.0 | FOFX_ADDUNDORECORD.0;
                for p in paths { op.DeleteItem(&item(p)?, None).map_err(err)?; }
            }
            Kind::DeletePermanent { paths } => {
                // the user already confirmed in our dialog
                flags = FOF_NOCONFIRMATION.0;
                for p in paths { op.DeleteItem(&item(p)?, None).map_err(err)?; }
            }
            Kind::Rename { path, new_name } => {
                op.RenameItem(&item(path)?, &HSTRING::from(new_name.as_str()), None).map_err(err)?;
            }
            Kind::NewFolder { dir, name } => {
                flags |= FOF_RENAMEONCOLLISION.0;
                op.NewItem(&item(dir)?, 0x10, &HSTRING::from(name.as_str()), PCWSTR::null(), None).map_err(err)?;
            }
            Kind::Restore { items } => {
                for (r_path, original) in items {
                    let Some(dir) = original.parent() else { continue };
                    let _ = std::fs::create_dir_all(dir);
                    let name = HSTRING::from(original.file_name().unwrap_or_default());
                    op.MoveItem(&item(r_path)?, &item(dir)?, &name, None).map_err(err)?;
                }
            }
            Kind::EmptyBin | Kind::RenameAll { .. } | Kind::Shortcuts { .. } => {}
        }
        // tests answer Windows' questions with yes and stay out of Explorer's own undo list
        #[cfg(test)]
        { flags = (flags | FOF_NOCONFIRMATION.0 | FOF_SILENT.0 | FOF_NOERRORUI.0) & !FOFX_ADDUNDORECORD.0; }
        op.SetOperationFlags(FILEOPERATION_FLAGS(flags)).map_err(err)?;
        let r = op.PerformOperations();
        let _ = op.Unadvise(cookie);
        let aborted = op.GetAnyOperationsAborted().map(|b| b.as_bool()).unwrap_or(false);
        match r {
            Ok(()) => Ok(aborted),
            // cancelled by the user in Windows' dialog
            Err(e) if e.code().0 as u32 == 0x8007_04C7 => Ok(true),
            Err(e) => Err(e.message().to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair(a: &str, b: &str) -> (PathBuf, PathBuf) { (a.into(), b.into()) }

    #[test]
    fn undo_leaves_alone_what_was_there_before() {
        // "docs" went into a folder that already existed, "a.txt" replaced a file, "new" is new
        let pairs = [
            pair(r"D:\docs\old.txt", r"C:\x\Docs\old.txt"), pair(r"D:\docs\more.txt", r"C:\x\Docs\more.txt"), pair(r"D:\docs", r"C:\x\Docs"),
            pair(r"D:\a.txt", r"C:\x\a.txt"), pair(r"D:\new\1.txt", r"C:\x\new\1.txt"), pair(r"D:\new", r"C:\x\new"),
        ];
        let taken: HashSet<String> = [r"c:\x\docs", r"c:\x\docs\old.txt", r"c:\x\a.txt"].iter().map(|s| s.to_string()).collect();
        assert_eq!(undoable(&pairs, &taken), [pairs[1].clone(), pairs[5].clone()]);
        assert_eq!(tops(&pairs), [pairs[2].clone(), pairs[3].clone(), pairs[5].clone()]);
    }

    #[test]
    fn skipped_is_not_done() {
        assert!(done(HRESULT(0)) && !done(HRESULT(0x0027_0005)) && !done(HRESULT(0x8007_0005u32 as i32)));
    }

    /// Needs real Windows (Wine has no IFileOperation): `--ignored real_`. Works in its own temp
    /// folder; the one file it recycles is restored again.
    #[test]
    #[ignore]
    fn real_copy_move_and_bin() {
        use std::fs::{create_dir_all, read_to_string, remove_dir_all, write};
        let go = |kind: Kind| {
            let mut ops = Ops::new();
            ops.start(HWND::default(), kind, Tag::User);
            let d = ops.rx.recv_timeout(std::time::Duration::from_secs(60)).unwrap();
            assert!(d.error.is_none() && !d.aborted, "{:?} {}", d.error, d.aborted);
            d
        };
        let top = std::env::temp_dir().join(format!("galaxy-files-test-{}", std::process::id()));
        let targets = |d: &Done| { let mut v: Vec<String> = d.undoable.iter().map(|p| p.1.strip_prefix(&top).unwrap().to_string_lossy().replace('\\', "/")).collect(); v.sort(); v };
        for name in ["copy", "move"] {
            let (from, to) = (top.join(name).join("from"), top.join(name).join("to"));
            for d in [from.join("docs"), from.join("new"), to.join("docs")] { create_dir_all(d).unwrap(); }
            for (f, t) in [(from.join("docs/same.txt"), "new"), (from.join("docs/more.txt"), "new"), (from.join("new/1.txt"), "new"), (from.join("a.txt"), "new"),
                (to.join("docs/same.txt"), "mine"), (to.join("docs/mine.txt"), "mine"), (to.join("a.txt"), "mine")] { write(f, t).unwrap(); }
            let src = vec![from.join("docs"), from.join("new"), from.join("a.txt")];
            let d = go(if name == "copy" { Kind::Copy { src, dst: to.clone() } } else { Kind::Move { src, dst: to.clone() } });
            println!("{name}: undoable {:?}", targets(&d));
            assert_eq!(read_to_string(to.join("docs/mine.txt")).unwrap(), "mine");
            assert_eq!(read_to_string(to.join("docs/more.txt")).unwrap(), "new");
            assert_eq!(targets(&d), [format!("{name}/to/docs/more.txt"), format!("{name}/to/new")]);
            // undo of a move puts back only what is new
            if name == "move" {
                go(Kind::MoveTo { pairs: d.undoable.iter().map(|(a, b)| (b.clone(), a.clone())).collect() });
                assert!(from.join("docs/more.txt").exists() && from.join("new/1.txt").exists());
                assert!(to.join("docs/mine.txt").exists() && to.join("a.txt").exists() && !to.join("new").exists());
            }
        }
        // several names at once, and a change of nothing but upper and lower case
        for n in ["a.txt", "b.txt"] { write(top.join(n), n).unwrap(); }
        let d = go(Kind::RenameAll { pairs: vec![(top.join("a.txt"), top.join("b.txt")), (top.join("b.txt"), top.join("A.txt"))] });
        assert_eq!((d.pairs.len(), read_to_string(top.join("b.txt")).unwrap().as_str()), (2, "a.txt"));
        go(Kind::RenameAll { pairs: vec![(top.join("A.txt"), top.join("a.TXT"))] });
        assert!(std::fs::read_dir(&top).unwrap().flatten().any(|e| e.file_name() == "a.TXT"));
        let f = top.join("bin test.txt"); write(&f, "bin").unwrap();
        let since = now_ft();
        go(Kind::Recycle { paths: vec![f.clone()] });
        assert!(!f.exists());
        let r = crate::shell::recycle::find_deleted(std::slice::from_ref(&f), since).remove(0).r_path;
        go(Kind::Restore { items: vec![(r.clone(), f.clone())] });
        assert_eq!(read_to_string(&f).unwrap(), "bin");
        assert!(!r.exists() && crate::shell::recycle::i_of(&r).is_none_or(|i| !i.exists()));
        remove_dir_all(&top).unwrap();
    }
}
