//! WebView2 plumbing: the environment, the one controller that shows Discord, and its event wiring.
//!
//! What this app does with the page:
//! * no script injection except the few lines that look at and press Discord's five call buttons and read the call's channel name (call.rs), no host objects, no web-message channel, no DevTools;
//! * the Cosmos look (look.rs, can be switched off) adds one style sheet and nothing else;
//! * microphone, camera and screen sharing are for discord.com only, and WebView2 asks the user first;
//! * otherwise read from the browser, never from the page: the document title (only for the number of mentions),
//!   navigation URLs (for the link policy), download paths, and notifications the page itself asked to
//!   show (title/body go straight into a Windows toast; nothing is stored or logged).
use std::cell::Cell;

use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::*;
use windows::Win32::Foundation::RECT;
use windows::Win32::Foundation::HWND;
use windows::core::{HSTRING, Interface, PCWSTR, PWSTR, w};

use crate::events::{Ev, post, shortcut};
use crate::look;
use crate::policy;
use crate::util::{data_dir, downloads_dir, file_name, open_external, url_host};

thread_local! {
    /// Notifications switched on in the settings. Read by the PermissionRequested handler, which must not
    /// touch the App (it can run while the App is busy).
    static NOTIFS_ON: Cell<bool> = const { Cell::new(true) };
    /// The runtime raises NotificationReceived (ICoreWebView2_24): we show the toasts ourselves.
    static NATIVE_NOTIFS: Cell<bool> = const { Cell::new(false) };
    /// `open_home` has got as far as loading the page.
    static HOME_SENT: Cell<bool> = const { Cell::new(false) };
}

/// Starting WebView2 failed because a browser process with other options still runs on our profile.
pub fn is_options_mismatch(e: &windows::core::Error) -> bool {
    e.code() == windows::Win32::Foundation::ERROR_INVALID_STATE.to_hresult()
}

pub fn set_notifications(on: bool) { NOTIFS_ON.with(|n| n.set(on)); }

pub struct Web {
    pub ctl: ICoreWebView2Controller,
    pub wv: ICoreWebView2,
}

