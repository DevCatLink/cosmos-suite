//! Now Bar: the open video or running slideshow as a Windows media session (System Media Transport
//! Controls). Cosmos Taskbar shows every media session; Windows' own volume flyout and the media keys
//! use the same one. All calls into Windows happen on a small thread that sleeps until something
//! changes; the buttons come back as `Cmd`s for the event loop.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Instant;

use windows::Foundation::{TimeSpan, TypedEventHandler};
use windows::Media::Control::{GlobalSystemMediaTransportControlsSessionManager as Manager, GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status};
use windows::Media::*;
use windows::Storage::Streams::{DataWriter, InMemoryRandomAccessStream, RandomAccessStreamReference};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::WinRT::ISystemMediaTransportControlsInterop;
use windows::core::{HSTRING, Result, factory, h};

use crate::picker::index::Kind;
use crate::work::{ThumbJob, Wake};

/// What was pressed in the Now Bar.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Cmd { Play, Pause, Next, Prev, /** seconds */ Seek(f64) }

/// What the session shows, except for the position.
#[derive(Clone, Debug, PartialEq)]
pub struct Info {
    pub title: String,
    pub text: String,
    pub slideshow: bool,
    pub playing: bool,
    /// Previous and next lead somewhere.
    pub more: bool,
    /// Length in seconds (0 = not known yet).
    pub len: f64,
    pub path: PathBuf,
    pub kind: Kind,
    pub thumb: PathBuf,
    pub cloud: bool,
}

/// The last thing told to Windows, to send only what changed.
struct Sent { info: Info, pos: f64, at: Instant }

impl Sent {
    /// Windows and the Now Bar let the position run on by themselves: only a jump has to be sent.
    fn stale(&self, info: &Info, pos: f64, now: Instant) -> bool {
        if self.info != *info { return true; }
        let ago = now.saturating_duration_since(self.at).as_secs_f64();
        let mut there = self.pos + if info.playing { ago } else { 0.0 };
        if info.len > 0.0 { there = there.min(info.len); }
        // while the seek bar is dragged, not every little step
        (there - pos).abs() > 0.7 && ago > 0.2
    }
}

pub struct NowBar {
    hwnd: isize,
    wake: Wake,
    /// Started with the first video or slideshow.
    tx: Option<Sender<Option<(Info, f64)>>>,
    cmds: (Sender<Cmd>, Receiver<Cmd>),
    sent: Option<Sent>,
}

impl NowBar {
    pub fn new(hwnd: HWND, wake: Wake) -> NowBar { NowBar { hwnd: hwnd.0 as isize, wake, tx: None, cmds: channel(), sent: None } }

    pub fn commands(&self) -> Vec<Cmd> { self.cmds.1.try_iter().collect() }

    /// Called after every frame. `now` = what is open and its position in seconds.
    pub fn show(&mut self, now: Option<(Info, f64)>) {
        let t = Instant::now();
        match (&now, &self.sent) {
            (None, None) => return,
            (Some((i, p)), Some(s)) if !s.stale(i, *p, t) => return,
            _ => {}
        }
        self.sent = now.clone().map(|(info, pos)| Sent { info, pos, at: t });
        let tx = self.tx.get_or_insert_with(|| {
            let (tx, rx) = channel();
            let (hwnd, cmds, wake) = (self.hwnd, self.cmds.0.clone(), self.wake.clone());
            let _ = std::thread::Builder::new().name("now-bar".into()).spawn(move || {
                crate::power::background_thread();
                unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED); }
                if let Err(e) = run(hwnd, rx, cmds, wake) { crate::log::line(&format!("now bar: {} ({:#010x})", e.message(), e.code().0)); }
            });
            tx
        });
        let _ = tx.send(now);
    }
}

fn span(s: f64) -> TimeSpan { TimeSpan { duration: (s.max(0.0) * 1e7) as i64 } }

