//! The player on this PC: Spotify's official Web Playback SDK in a WebView2 that has no visible window.
//! It exists only while music is played here, because the browser engine takes far more memory than the app.
//!
//! The page is our own (player.html), served from memory under a made-up https address, since protected
//! playback needs a secure origin. Nothing on it is scripted from outside; it exchanges small JSON messages.

use std::result::Result;
use std::sync::Mutex;

use serde_json::{Value, json};
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::*;
use windows62::Win32::Foundation::E_POINTER;
use windows62::Win32::UI::Shell::SHCreateMemStream;
use windows62::Win32::UI::WindowsAndMessaging::HWND_MESSAGE;
use windows62::core::{HSTRING, Interface, PCWSTR, PWSTR, w};

const ORIGIN: &str = "https://galaxymusic.example/";
const PAGE: &str = include_str!("player.html");

pub enum Msg {
    Env(u32, Result<ICoreWebView2Environment, String>),
    Controller(u32, Result<ICoreWebView2Controller, String>),
    Page(u32, Value),
    Gone(u32),
    Sound(u32, bool),
}
// COM pointers only travel from the UI thread's callbacks to the UI thread's own queue
unsafe impl Send for Msg {}

static QUEUE: Mutex<Vec<Msg>> = Mutex::new(Vec::new());
fn push(m: Msg) { QUEUE.lock().unwrap().push(m); crate::notify::wake(); }

/// What the player tells the app.
pub enum Out {
    /// Spotify knows this PC as a device now.
    Ready(String),
    NeedToken,
    /// None = the music moved to another device.
    State(Option<crate::model::Playback>),
    /// The player can't go on; it has been closed.
    Failed(Broken),
    /// Something is heard now, or not any more.
    Sound(bool),
    /// It says it plays, but nothing is heard although the volume isn't zero.
    Stalled,
    /// A song couldn't be loaded or went wrong while playing.
    SongFailed,
    /// Something went wrong with one command.
    Problem(String),
}

/// Why the player had to be closed.
#[derive(Debug, PartialEq)]
pub enum Why {
    /// Another try makes no sense.
    Final,
    /// Spotify refused the token it had.
    Refused,
    /// Spotify's player didn't connect.
    Connect,
    /// Its page or program broke, or the internet is gone.
    Lost,
}
#[derive(Debug)]
pub struct Broken { pub why: Why, pub text: String }
fn broken(why: Why, text: impl Into<String>) -> Broken { Broken { why, text: text.into() } }

#[derive(Default)]
pub struct Player {
    run: u32,
    on: bool,
    ctl: Option<ICoreWebView2Controller>,
    wv: Option<ICoreWebView2>,
    env: Option<ICoreWebView2Environment>,
    pub device: Option<String>,
    volume: f32,
    started: Option<std::time::Instant>,
}

#[cfg(feature = "selftest")]
static TEST_RUN: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
/// Test build: what Spotify's player would say. {"t":"sound","on":true} stands for the browser's own event.
#[cfg(feature = "selftest")]
pub fn test_event(v: Value) {
    let run = TEST_RUN.load(std::sync::atomic::Ordering::Relaxed);
    push(match v["t"].as_str() { Some("sound") => Msg::Sound(run, v["on"] == true), Some("gone") => Msg::Gone(run), _ => Msg::Page(run, v) });
}

fn text(p: PWSTR) -> String { take_pwstr(p) }

impl Player {
    pub fn running(&self) -> bool { self.on }