impl Web {
    pub fn close(&self) { unsafe { let _ = self.ctl.Close(); } }
    pub fn set_bounds(&self, r: RECT) { unsafe { let _ = self.ctl.SetBounds(r); } }
    pub fn set_visible(&self, v: bool) { unsafe { let _ = self.ctl.SetIsVisible(v); } }
    pub fn focus(&self) { unsafe { let _ = self.ctl.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC); } }
    /// Loads the page again; Discord itself if something else is shown (the window has no back button).
    pub fn reload(&self) {
        if policy::is_discord(&self.address()) { unsafe { let _ = self.wv.Reload(); } } else { self.navigate(policy::home()); }
    }
    pub fn set_zoom(&self, pct: u32) { unsafe { let _ = self.ctl.SetZoomFactor(pct as f64 / 100.0); } }
    pub fn parent_moved(&self) { unsafe { let _ = self.ctl.NotifyParentWindowPositionChanged(); } }
    pub fn navigate(&self, url: &str) { unsafe { let _ = self.wv.Navigate(&HSTRING::from(url)); } }

    /// Lets the runtime trim memory after a while in the tray. (TrySuspend is never used: a suspended page
    /// would stop calls, messages and notifications.)
    pub fn set_low_memory(&self, low: bool) {
        if let Ok(w19) = self.wv.cast::<ICoreWebView2_19>() {
            let level = if low { COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW } else { COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL };
            unsafe { let _ = w19.SetMemoryUsageTargetLevel(level); }
        }
    }

    /// Address of the page without its query.
    pub fn address(&self) -> String {
        let mut p = PWSTR::null();
        let u = if unsafe { self.wv.Source(&mut p) }.is_ok() { take_pwstr(p) } else { String::new() };
        u.split(['?', '#']).next().unwrap_or("").to_string()
    }
    /// The page is Discord's app with somebody signed in, not its sign-in.
    pub fn signed_in(&self) -> bool { self.address().starts_with("https://discord.com/channels/") }
    pub fn on_discord(&self) -> bool { policy::is_discord(&self.address()) }
    /// Looks at Discord's call buttons and presses at most one (call.rs).
    pub fn call_buttons(&self, press: Option<crate::call::Press>) {
        use crate::call::{click_params, clicked, script, seen};
        let sent = if let Some(p) = press {
            let h = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |hr, json| {
                post(Ev::Call { seen: hr.ok().and_then(|_| clicked(&json)), press });
                Ok(())
            }));
            unsafe { self.wv.CallDevToolsProtocolMethod(w!("Runtime.evaluate"), &HSTRING::from(click_params(p)), &h) }
        } else {
            let h = ExecuteScriptCompletedHandler::create(Box::new(move |hr, json| {
                post(Ev::Call { seen: hr.ok().and_then(|_| seen(&json)), press });
                Ok(())
            }));
            unsafe { self.wv.ExecuteScript(&HSTRING::from(script(None)), &h) }
        };
        if sent.is_err() { post(Ev::Call { seen: None, press }); }
    }
    /// Serves our own check page (`--check-notification` only) from `dir`.
    pub fn serve_check_page(&self, dir: &std::path::Path) -> bool {
        let Ok(w3) = self.wv.cast::<ICoreWebView2_3>() else { return false };
        unsafe { w3.SetVirtualHostNameToFolderMapping(&HSTRING::from(policy::CHECK_HOST), &HSTRING::from(dir.as_os_str()), COREWEBVIEW2_HOST_RESOURCE_ACCESS_KIND_DENY).is_ok() }
    }
    pub fn can_share_screen(&self) -> bool { self.wv.cast::<ICoreWebView2_27>().is_ok() }

    pub fn muted(&self) -> bool {
        let mut on = windows::core::BOOL(0);
        if let Ok(w8) = self.wv.cast::<ICoreWebView2_8>() { unsafe { let _ = w8.IsMuted(&mut on); } }
        on.as_bool()
    }
    pub fn set_muted(&self, on: bool) { if let Ok(w8) = self.wv.cast::<ICoreWebView2_8>() { unsafe { let _ = w8.SetIsMuted(on); } } }

    /// Saves a picture of the page (`--check` only, where nobody is signed in).
    pub fn capture(&self, path: &std::path::Path, done: impl FnOnce(bool) + 'static) -> windows::core::Result<()> {
        use windows::Win32::System::Com::{STGM_CREATE, STGM_WRITE};
        unsafe {
            let stream = windows::Win32::UI::Shell::SHCreateStreamOnFileEx(&HSTRING::from(path.as_os_str()), (STGM_CREATE | STGM_WRITE).0, 0x80, true, None)?;
            let s = stream.clone();
            let h = CapturePreviewCompletedHandler::create(Box::new(move |hr| {
                let ok = hr.is_ok() && s.Commit(windows::Win32::System::Com::STGC_DEFAULT).is_ok();
                done(ok);
                Ok(())
            }));
            self.wv.CapturePreview(COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG, &stream, &h)
        }
    }

    /// Puts the Cosmos look on or off, allows (or blocks) notifications for Discord in the browser
    /// profile, then loads it: both only count for pages loaded afterwards. About notifications: the page
    /// only asks for this permission after a click on its own banner. This is the browser's own site
    /// setting; nothing on the page is touched. The page is loaded once the setting is stored, because it
    /// reads the permission while it starts.
    pub fn open_home(&self, galaxy_look: bool) {
        HOME_SENT.with(|h| h.set(false));
        let web = Web { ctl: self.ctl.clone(), wv: self.wv.clone() };
        look::apply(self.profile(), galaxy_look, move |ok| {
            post(Ev::LookDone(ok));
            let wv = web.wv.clone();
            let go = move || {
                HOME_SENT.with(|h| h.set(true));
                unsafe { let _ = wv.Navigate(&HSTRING::from(policy::home())); }
            };
            let then = go.clone();
            if !web.set_notification_permission(then) { go(); }
        });
    }

    /// The profile didn't answer `open_home`: load the page as it is.
    pub fn open_home_now(&self) {
        if !HOME_SENT.with(|h| h.replace(true)) { self.navigate(policy::home()); }
    }

    /// The switch in the settings: the page is loaded again, because styles are added while it loads.
    pub fn switch_look(&self, on: bool) {
        let wv = self.wv.clone();
        look::apply(self.profile(), on, move |ok| {
            post(Ev::LookDone(ok));
            if ok { unsafe { let _ = wv.Reload(); } }
        });
    }

    /// False when the runtime is too old for it (`done` isn't called then).
    pub fn set_notification_permission(&self, done: impl FnOnce() + 'static) -> bool {
        let Some(p4) = self.profile().and_then(|p| p.cast::<ICoreWebView2Profile4>().ok()) else { return false };
        // when we get the notifications ourselves, the switch filters them in App::on_notification
        let on = NOTIFS_ON.with(|n| n.get()) || NATIVE_NOTIFS.with(|n| n.get());
        let state = if on { COREWEBVIEW2_PERMISSION_STATE_ALLOW } else { COREWEBVIEW2_PERMISSION_STATE_DENY };
        let h = SetPermissionStateCompletedHandler::create(Box::new(move |_| { done(); Ok(()) }));
        let origin = HSTRING::from(policy::origin());
        unsafe { p4.SetPermissionState(COREWEBVIEW2_PERMISSION_KIND_NOTIFICATIONS, &origin, state, &h).is_ok() }
    }

    pub fn profile(&self) -> Option<ICoreWebView2Profile> {
        unsafe { self.wv.cast::<ICoreWebView2_13>().ok()?.Profile().ok() }
    }

    /// Sign out: delete everything Discord stored in this profile (cookies, local storage, caches). `Ev::Cleared` follows.
    pub fn clear_profile(&self) -> bool {
        let Some(p2) = self.profile().and_then(|p| p.cast::<ICoreWebView2Profile2>().ok()) else { return false };
        let h = ClearBrowsingDataCompletedHandler::create(Box::new(|hr| { post(Ev::Cleared(hr.is_ok())); Ok(()) }));
        unsafe { p2.ClearBrowsingDataAll(&h).is_ok() }
    }
}