fn run(hwnd: isize, rx: Receiver<Option<(Info, f64)>>, cmds: Sender<Cmd>, wake: Wake) -> Result<()> {
    #[cfg(feature = "hidden-test")]
    let hwnd = { let _ = hwnd; test_window() };
    let interop: ISystemMediaTransportControlsInterop = factory::<SystemMediaTransportControls, _>()?;
    let c: SystemMediaTransportControls = unsafe { interop.GetForWindow(HWND(hwnd as _)) }?;
    let (tx, w) = (cmds.clone(), wake.clone());
    c.ButtonPressed(&TypedEventHandler::new(move |_, a: windows::core::Ref<SystemMediaTransportControlsButtonPressedEventArgs>| {
        type B = SystemMediaTransportControlsButton;
        let cmd = match a.ok()?.Button()? { B::Play => Cmd::Play, B::Pause => Cmd::Pause, B::Next => Cmd::Next, B::Previous => Cmd::Prev, _ => return Ok(()) };
        let _ = tx.send(cmd);
        w();
        Ok(())
    }))?;
    c.PlaybackPositionChangeRequested(&TypedEventHandler::new(move |_, a: windows::core::Ref<PlaybackPositionChangeRequestedEventArgs>| {
        let _ = cmds.send(Cmd::Seek(a.ok()?.RequestedPlaybackPosition()?.duration as f64 / 1e7));
        wake();
        Ok(())
    }))?;
    c.SetIsPlayEnabled(true)?;
    c.SetIsPauseEnabled(true)?;
    let mut last: Option<Info> = None;
    // this slideshow stays out of the Now Bar: other media was playing when it began
    let mut quiet = false;
    while let Ok(mut now) = rx.recv() {
        // only the newest state counts (flicking through videos)
        while let Ok(n) = rx.try_recv() { now = n; }
        let slideshow = now.as_ref().is_some_and(|n| n.0.slideshow);
        if !slideshow { quiet = false; }
        else if last.as_ref().is_none_or(|l| !l.slideshow) && !quiet { quiet = others_play().unwrap_or(false); }
        let Some((i, pos)) = now.filter(|_| !quiet) else {
            if last.take().is_some() {
                c.SetPlaybackStatus(MediaPlaybackStatus::Closed)?;
                c.DisplayUpdater()?.ClearAll()?;
                c.SetIsEnabled(false)?;
            }
            continue;
        };
        let new = last.as_ref().is_none_or(|l| (&l.title, &l.text, &l.path, &l.thumb) != (&i.title, &i.text, &i.path, &i.thumb));
        if last.is_none() { c.SetIsEnabled(true)?; }
        if new {
            let d = c.DisplayUpdater()?;
            // (as music: of a "video" Windows doesn't pass the second line on)
            d.SetType(MediaPlaybackType::Music)?;
            let m = d.MusicProperties()?;
            m.SetTitle(&HSTRING::from(&i.title))?;
            m.SetArtist(&HSTRING::from(&i.text))?;
            let pic = picture(&i);
            d.SetThumbnail(pic.as_ref())?;
            d.Update()?;
        }
        c.SetIsNextEnabled(i.more)?;
        c.SetIsPreviousEnabled(i.more)?;
        let t = SystemMediaTransportControlsTimelineProperties::new()?;
        t.SetStartTime(span(0.0))?;
        t.SetMinSeekTime(span(0.0))?;
        t.SetEndTime(span(i.len))?;
        t.SetMaxSeekTime(span(i.len))?;
        t.SetPosition(span(if i.len > 0.0 { pos.min(i.len) } else { 0.0 }))?;
        c.UpdateTimelineProperties(&t)?;
        c.SetPlaybackStatus(if i.playing { MediaPlaybackStatus::Playing } else { MediaPlaybackStatus::Paused })?;
        last = Some(i);
    }
    Ok(())
}

#[cfg(feature = "hidden-test")]
fn test_window() -> isize {
    use windows::Win32::{Foundation::GENERIC_ALL, System::StationsAndDesktops::*, UI::WindowsAndMessaging::*};
    // Windows only knows the window on threads of the same desktop, so the caller goes there too
    let here = || unsafe {
        let d = OpenDesktopW(windows::core::w!("Default"), DESKTOP_CONTROL_FLAGS(0), false, GENERIC_ALL.0).expect("desktop");
        SetThreadDesktop(d).expect("thread desktop");
    };
    here();
    let (tx, rx) = channel();
    std::thread::spawn(move || unsafe {
        here();
        let w = CreateWindowExW(Default::default(), windows::core::w!("STATIC"), None, WS_OVERLAPPEDWINDOW, 0, 0, 100, 100, None, None, None, None).expect("window");
        let _ = tx.send(w.0 as isize);
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() { DispatchMessageW(&m); }
    });
    rx.recv().unwrap_or_default()
}

/// Something else plays right now. The media keys belong to whoever started last, so a slideshow
/// with music behind it must not take them (and the Now Bar) away from the music.
fn others_play() -> Result<bool> {
    let list = Manager::RequestAsync()?.join()?.GetSessions()?;
    Ok(list.into_iter().any(|s| s.SourceAppUserModelId().is_ok_and(|a| a != *h!("GalaxyStudio.Gallery"))
        && s.GetPlaybackInfo().and_then(|i| i.PlaybackStatus()).is_ok_and(|p| p == Status::Playing)))
}

/// The grid's thumbnail (made now if there is none yet), as the picture of the session.
fn picture(i: &Info) -> Option<RandomAccessStreamReference> {
    if !i.thumb.exists() {
        let job = ThumbJob { id: 0, rev: 0, path: i.path.clone(), kind: i.kind, thumb: i.thumb.clone(), cloud: i.cloud, need_duration: false };
        crate::work::make_thumb(job, &mut None);
    }
    let jpeg = std::fs::read(&i.thumb).ok()?;
    let make = || {
        let s = InMemoryRandomAccessStream::new()?;
        let w = DataWriter::CreateDataWriter(&s)?;
        w.WriteBytes(&jpeg)?;
        w.StoreAsync()?.join()?;
        w.DetachStream()?;
        s.Seek(0)?;
        RandomAccessStreamReference::CreateFromStream(&s)
    };
    make().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn only_changes_and_jumps_are_sent() {
        let info = Info { title: "a.mp4".into(), text: String::new(), slideshow: false, playing: true, more: false, len: 10.0,
            path: "a.mp4".into(), kind: Kind::Video, thumb: PathBuf::new(), cloud: false };
        let t = Instant::now();
        let after = |s: f64| t + Duration::from_secs_f64(s);
        let sent = Sent { info: info.clone(), pos: 2.0, at: t };
        assert!(!sent.stale(&info, 5.0, after(3.0))); // it just played on
        assert!(sent.stale(&info, 8.0, after(3.0))); // jumped
        assert!(sent.stale(&info, 0.0, after(8.0))); // looped
        assert!(!sent.stale(&info, 10.0, after(60.0))); // stays at the end
        assert!(!sent.stale(&info, 9.0, after(0.1))); // too soon after the last one
        let paused = Info { playing: false, ..info };
        assert!(sent.stale(&paused, 2.0, t));
        let sent = Sent { info: paused.clone(), pos: 2.0, at: t };
        assert!(!sent.stale(&paused, 2.0, after(60.0)));
    }
}
