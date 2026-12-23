//! Now playing: Windows' media sessions (GlobalSystemMediaTransportControlsSessionManager — the
//! same source as the volume flyout), with play/pause/next/previous. Falls back to the phone's
//! media via Cosmos Share when nothing plays on the laptop. Everything is event-driven: session,
//! track and play-state changes call back on a WinRT thread-pool thread, which reads the new
//! state and queues it for the UI.

use std::sync::Mutex;
use std::sync::mpsc::{Sender, channel};

use egui::{Align2, Rect, Ui, pos2, vec2};
use windows::Foundation::TypedEventHandler;
use windows::Media::Control::*;
use windows::Storage::Streams::DataReader;

use crate::config::WidgetCfg;
use crate::jobs::{Update, send};
use crate::theme::{self, ic, pal};
use crate::widgets::{Action, Data};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    pub has: bool,
    pub title: String,
    pub artist: String,
    pub app: String,
    pub playing: bool,
    pub can_prev: bool,
    pub can_next: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cmd { PlayPause, Next, Prev }

static SESSION: Mutex<Option<(GlobalSystemMediaTransportControlsSession, i64, i64)>> = Mutex::new(None);
/// Title and artist last reported, and whether their album art was there. Locked during a report:
/// Windows calls back on several threads, and the newest state has to be queued last.
static LAST_TRACK: Mutex<(String, String, bool)> = Mutex::new((String::new(), String::new(), false));

/// Album art larger than this isn't one.
const MAX_ART: u64 = 32 << 20;

/// (None = report everything again)
pub struct Media { tx: Sender<Option<Cmd>> }

impl Media {
    /// Start listening (own MTA thread; commands run there too).
    pub fn start() -> Self {
        let (tx, rx) = channel::<Option<Cmd>>();
        std::thread::Builder::new().name("media".into()).spawn(move || {
            crate::power::eco_thread();
            unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED); }
            // right after sign-in Windows' media service may not be up yet
            let mut tries = 0;
            let mgr = loop {
                match GlobalSystemMediaTransportControlsSessionManager::RequestAsync().and_then(|o| o.join()) {
                    Ok(m) => break m,
                    Err(_) if tries < 6 => { tries += 1; std::thread::sleep(std::time::Duration::from_secs(5)); }
                    Err(_) => return,
                }
            };
            let m2 = mgr.clone();
            let _ = mgr.CurrentSessionChanged(&TypedEventHandler::new(move |_, _| { watch(&m2); Ok(()) }));
            watch(&mgr);
            while let Ok(c) = rx.recv() {
                let Some(c) = c else { *LAST_TRACK.lock().unwrap() = Default::default(); report(); continue };
                let s = SESSION.lock().unwrap().as_ref().map(|s| s.0.clone());
                if let Some(s) = s {
                    let r = match c { Cmd::PlayPause => s.TryTogglePlayPauseAsync(), Cmd::Next => s.TrySkipNextAsync(), Cmd::Prev => s.TrySkipPreviousAsync() };
                    let _ = r.and_then(|o| o.join());
                }
            }
        }).ok();
        Media { tx }
    }

    pub fn cmd(&self, c: Cmd) { let _ = self.tx.send(Some(c)); }
    /// Queue the state and the album art again (the art's texture was lost).
    pub fn refresh(&self) { let _ = self.tx.send(None); }
}

/// Follow the current session (re-subscribing when it changes) and report its state.
fn watch(mgr: &GlobalSystemMediaTransportControlsSessionManager) {
    let cur = mgr.GetCurrentSession().ok();
    let new = cur.map(|s| {
        let a = s.MediaPropertiesChanged(&TypedEventHandler::new(|_, _| { report(); Ok(()) })).unwrap_or_default();
        let b = s.PlaybackInfoChanged(&TypedEventHandler::new(|_, _| { report(); Ok(()) })).unwrap_or_default();
        (s, a, b)
    });
    let old = std::mem::replace(&mut *SESSION.lock().unwrap(), new);
    if let Some((old, a, b)) = old {
        let _ = old.RemoveMediaPropertiesChanged(a);
        let _ = old.RemovePlaybackInfoChanged(b);
    }
    report();
}