    /// Start the browser engine; `Out::Ready` follows after a second or two.
    pub fn start(&mut self, volume: f32) {
        if self.running() { return; }
        self.run += 1;
        self.volume = volume;
        self.started = Some(std::time::Instant::now());
        self.on = true;
        let run = self.run;
        // test build: no browser; `test_event` plays its part
        #[cfg(feature = "selftest")]
        if std::env::var_os("GALAXY_MUSIC_TEST").is_some() {
            TEST_RUN.store(run, std::sync::atomic::Ordering::Relaxed);
            crate::log::write("test player: started");
            return push(Msg::Page(run, json!({"t": "token"})));
        }
        let r = unsafe {
            let folder = crate::sys::data_dir().join("WebView2");
            let _ = std::fs::create_dir_all(&folder);
            let options = CoreWebView2EnvironmentOptions::default();
            // Sound may start without a click on the (invisible) page. The media keys and Windows' media
            // card are ours (smtc.rs): without the switch the browser would add a second card.
            options.set_additional_browser_arguments("--autoplay-policy=no-user-gesture-required --disable-background-timer-throttling --disable-renderer-backgrounding --disable-features=HardwareMediaKeyHandling,MediaSessionService".to_string());
            options.set_target_compatible_browser_version("110.0.0.0".to_string());
            let options: ICoreWebView2EnvironmentOptions = options.into();
            let h = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(move |hr, env| {
                push(Msg::Env(run, hr.and_then(|_| env.ok_or_else(|| E_POINTER.into())).map_err(|e| e.message())));
                Ok(())
            }));
            CreateCoreWebView2EnvironmentWithOptions(PCWSTR::null(), &HSTRING::from(folder.as_os_str()), &options, &h)
        };
        if let Err(e) = r { push(Msg::Env(run, Err(e.message()))); }
    }

    pub fn stop(&mut self) {
        self.run += 1; // late callbacks of the old player are ignored
        self.on = false;
        self.device = None;
        self.wv = None;
        self.env = None;
        unsafe {
            if let Some(c) = self.ctl.take() { let _ = c.Close(); }
        }
    }

    #[cfg(feature = "selftest")]
    fn post(&self, v: Value) {
        if !self.on { return; }
        crate::log::write(&format!("test player: {v}"));
        if v["c"] == "token" { push(Msg::Page(self.run, json!({"t": "ready", "id": format!("pc{}", self.run)}))); }
    }
    #[cfg(not(feature = "selftest"))]
    fn post(&self, v: Value) { if let Some(w) = &self.wv { unsafe { let _ = w.PostWebMessageAsJson(&HSTRING::from(v.to_string())); } } }
    pub fn command(&self, c: &str) { self.post(json!({ "c": c })); }
    pub fn seek(&self, ms: u32) { self.post(json!({"c": "seek", "v": ms})); }
    pub fn set_volume(&self, v: f32) { self.post(json!({"c": "volume", "v": v})); }
    pub fn token(&self, t: &str) { self.post(json!({"c": "token", "v": t})); }

    /// Handle what arrived since the last call.
    pub fn pump(&mut self, name: &str) -> Vec<Out> {
        let msgs = std::mem::take(&mut *QUEUE.lock().unwrap());
        let mut out = Vec::new();
        for m in msgs {
            let r = match m {
                Msg::Env(run, r) if run == self.run => r.and_then(|e| self.with_env(e)).map_err(|e| broken(Why::Lost, format!("Windows' browser component (WebView2) didn't start: {e}"))),
                Msg::Controller(run, r) if run == self.run => r.and_then(|c| self.with_controller(c, name).map_err(|e| e.message())).map_err(|e| broken(Why::Lost, format!("The player didn't start: {e}"))),
                Msg::Page(run, v) if run == self.run => { self.page(v, &mut out) }
                Msg::Gone(run) if run == self.run => Err(broken(Why::Lost, "The player stopped. Press play to start it again.")),
                Msg::Sound(run, on) if run == self.run => { out.push(Out::Sound(on)); Ok(()) }
                // came too late, the player was stopped: nobody else would close this one
                Msg::Controller(_, Ok(c)) => { unsafe { let _ = c.Close(); } Ok(()) }
                _ => Ok(()),
            };
            if let Err(e) = r { crate::log::write(&format!("player: {}", e.text)); self.stop(); out.push(Out::Failed(e)); }
        }
        out
    }

    fn with_env(&mut self, env: ICoreWebView2Environment) -> Result<(), String> {
        let run = self.run;
        let h = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(move |hr, ctl| {
            push(Msg::Controller(run, hr.and_then(|_| ctl.ok_or_else(|| E_POINTER.into())).map_err(|e| e.message())));
            Ok(())
        }));
        // HWND_MESSAGE = a browser that never gets a window
        unsafe { env.CreateCoreWebView2Controller(HWND_MESSAGE, &h) }.map_err(|e| e.message())?;
        self.env = Some(env);
        Ok(())
    }

    fn with_controller(&mut self, ctl: ICoreWebView2Controller, name: &str) -> windows62::core::Result<()> {
        let run = self.run;
        let env = self.env.clone().ok_or(E_POINTER)?;
        // "<" can't end the script element early
        let start = json!({"name": name, "volume": self.volume}).to_string().replace('<', "\\u003c");
        let page = PAGE.replace("/*START*/", &start);
        unsafe {
            let wv = ctl.CoreWebView2()?;
            let s = wv.Settings()?;
            s.SetAreDevToolsEnabled(false)?;
            s.SetAreHostObjectsAllowed(false)?;
            s.SetAreDefaultScriptDialogsEnabled(false)?;
            let mut tok = 0i64;
            wv.AddWebResourceRequestedFilter(&HSTRING::from(format!("{ORIGIN}*")), COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL)?;
            wv.add_WebResourceRequested(&WebResourceRequestedEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else { return Ok(()) };
                let mut p = PWSTR::null();
                args.Request()?.Uri(&mut p)?;
                let (body, code, reason) = if text(p) == ORIGIN { (page.as_bytes(), 200, w!("OK")) } else { (&b""[..], 404, w!("Not Found")) };
                let stream = SHCreateMemStream(Some(body));
                args.SetResponse(&env.CreateWebResourceResponse(stream.as_ref(), code, reason, w!("Content-Type: text/html; charset=utf-8\r\nCache-Control: no-store"))?)
            })), &mut tok)?;
            wv.add_NavigationStarting(&NavigationStartingEventHandler::create(Box::new(|_, args| {
                let Some(args) = args else { return Ok(()) };
                let mut p = PWSTR::null();
                args.Uri(&mut p)?;
                if text(p) != ORIGIN { args.SetCancel(true)?; }
                Ok(())
            })), &mut tok)?;
            wv.add_NewWindowRequested(&NewWindowRequestedEventHandler::create(Box::new(|_, args| {
                if let Some(a) = args { a.SetHandled(true)?; }
                Ok(())
            })), &mut tok)?;
            wv.add_WebMessageReceived(&WebMessageReceivedEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else { return Ok(()) };
                let mut p = PWSTR::null();
                args.Source(&mut p)?;
                if text(p) != ORIGIN { return Ok(()); }
                let mut p = PWSTR::null();
                args.WebMessageAsJson(&mut p)?;
                if let Ok(v) = serde_json::from_str(&text(p)) { push(Msg::Page(run, v)); }
                Ok(())
            })), &mut tok)?;
            wv.add_ProcessFailed(&ProcessFailedEventHandler::create(Box::new(move |_, args| {
                let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
                if let Some(a) = args { a.ProcessFailedKind(&mut kind)?; }
                // helper processes are restarted by the browser itself
                if kind == COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED || kind == COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED { push(Msg::Gone(run)); }
                Ok(())
            })), &mut tok)?;
            // tells when nothing is heard any more although the player says it plays (older WebView2s can't)
            if let Ok(w) = wv.cast::<ICoreWebView2_8>() {
                w.add_IsDocumentPlayingAudioChanged(&IsDocumentPlayingAudioChangedEventHandler::create(Box::new(move |w, _| {
                    let mut on = windows62::core::BOOL::default();
                    if let Some(w) = w { w.cast::<ICoreWebView2_8>()?.IsDocumentPlayingAudio(&mut on)?; push(Msg::Sound(run, on.as_bool())); }
                    Ok(())
                })), &mut tok)?;
            }
            wv.Navigate(&HSTRING::from(ORIGIN))?;
            self.wv = Some(wv);
            self.ctl = Some(ctl);
        }
        Ok(())
    }

    fn page(&mut self, v: Value, out: &mut Vec<Out>) -> Result<(), Broken> {
        match v["t"].as_str().unwrap_or("") {
            "token" => out.push(Out::NeedToken),
            "ready" => {
                let id = v["id"].as_str().unwrap_or("").to_string();
                if let Some(t) = self.started.take() { crate::log::write(&format!("player: ready after {} ms", t.elapsed().as_millis())); }
                self.device = Some(id.clone());
                out.push(Out::Ready(id));
            }
            "not_ready" => { crate::log::write("player: the connection to Spotify was lost"); self.device = None; out.push(Out::Problem("The connection to Spotify was lost. It comes back by itself.".into())); }
            "check" => crate::log::write(&format!("player check: protected music {}", v["ok"])),
            "stalled" => out.push(Out::Stalled),
            "state" => out.push(Out::State(crate::model::Playback::from_sdk(&v["state"]))),
            "error" => {
                let (kind, detail) = (v["kind"].as_str().unwrap_or(""), v["text"].as_str().unwrap_or(""));
                crate::log::write(&format!("player: {kind}: {detail}"));
                match kind {
                    "initialization_error" => return Err(broken(Why::Final, "This PC's browser component can't play protected music.")),
                    "authentication_error" => return Err(broken(Why::Refused, "Spotify didn't accept the sign-in for playing. Try again; if that doesn't help, sign out in Settings and in again.")),
                    "account_error" => return Err(broken(Why::Final, "Playing needs Spotify Premium.")),
                    "connect" => return Err(broken(Why::Connect, "Spotify's player couldn't connect. Try again; if that doesn't help, sign out in Settings and in again.")),
                    "load" => return Err(broken(Why::Lost, "Spotify's player couldn't be loaded. Check the internet connection.")),
                    "autoplay_failed" => out.push(Out::Problem("Press play once more.".into())),
                    "playback_error" => out.push(Out::SongFailed),
                    _ => {}
                }
            }
            _ => {}
        }
        Ok(())
    }
}

impl Drop for Player { fn drop(&mut self) { self.stop(); } }

/// `--check-player`: does the browser component start, can it play protected music and does Spotify's player
/// load? Works without a sign-in (Spotify then refuses the made-up token) and without a window; see music.log.
pub fn check() {
    use windows62::Win32::UI::WindowsAndMessaging::{DispatchMessageW, MSG, PM_REMOVE, PeekMessageW};
    let start = std::time::Instant::now();
    let log = |s: &str| crate::log::write(&format!("player check: {s} after {} ms", start.elapsed().as_millis()));
    let mut p = Player::default();
    p.start(0.0);
    let mut end = std::time::Duration::from_secs(30);
    while start.elapsed() < end {
        let mut m = MSG::default();
        unsafe { while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() { DispatchMessageW(&m); } }
        for o in p.pump("Cosmos Music") {
            match o {
                Out::NeedToken => { log("Spotify's player loaded"); p.command("check"); p.token("none"); end = start.elapsed() + std::time::Duration::from_secs(8); }
                Out::Failed(e) => { log(&e.text); end = start.elapsed(); }
                _ => {}
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    log("finished");
    p.stop();
}
