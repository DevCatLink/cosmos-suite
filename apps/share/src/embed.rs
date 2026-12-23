//! Cosmos Share inside a host's own panel (Cosmos Taskbar's Control Center): the same pages as
//! the window, drawn into an egui `Ui` of the host. The host owns the window, the frame loop and
//! the "bold" font family; everything else (network, relay, pop-ups) runs as always.
//!
//! The host's UI thread must never wait: file and folder pickers run on their own thread
//! (`choose`), and commands that may write to the network or the registry go through `later`.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::Mutex;

use crate::ui::main_view::{More, Page, View};
use crate::{hub, link, OpenPage};

/// The pages are on screen in the host's panel / they show the send page.
static OPEN: AtomicBool = AtomicBool::new(false);
static SENDING: AtomicBool = AtomicBool::new(false);

pub(crate) fn open() -> bool { OPEN.load(Ordering::Relaxed) }
pub(crate) fn sending() -> bool { open() && SENDING.load(Ordering::Relaxed) }

/// Cosmos Share's pages for a host's panel. Create one after [`crate::start`] returned.
pub struct Embedded { view: View }

impl Default for Embedded { fn default() -> Self { Embedded::new() } }

impl Embedded {
    pub fn new() -> Embedded {
        let mut view = View::new();
        view.embedded = true;
        Embedded { view }
    }

    pub fn open_page(&mut self, page: OpenPage) { self.view.page = to_page(page); }

    /// Draw the pages, filling `ui`. Returns true when the user tapped the back arrow.
    pub fn ui(&mut self, ui: &mut egui::Ui) -> bool {
        // a page or text asked for from elsewhere ("Send with Cosmos Share", a pop-up)
        let (page, text) = { let mut s = hub::lock(); (s.open_page.take(), s.pending_text.take()) };
        if let Some(p) = page { self.view.page = to_page(p); }
        if let Some(t) = text { self.view.text = t; }
        ui.scope(|ui| {
            crate::ui::style(ui.style_mut());
            crate::ui::panel_style(ui.style_mut());
            crate::ui::main_view::draw(ui, &mut self.view);
        });
        let sending = self.view.page == Page::Share;
        // the Share thread starts or stops looking for phones
        if SENDING.swap(sending, Ordering::Relaxed) != sending && open() { hub::wake(); }
        std::mem::take(&mut self.view.back)
    }

    /// Files dropped at a panel position (points): onto a device = send now, elsewhere = queue.
    pub fn drop_files(&mut self, files: Vec<PathBuf>, at: Option<egui::Pos2>) { self.view.drop_files(files, at); }

    /// Tell Share when the pages come on screen and go away again. Cheap to repeat.
    pub fn set_open(&mut self, on: bool) {
        if OPEN.swap(on, Ordering::Relaxed) == on { return; }
        hub::UI_HIDDEN.store(!on, Ordering::Relaxed);
        if on {
            // (icons may belong to a panel that has been closed for good since)
            self.view.icons.clear();
            self.view.name_edit = hub::lock().settings.device_name.clone();
        } else {
            self.view.targets.clear();
            if hub::lock().pairing.is_some() { link::stop_pairing(); }
        }
        hub::wake();
    }
}

pub(crate) fn to_page(p: OpenPage) -> Page {
    match p {
        OpenPage::Home => Page::Share,
        OpenPage::Phone => Page::Phone,
        OpenPage::History => Page::More(More::History),
        OpenPage::Settings => Page::More(More::Settings),
    }
}

/// Run a command off the UI thread, in order.
pub(crate) fn later(f: impl FnOnce() + Send + 'static) {
    type Job = Box<dyn FnOnce() + Send>;
    static TX: Mutex<Option<Sender<Job>>> = Mutex::new(None);
    let mut g = TX.lock().unwrap_or_else(|e| e.into_inner());
    let tx = g.get_or_insert_with(|| {
        let (tx, rx) = channel::<Job>();
        let _ = std::thread::Builder::new().name("share-cmd".into()).spawn(move || {
            for f in rx {
                // one failed command must not end the others
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
            }
        });
        tx
    });
    let _ = tx.send(Box::new(f));
}

/// Which picker `choose` shows.
#[derive(Clone, Copy)]
pub(crate) enum Pick { Files, Folder(&'static str) }

/// Let the user pick files or a folder, then call `then` (not when cancelled). In the window the
/// picker is modal; in a panel it has a thread of its own, the panel closes meanwhile (it lost
/// the focus) and comes back afterwards.
pub(crate) fn choose(v: &View, what: Pick, then: impl FnOnce(Vec<PathBuf>) + Send + 'static) {
    use crate::sys::picker::{pick_files, pick_folder};
    use windows::Win32::Foundation::HWND;
    let run = move |owner: Option<HWND>| match what {
        Pick::Files => pick_files(owner),
        Pick::Folder(title) => pick_folder(owner, title).into_iter().collect(),
    };
    if !v.embedded {
        let f = run(v.hwnd);
        if !f.is_empty() { then(f); }
        return;
    }
    static BUSY: AtomicBool = AtomicBool::new(false);
    if BUSY.swap(true, Ordering::SeqCst) { return; } // one is open already
    let t = std::thread::Builder::new().name("share-picker".into()).spawn(move || {
        use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
        let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
        let f = run(None);
        if com { unsafe { CoUninitialize() } }
        BUSY.store(false, Ordering::SeqCst);
        if !f.is_empty() { then(f); }
        hub::with(|s| s.show_window = true);
    });
    if t.is_err() { BUSY.store(false, Ordering::SeqCst); }
}