/// Starts the WebView2 browser process for %LOCALAPPDATA%\GalaxyStudio\Lounge\WebView2 (async:
/// `Ev::EnvReady` follows, the window paints its skeleton meanwhile). `extensions`: needed for the Galaxy
/// look; no other extension can get in, the window has no page or button to add one.
pub fn create_env(extensions: bool) -> windows::core::Result<()> {
    let folder = data_dir().join("WebView2");
    let _ = std::fs::create_dir_all(&folder);
    let folder = HSTRING::from(folder.as_os_str());
    let h = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(move |hr, env| {
        post(Ev::EnvReady(hr.and_then(|_| env.ok_or_else(|| windows::core::Error::from(windows::Win32::Foundation::E_POINTER)))));
        Ok(())
    }));
    let options = CoreWebView2EnvironmentOptions::default();
    unsafe {
        // Spell checking follows the accept languages: German first, English second (Windows' own spell
        // checker does the work). The UI language of WebView2 itself stays the Windows one.
        // Autoplay: without it an incoming call can't ring before the first click after a start in the tray.
        options.set_additional_browser_arguments("--accept-lang=de-DE,de,en-US,en --autoplay-policy=no-user-gesture-required".to_string());
        // Minimum runtime we need (profiles, memory target). The SDK default would demand 145+.
        options.set_target_compatible_browser_version("110.0.0.0".to_string());
        options.set_are_browser_extensions_enabled(extensions);
    }
    let options: ICoreWebView2EnvironmentOptions = options.into();
    unsafe { CreateCoreWebView2EnvironmentWithOptions(PCWSTR::null(), &folder, &options, &h) }
}