/// Queue the current session's state.
fn report() {
    let mut last = LAST_TRACK.lock().unwrap();
    let Some(s) = SESSION.lock().unwrap().as_ref().map(|s| s.0.clone()) else {
        *last = Default::default();
        send(Update::Media(State::default()));
        send(Update::MediaArt(None));
        return;
    };
    let mut st = State { has: true, ..Default::default() };
    st.app = s.SourceAppUserModelId().map(|a| app_name(&a.to_string_lossy())).unwrap_or_default();
    let props = s.TryGetMediaPropertiesAsync().and_then(|o| o.join()).ok();
    if let Some(p) = &props {
        st.title = p.Title().map(|t| t.to_string_lossy()).unwrap_or_default();
        st.artist = p.Artist().map(|t| t.to_string_lossy()).unwrap_or_default();
    }
    if let Ok(info) = s.GetPlaybackInfo() {
        st.playing = info.PlaybackStatus().is_ok_and(|p| p == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing);
        if let Ok(c) = info.Controls() {
            st.can_next = c.IsNextEnabled().unwrap_or(false);
            st.can_prev = c.IsPreviousEnabled().unwrap_or(false);
        }
    }
    let new_track = (&last.0, &last.1) != (&st.title, &st.artist);
    if new_track { *last = (st.title.clone(), st.artist.clone(), false); }
    send(Update::Media(st));
    if !last.2 {
        // album art once per track (it is the expensive part); some players add it a little later
        let art = props.and_then(|p| p.Thumbnail().ok()).and_then(|t| (|| -> windows::core::Result<Vec<u8>> {
            let stream = t.OpenReadAsync()?.join()?;
            let size = stream.Size()?;
            if size > MAX_ART { return Err(windows::Win32::Foundation::E_OUTOFMEMORY.into()); }
            let size = size as u32;
            let reader = DataReader::CreateDataReader(&stream.GetInputStreamAt(0)?)?;
            reader.LoadAsync(size)?.join()?;
            let mut buf = vec![0u8; size as usize];
            reader.ReadBytes(&mut buf)?;
            Ok(buf)
        })().ok()).and_then(|b| crate::wic::load_bytes(&b, 192, 192));
        last.2 = art.is_some();
        if new_track || art.is_some() { send(Update::MediaArt(art)); }
    }
}

/// "Spotify.exe" / "Microsoft.ZuneMusic_8wekyb3d8bbwe!Microsoft.ZuneMusic" → a readable name.
fn app_name(aumid: &str) -> String {
    let base = aumid.rsplit(['\\', '!']).next().unwrap_or(aumid);
    let base = base.trim_end_matches(".exe").trim_end_matches(".EXE");
    let base = base.rsplit('.').next().unwrap_or(base);
    match base.to_ascii_lowercase().as_str() { "msedge" => "Edge".into(), "zunemusic" => "Media Player".into(), "chrome" => "Chrome".into(), _ => base.to_string() }
}

pub fn draw(ui: &mut Ui, r: Rect, w: &WidgetCfg, d: &Data, out: &mut Vec<Action>) {
    let p = pal();
    let painter = ui.painter().clone();
    // the laptop's session first, then the phone's (Cosmos Share)
    let phone = (!d.media.has).then_some(()).and(d.phone.media.as_ref()).filter(|_| d.phone.connected);
    let (title, artist, app, playing, can_prev, can_next) = match (d.media.has, phone) {
        (true, _) => (d.media.title.as_str(), d.media.artist.as_str(), d.media.app.clone(), d.media.playing, d.media.can_prev, d.media.can_next),
        (false, Some((t, a, pl))) => (t.as_str(), a.as_str(), format!("{} (phone)", d.phone.name), *pl, true, true),
        _ => {
            painter.text(r.left_top(), Align2::LEFT_TOP, ic::MUSIC, theme::font(22.0), p.accent_text);
            painter.text(r.left_top() + vec2(0.0, 34.0), Align2::LEFT_TOP, "Nothing playing", theme::font(14.0), p.muted);
            return;
        }
    };
    let art_size = if w.h >= 2 { (r.height() - 52.0).clamp(40.0, 120.0) } else { r.height() };
    let art_rect = Rect::from_min_size(r.left_top(), vec2(art_size, art_size));
    match (d.media.has, d.art) {
        (true, Some(t)) => {
            let img = egui::Image::new((t.id, art_rect.size())).corner_radius(14);
            img.paint_at(ui, art_rect);
        }
        _ => {
            painter.rect_filled(art_rect, 14.0, p.accent_bg);
            painter.text(art_rect.center(), Align2::CENTER_CENTER, ic::MUSIC, theme::font(art_size * 0.4), p.accent_text);
        }
    }
    let tx = art_rect.right() + 12.0;
    let tw = r.right() - tx;
    painter.text(pos2(tx, r.top() + 2.0), Align2::LEFT_TOP, super::elide(&app, tw, 12.0), theme::font(12.0), p.accent_text);
    painter.text(pos2(tx, r.top() + 20.0), Align2::LEFT_TOP, super::elide(title, tw, 16.0), theme::font_bold(16.0), p.text);
    painter.text(pos2(tx, r.top() + 42.0), Align2::LEFT_TOP, super::elide(artist, tw, 13.0), theme::font(13.0), p.muted);
    let by = if w.h >= 2 { r.bottom() - 20.0 } else { r.center().y };
    let bx = if w.h >= 2 { r.center().x } else { r.right() - 70.0 };
    let send_cmd = |c: Cmd, out: &mut Vec<Action>| {
        if d.media.has { out.push(Action::Media(c)) } else {
            out.push(Action::PhoneMedia(match c { Cmd::PlayPause => if playing { "pause" } else { "play" }, Cmd::Next => "next", Cmd::Prev => "prev" }))
        }
    };
    if (w.h >= 2 || w.w >= 4) && can_prev && super::round_button(ui, pos2(bx - 50.0, by), 18.0, ic::PREV, false).clicked() { send_cmd(Cmd::Prev, out); }
    if super::round_button(ui, pos2(bx, by), 22.0, if playing { ic::PAUSE } else { ic::PLAY }, true).clicked() { send_cmd(Cmd::PlayPause, out); }
    if (w.h >= 2 || w.w >= 4) && can_next && super::round_button(ui, pos2(bx + 50.0, by), 18.0, ic::NEXT, false).clicked() { send_cmd(Cmd::Next, out); }
}
