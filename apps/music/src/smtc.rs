//! Windows' media controls: the keyboard's media keys, the media card of Windows and the taskbar's Now Bar.
//! Only used while the music plays on this PC; another device shows its own.

use std::sync::Mutex;

use windows::Foundation::{TimeSpan, TypedEventHandler, Uri};
use windows::Media::*;
use windows::Storage::Streams::RandomAccessStreamReference;
use windows::Win32::Foundation::HWND;
use windows::Win32::System::WinRT::ISystemMediaTransportControlsInterop;
use windows::core::{HSTRING, Result};

use crate::model::Playback;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Key { Play, Pause, Next, Prev, Seek(u32) }

static KEYS: Mutex<Vec<Key>> = Mutex::new(Vec::new());
pub fn take_keys() -> Vec<Key> { std::mem::take(&mut *KEYS.lock().unwrap()) }
fn push(k: Key) { KEYS.lock().unwrap().push(k); crate::notify::wake(); }

pub struct Smtc { c: SystemMediaTransportControls, uri: String, on: bool }

impl Smtc {
    pub fn new(hwnd: HWND) -> Result<Smtc> {
        let f = windows::core::factory::<SystemMediaTransportControls, ISystemMediaTransportControlsInterop>()?;
        let c: SystemMediaTransportControls = unsafe { f.GetForWindow(hwnd) }?;
        c.SetIsEnabled(false)?;
        c.ButtonPressed(&TypedEventHandler::new(|_, a: windows::core::Ref<SystemMediaTransportControlsButtonPressedEventArgs>| {
            if let Some(a) = a.as_ref() {
                match a.Button()? {
                    SystemMediaTransportControlsButton::Play => push(Key::Play),
                    SystemMediaTransportControlsButton::Pause | SystemMediaTransportControlsButton::Stop => push(Key::Pause),
                    SystemMediaTransportControlsButton::Next => push(Key::Next),
                    SystemMediaTransportControlsButton::Previous => push(Key::Prev),
                    _ => {}
                }
            }
            Ok(())
        }))?;
        c.PlaybackPositionChangeRequested(&TypedEventHandler::new(|_, a: windows::core::Ref<PlaybackPositionChangeRequestedEventArgs>| {
            if let Some(a) = a.as_ref() { push(Key::Seek((a.RequestedPlaybackPosition()?.duration / 10_000).max(0) as u32)); }
            Ok(())
        }))?;
        Ok(Smtc { c, uri: String::new(), on: false })
    }

    /// None = nothing plays here: the media card disappears.
    pub fn update(&mut self, p: Option<&Playback>) { let _ = self.try_update(p); }

    fn try_update(&mut self, p: Option<&Playback>) -> Result<()> {
        let Some((p, t)) = p.and_then(|p| p.track.as_ref().map(|t| (p, t))) else {
            if self.on { self.on = false; self.uri.clear(); self.c.SetPlaybackStatus(MediaPlaybackStatus::Closed)?; self.c.SetIsEnabled(false)?; }
            return Ok(());
        };
        if !self.on {
            self.on = true;
            self.c.SetIsEnabled(true)?;
            self.c.SetIsPlayEnabled(true)?;
            self.c.SetIsPauseEnabled(true)?;
        }
        self.c.SetIsNextEnabled(p.allows("skipping_next"))?;
        self.c.SetIsPreviousEnabled(p.allows("skipping_prev"))?;
        if self.uri != t.uri {
            self.uri = t.uri.clone();
            let d = self.c.DisplayUpdater()?;
            d.ClearAll()?;
            d.SetType(MediaPlaybackType::Music)?;
            let m = d.MusicProperties()?;
            m.SetTitle(&HSTRING::from(&t.name))?;
            m.SetArtist(&HSTRING::from(t.artist_line()))?;
            m.SetAlbumTitle(&HSTRING::from(&t.album.name))?;
            if let Some(u) = t.covers.pick(300.0) { d.SetThumbnail(&RandomAccessStreamReference::CreateFromUri(&Uri::CreateUri(&HSTRING::from(u))?)?)?; }
            d.Update()?;
        }
        self.c.SetPlaybackStatus(if p.playing { MediaPlaybackStatus::Playing } else { MediaPlaybackStatus::Paused })?;
        let span = |ms: u32| TimeSpan { duration: ms as i64 * 10_000 };
        let l = SystemMediaTransportControlsTimelineProperties::new()?;
        l.SetStartTime(span(0))?;
        l.SetMinSeekTime(span(0))?;
        l.SetEndTime(span(t.ms))?;
        l.SetMaxSeekTime(span(t.ms))?;
        l.SetPosition(span(p.pos_ms))?;
        self.c.UpdateTimelineProperties(&l)
    }
}