/// A start that failed at once is reported like one that failed later.
pub fn post_start_error(e: windows::core::Error) { post(Ev::EnvReady(Err(e))); }

pub fn create_controller(env: &ICoreWebView2Environment, hwnd: HWND) -> windows::core::Result<()> {
    let h = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(move |hr, ctl| {
        post(Ev::CtlReady(hr.and_then(|_| ctl.ok_or_else(|| windows::core::Error::from(windows::Win32::Foundation::E_POINTER)))));
        Ok(())
    }));
    unsafe { env.CreateCoreWebView2Controller(hwnd, &h) }
}

fn nav_uri(args: &ICoreWebView2NavigationStartingEventArgs) -> String {
    let mut p = PWSTR::null();
    unsafe { if args.Uri(&mut p).is_ok() { take_pwstr(p) } else { String::new() } }
}

fn opened_outside(uri: &str) {
    if open_external(uri)
        && let Some(h) = url_host(uri) { post(Ev::Hint(format!("Opened {h} in your browser"))); }
}

/// Wires the Discord view. Returns whether the runtime delivers notifications to us (ICoreWebView2_24).
pub fn setup(web: &Web, zoom: u32) -> windows::core::Result<bool> {
    unsafe {
        let s = web.wv.Settings()?;
        s.SetAreDevToolsEnabled(false)?;
        s.SetAreHostObjectsAllowed(false)?;
        s.SetIsWebMessageEnabled(false)?;
        s.SetIsStatusBarEnabled(false)?;
        // Ctrl +/-/0 are ours (saved zoom); the right-click menu stays (copy, paste, spelling suggestions).
        s.SetIsZoomControlEnabled(false)?;
        if let Ok(s4) = s.cast::<ICoreWebView2Settings4>() {
            // Discord keeps the sign-in itself: no passwords or form data are saved.
            let _ = s4.SetIsPasswordAutosaveEnabled(false);
            let _ = s4.SetIsGeneralAutofillEnabled(false);
        }
        if let Ok(c2) = web.ctl.cast::<ICoreWebView2Controller2>() {
            // True black behind the page: no white flash while Discord loads.
            let _ = c2.SetDefaultBackgroundColor(COREWEBVIEW2_COLOR { A: 255, R: 0, G: 0, B: 0 });
        }
        if let Ok(c4) = web.ctl.cast::<ICoreWebView2Controller4>() {
            // Files dropped onto the page go to the chat (Discord's own drop handling).
            let _ = c4.SetAllowExternalDrop(true);
        }
        if let Some(p) = web.profile() {
            let _ = p.SetPreferredColorScheme(COREWEBVIEW2_PREFERRED_COLOR_SCHEME_DARK);
            let _ = p.SetDefaultDownloadFolderPath(&HSTRING::from(downloads_dir().as_os_str()));
        }
        web.set_zoom(zoom);

        let mut tok = 0i64;
        web.ctl.add_AcceleratorKeyPressed(&AcceleratorKeyPressedEventHandler::create(Box::new(|_, args| {
            let Some(args) = args else { return Ok(()) };
            let mut kind = COREWEBVIEW2_KEY_EVENT_KIND::default();
            args.KeyEventKind(&mut kind)?;
            if kind != COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN && kind != COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN { return Ok(()); }
            let mut vk = 0u32;
            args.VirtualKey(&mut vk)?;
            let mut st = COREWEBVIEW2_PHYSICAL_KEY_STATUS::default();
            args.PhysicalKeyStatus(&mut st)?;
            if let Some(cmd) = shortcut(vk, st.WasKeyDown.as_bool()) {
                args.SetHandled(true)?;
                post(Ev::Cmd(cmd));
            }
            Ok(())
        })), &mut tok)?;

        let wv = &web.wv;
        wv.add_DocumentTitleChanged(&DocumentTitleChangedEventHandler::create(Box::new(|sender, _| {
            if let Some(s) = sender {
                let mut p = PWSTR::null();
                if s.DocumentTitle(&mut p).is_ok() { post(Ev::Title(take_pwstr(p))); }
            }
            Ok(())
        })), &mut tok)?;
        wv.add_NavigationStarting(&NavigationStartingEventHandler::create(Box::new(|sender, args| {
            let Some(args) = args else { return Ok(()) };
            let uri = nav_uri(&args);
            if policy::home_instead(&uri) {
                args.SetCancel(true)?;
                if let Some(s) = sender { s.Navigate(&HSTRING::from(policy::home()))?; }
            } else if !policy::allowed_in_window(&uri) {
                args.SetCancel(true)?;
                opened_outside(&uri);
            }
            Ok(())
        })), &mut tok)?;
        wv.add_NavigationCompleted(&NavigationCompletedEventHandler::create(Box::new(|_, args| {
            let mut ok = windows::core::BOOL(1);
            let mut why = COREWEBVIEW2_WEB_ERROR_STATUS::default();
            if let Some(a) = args {
                let _ = a.IsSuccess(&mut ok);
                let _ = a.WebErrorStatus(&mut why);
            }
            // a link we sent to the browser: the page stays as it is, nothing was loaded
            if !ok.as_bool() && why == COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED { return Ok(()); }
            // only connection errors count as offline
            let offline = !ok.as_bool() && [
                COREWEBVIEW2_WEB_ERROR_STATUS_DISCONNECTED, COREWEBVIEW2_WEB_ERROR_STATUS_HOST_NAME_NOT_RESOLVED,
                COREWEBVIEW2_WEB_ERROR_STATUS_CANNOT_CONNECT, COREWEBVIEW2_WEB_ERROR_STATUS_SERVER_UNREACHABLE,
                COREWEBVIEW2_WEB_ERROR_STATUS_TIMEOUT, COREWEBVIEW2_WEB_ERROR_STATUS_CONNECTION_ABORTED,
                COREWEBVIEW2_WEB_ERROR_STATUS_CONNECTION_RESET,
            ].contains(&why);
            post(Ev::NavDone(offline));
            Ok(())
        })), &mut tok)?;
        wv.add_NewWindowRequested(&NewWindowRequestedEventHandler::create(Box::new(|sender, args| {
            let Some(args) = args else { return Ok(()) };
            let mut p = PWSTR::null();
            args.Uri(&mut p)?;
            let uri = take_pwstr(p);
            if policy::is_popout(&uri) { return Ok(()); }
            args.SetHandled(true)?; // no other WebView2 popup window: it would escape the link policy
            if policy::new_window_in_app(&uri) {
                if let Some(s) = sender { let _ = s.Navigate(&HSTRING::from(uri.as_str())); }
            } else if uri.starts_with("blob:") || uri.starts_with("data:") {
                post(Ev::Hint("Use Download to open this file".into()));
            } else {
                opened_outside(&uri);
            }
            Ok(())
        })), &mut tok)?;
        // Notifications: allowed for Discord (when switched on, or always when we filter them ourselves).
        // Microphone and camera: Discord gets WebView2's own prompt, so the user decides (the answer is
        // remembered); pages embedded in it, such as activities, never get them.
        wv.add_PermissionRequested(&PermissionRequestedEventHandler::create(Box::new(|_, args| {
            let Some(args) = args else { return Ok(()) };
            let mut kind = COREWEBVIEW2_PERMISSION_KIND::default();
            args.PermissionKind(&mut kind)?;
            if kind == COREWEBVIEW2_PERMISSION_KIND_NOTIFICATIONS {
                let mut p = PWSTR::null();
                args.Uri(&mut p)?;
                let on = NOTIFS_ON.with(|n| n.get()) || NATIVE_NOTIFS.with(|n| n.get());
                let state = if on && policy::is_discord(&take_pwstr(p)) { COREWEBVIEW2_PERMISSION_STATE_ALLOW } else { COREWEBVIEW2_PERMISSION_STATE_DENY };
                args.SetState(state)?;
            } else if kind == COREWEBVIEW2_PERMISSION_KIND_MICROPHONE || kind == COREWEBVIEW2_PERMISSION_KIND_CAMERA {
                let mut p = PWSTR::null();
                args.Uri(&mut p)?;
                if !policy::is_discord(&take_pwstr(p)) { args.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY)?; }
            }
            Ok(())
        })), &mut tok)?;
        // Screen sharing: WebView2 shows the picker (screen, window, with sound); only Discord may ask.
        if let Ok(w27) = wv.cast::<ICoreWebView2_27>() {
            let _ = w27.add_ScreenCaptureStarting(&ScreenCaptureStartingEventHandler::create(Box::new(|_, args| {
                let Some(args) = args else { return Ok(()) };
                let mut p = PWSTR::null();
                let from = args.OriginalSourceFrameInfo().and_then(|f| f.Source(&mut p)).map(|_| take_pwstr(p));
                if !from.is_ok_and(|u| policy::is_discord(&u)) { args.SetCancel(true)?; }
                Ok(())
            })), &mut tok);
        }
        // The page looks for the official desktop app: it isn't wanted here, and no question about it either.
        if let Ok(w18) = wv.cast::<ICoreWebView2_18>() {
            let _ = w18.add_LaunchingExternalUriScheme(&LaunchingExternalUriSchemeEventHandler::create(Box::new(|_, args| {
                let Some(args) = args else { return Ok(()) };
                let mut p = PWSTR::null();
                args.Uri(&mut p)?;
                if policy::is_desktop_handover(&take_pwstr(p)) { args.SetCancel(true)?; }
                Ok(())
            })), &mut tok);
        }
        if let Ok(w8) = wv.cast::<ICoreWebView2_8>() {
            let _ = w8.add_IsDocumentPlayingAudioChanged(&IsDocumentPlayingAudioChangedEventHandler::create(Box::new(|sender, _| {
                let mut on = windows::core::BOOL(0);
                if let Some(s) = sender.and_then(|s| s.cast::<ICoreWebView2_8>().ok()) { s.IsDocumentPlayingAudio(&mut on)?; }
                post(Ev::Audio(on.as_bool()));
                Ok(())
            })), &mut tok);
        }
        wv.add_ContainsFullScreenElementChanged(&ContainsFullScreenElementChangedEventHandler::create(Box::new(|sender, _| {
            let mut on = windows::core::BOOL(0);
            if let Some(s) = sender { s.ContainsFullScreenElement(&mut on)?; }
            post(Ev::PageFullscreen(on.as_bool()));
            Ok(())
        })), &mut tok)?;
        let native = match wv.cast::<ICoreWebView2_24>() {
            Ok(w24) => {
                w24.add_NotificationReceived(&NotificationReceivedEventHandler::create(Box::new(|_, args| {
                    let Some(args) = args else { return Ok(()) };
                    let mut p = PWSTR::null();
                    args.SenderOrigin(&mut p)?;
                    if !policy::is_discord(&take_pwstr(p)) { return Ok(()); }
                    args.SetHandled(true)?; // no WebView2 default toast: ours (or none, when switched off)
                    post(Ev::Notification(args.Notification()?));
                    Ok(())
                })), &mut tok).is_ok()
            }
            Err(_) => false,
        };
        NATIVE_NOTIFS.with(|n| n.set(native));
        wv.add_ProcessFailed(&ProcessFailedEventHandler::create(Box::new(|_, args| {
            let Some(args) = args else { return Ok(()) };
            let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
            args.ProcessFailedKind(&mut kind)?;
            if kind == COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED {
                post(Ev::BrowserGone);
            } else if kind == COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED {
                post(Ev::RendererGone { hung: false });
            } else if kind == COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_UNRESPONSIVE {
                post(Ev::RendererGone { hung: true });
            }
            Ok(())
        })), &mut tok)?;
        // Downloads land in Downloads (profile default folder, set above). Edge's download flyout is
        // replaced by our Windows toast "Saved … · Open · Show in folder".
        if let Ok(wv4) = wv.cast::<ICoreWebView2_4>() {
            let _ = wv4.add_DownloadStarting(&DownloadStartingEventHandler::create(Box::new(|_, args| {
                let Some(args) = args else { return Ok(()) };
                args.SetHandled(true)?;
                let mut p = PWSTR::null();
                let path = if args.ResultFilePath(&mut p).is_ok() { take_pwstr(p) } else { String::new() };
                post(Ev::Hint(format!("Downloading {}…", file_name(&path))));
                if let Ok(op) = args.DownloadOperation() {
                    let mut t = 0i64;
                    let _ = op.add_StateChanged(&StateChangedEventHandler::create(Box::new(move |sender, _| {
                        let Some(op) = sender else { return Ok(()) };
                        let mut st = COREWEBVIEW2_DOWNLOAD_STATE::default();
                        op.State(&mut st)?;
                        if st == COREWEBVIEW2_DOWNLOAD_STATE_COMPLETED {
                            let mut p = PWSTR::null();
                            // the final name can differ ("file (1).pdf")
                            let done = if op.ResultFilePath(&mut p).is_ok() { take_pwstr(p) } else { path.clone() };
                            post(Ev::Downloaded(done));
                        } else if st == COREWEBVIEW2_DOWNLOAD_STATE_INTERRUPTED {
                            post(Ev::DownloadFailed(path.clone()));
                        }
                        Ok(())
                    })), &mut t);
                }
                Ok(())
            })), &mut tok);
        }
        Ok(native)
    }
}

/// Text fields of a notification the page asked to show (title, body, tag, silent).
pub fn notification_fields(n: &ICoreWebView2Notification) -> (String, String, String, bool) {
    let get = |f: &dyn Fn(*mut PWSTR) -> windows::core::Result<()>| {
        let mut p = PWSTR::null();
        if f(&mut p).is_ok() { take_pwstr(p) } else { String::new() }
    };
    unsafe {
        let title = get(&|p| n.Title(p));
        let body = get(&|p| n.Body(p));
        let tag = get(&|p| n.Tag(p));
        let mut silent = windows::core::BOOL(0);
        let _ = n.IsSilent(&mut silent);
        (title, body, tag, silent.as_bool())
    }
}

/// The page may close a notification it showed (chat read elsewhere): `Ev::NotifClosed(id)` follows.
pub fn on_notification_closed(n: &ICoreWebView2Notification, id: u64) {
    let mut tok = 0i64;
    let h = NotificationCloseRequestedEventHandler::create(Box::new(move |_, _| { post(Ev::NotifClosed(id)); Ok(()) }));
    unsafe { let _ = n.add_CloseRequested(&h, &mut tok); }
}

pub fn runtime_version(env: &ICoreWebView2Environment) -> String {
    let mut p = PWSTR::null();
    if unsafe { env.BrowserVersionString(&mut p) }.is_ok() { take_pwstr(p) } else { String::new() }
}

/// WebView2 process ids, for perf mode.
pub fn process_ids(env: &ICoreWebView2Environment) -> Vec<u32> {
    let Ok(e8) = env.cast::<ICoreWebView2Environment8>() else { return Vec::new() };
    let Ok(list) = (unsafe { e8.GetProcessInfos() }) else { return Vec::new() };
    let mut pids = Vec::new();
    unsafe {
        let mut n = 0u32;
        let _ = list.Count(&mut n);
        for i in 0..n {
            if let Ok(info) = list.GetValueAtIndex(i) {
                let mut pid = 0i32;
                if info.ProcessId(&mut pid).is_ok() { pids.push(pid as u32); }
            }
        }
    }
    pids
}
