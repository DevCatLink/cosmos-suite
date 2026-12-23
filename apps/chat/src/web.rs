//! WebView2 plumbing: the environment, one controller per tab (in the tab's account profile), the
//! internal Settings page, and the per-tab event wiring.
//!
//! Account isolation: every account is its own WebView2 *profile* inside one user data folder
//! (%LOCALAPPDATA%\GalaxyStudio\Chat\WebView2). Profiles have separate cookies and storage, so two tabs
//! can be signed in to two different Claude accounts at the same time. The app never scripts or reads
//! claude.ai pages: tabs get no web-message channel and no host objects.
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::*;
use windows::Win32::Foundation::{HWND, RECT};
use windows::core::{BOOL, HSTRING, Interface, PCWSTR, PWSTR};

use crate::events::{Ev, TabId, post, shortcut};
use crate::policy;
use crate::util::{data_dir, file_name, open_external, url_host};

pub struct Web {
    pub ctl: ICoreWebView2Controller,
    pub wv: ICoreWebView2,
}

impl Web {
    pub fn close(&self) { unsafe { let _ = self.ctl.Close(); } }
    pub fn set_bounds(&self, r: RECT) { unsafe { let _ = self.ctl.SetBounds(r); } }
    pub fn set_visible(&self, v: bool) { unsafe { let _ = self.ctl.SetIsVisible(v); } }
    pub fn focus(&self) { unsafe { let _ = self.ctl.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC); } }
    pub fn reload(&self) { unsafe { let _ = self.wv.Reload(); } }
    pub fn set_zoom(&self, pct: u32) { unsafe { let _ = self.ctl.SetZoomFactor(pct as f64 / 100.0); } }
    pub fn parent_moved(&self) { unsafe { let _ = self.ctl.NotifyParentWindowPositionChanged(); } }
    pub fn navigate(&self, url: &str) { unsafe { let _ = self.wv.Navigate(&HSTRING::from(url)); } }

    /// Hidden tabs ask the runtime to trim memory; the visible one gets the normal budget back.
    pub fn set_low_memory(&self, low: bool) {
        if let Ok(w19) = self.wv.cast::<ICoreWebView2_19>() {
            let level = if low { COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW } else { COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL };
            unsafe { let _ = w19.SetMemoryUsageTargetLevel(level); }
        }
    }

    /// Suspends a hidden tab (scripts and timers stop; the runtime frees what it can). The result is posted.
    pub fn try_suspend(&self, tab: TabId) -> bool {
        let Ok(w3) = self.wv.cast::<ICoreWebView2_3>() else { return false };
        let h = TrySuspendCompletedHandler::create(Box::new(move |hr, ok| {
            post(Ev::Slept(tab, hr.is_ok() && ok));
            Ok(())
        }));
        unsafe { w3.TrySuspend(&h).is_ok() }
    }

    pub fn resume(&self) {
        if let Ok(w3) = self.wv.cast::<ICoreWebView2_3>() { unsafe { let _ = w3.Resume(); } }
    }

    pub fn url(&self) -> String {
        let mut p = PWSTR::null();
        unsafe { if self.wv.Source(&mut p).is_ok() { take_pwstr(p) } else { String::new() } }
    }

    pub fn profile(&self) -> Option<ICoreWebView2Profile> {
        unsafe { self.wv.cast::<ICoreWebView2_13>().ok()?.Profile().ok() }
    }

    pub fn set_scheme(&self, scheme: &str) {
        if let Some(p) = self.profile() {
            let s = match scheme {
                "light" => COREWEBVIEW2_PREFERRED_COLOR_SCHEME_LIGHT,
                "auto" => COREWEBVIEW2_PREFERRED_COLOR_SCHEME_AUTO,
                _ => COREWEBVIEW2_PREFERRED_COLOR_SCHEME_DARK,
            };
            unsafe { let _ = p.SetPreferredColorScheme(s); }
        }
    }

    /// The main frame's id, used by perf mode to attribute renderer processes to tabs.
    pub fn frame_id(&self) -> Option<u32> {
        let w20 = self.wv.cast::<ICoreWebView2_20>().ok()?;
        let mut id = 0u32;
        unsafe { w20.FrameId(&mut id).ok()? };
        Some(id)
    }
}

/// `args`: AdditionalBrowserArguments for the memory saver mode (see memory.rs).
pub fn create_env(generation: u32, args: &str) -> windows::core::Result<()> {
    let folder = data_dir().join("WebView2");
    let _ = std::fs::create_dir_all(&folder);
    let folder = HSTRING::from(folder.as_os_str());
    let h = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(move |hr, env| {
        let res = hr.and_then(|_| env.ok_or_else(|| windows::core::Error::from(windows::Win32::Foundation::E_POINTER)));
        if let Ok(e5) = res.as_ref().map(|e| e.cast::<ICoreWebView2Environment5>())
            && let Ok(e5) = e5
        {
            let mut tok = 0i64;
            let h = BrowserProcessExitedEventHandler::create(Box::new(move |_, _| { post(Ev::EngineExited(generation)); Ok(()) }));
            unsafe { let _ = e5.add_BrowserProcessExited(&h, &mut tok); }
        }
        post(Ev::EnvReady(generation, res));
        Ok(())
    }));
    let options = CoreWebView2EnvironmentOptions::default();
    unsafe {
        options.set_additional_browser_arguments(args.to_string());
        // Minimum runtime we need (profiles, suspend, memory target). The SDK default would demand 145+.
        options.set_target_compatible_browser_version("110.0.0.0".to_string());
    }
    let options: ICoreWebView2EnvironmentOptions = options.into();
    unsafe { CreateCoreWebView2EnvironmentWithOptions(PCWSTR::null(), &folder, &options, &h) }
}

/// Creates a controller (hidden until laid out). `profile` = None uses the app's own default profile,
/// which only the internal Settings page uses. The result goes to `done`.
pub fn create_controller(
    env: &ICoreWebView2Environment,
    hwnd: HWND,
    profile: Option<&str>,
    done: impl FnOnce(windows::core::Result<ICoreWebView2Controller>) + 'static,
) -> windows::core::Result<()> {
    let h = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(move |hr, ctl| {
        done(hr.and_then(|_| ctl.ok_or_else(|| windows::core::Error::from(windows::Win32::Foundation::E_POINTER))));
        Ok(())
    }));
    unsafe {
        match profile {
            Some(name) => {
                let env10: ICoreWebView2Environment10 = env.cast()?;
                let opts = env10.CreateCoreWebView2ControllerOptions()?;
                opts.SetProfileName(&HSTRING::from(name))?;
                opts.SetIsInPrivateModeEnabled(false)?;
                env10.CreateCoreWebView2ControllerWithOptions(hwnd, &opts, &h)
            }
            None => env.CreateCoreWebView2Controller(hwnd, &h),
        }
    }
}

fn common_settings(web: &Web, messages: bool) -> windows::core::Result<()> {
    unsafe {
        let s = web.wv.Settings()?;
        s.SetAreDevToolsEnabled(false)?;
        s.SetAreHostObjectsAllowed(false)?;
        s.SetIsWebMessageEnabled(messages)?;
        s.SetIsZoomControlEnabled(true)?;
        if let Ok(s4) = s.cast::<ICoreWebView2Settings4>() {
            // The app never saves or fills passwords or form data; sign-in is typed by the user on the page.
            let _ = s4.SetIsPasswordAutosaveEnabled(false);
            let _ = s4.SetIsGeneralAutofillEnabled(false);
        }
        if let Ok(c2) = web.ctl.cast::<ICoreWebView2Controller2>() {
            // True black behind the page: no white flash while a tab loads.
            let _ = c2.SetDefaultBackgroundColor(COREWEBVIEW2_COLOR { A: 255, R: 0, G: 0, B: 0 });
        }
        let mut tok = 0i64;
        let keys = AcceleratorKeyPressedEventHandler::create(Box::new(|_, args| {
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
        }));
        web.ctl.add_AcceleratorKeyPressed(&keys, &mut tok)?;
    }
    Ok(())
}

fn uri_of_nav(args: &ICoreWebView2NavigationStartingEventArgs) -> String {
    let mut p = PWSTR::null();
    unsafe { if args.Uri(&mut p).is_ok() { take_pwstr(p) } else { String::new() } }
}

fn opened_outside(uri: &str) {
    // App links (e.g. claude://claude.ai/…) are not followed, so don't claim that something was opened.
    if !crate::util::is_external_link(uri) { return; }
    open_external(uri);
    if let Some(h) = url_host(uri) { post(Ev::Toast(format!("Opened {h} in your browser"))); }
}

/// Wires a claude.ai tab: title/URL/loading updates, the link policy, popups, crashes, focus.
pub fn setup_tab(web: &Web, tab: TabId, zoom: u32, scheme: &str) -> windows::core::Result<()> {
    common_settings(web, false)?;
    web.set_zoom(zoom);
    web.set_scheme(scheme);
    let mut tok = 0i64;
    unsafe {
        let wv = &web.wv;
        wv.add_DocumentTitleChanged(&DocumentTitleChangedEventHandler::create(Box::new(move |sender, _| {
            if let Some(s) = sender {
                let mut p = PWSTR::null();
                if s.DocumentTitle(&mut p).is_ok() { post(Ev::Title(tab, take_pwstr(p))); }
            }
            Ok(())
        })), &mut tok)?;
        wv.add_SourceChanged(&SourceChangedEventHandler::create(Box::new(move |sender, _| {
            if let Some(s) = sender {
                let mut p = PWSTR::null();
                if s.Source(&mut p).is_ok() { post(Ev::Source(tab, take_pwstr(p))); }
            }
            Ok(())
        })), &mut tok)?;
        wv.add_NavigationStarting(&NavigationStartingEventHandler::create(Box::new(move |_, args| {
            let Some(args) = args else { return Ok(()) };
            let uri = uri_of_nav(&args);
            if policy::allowed_in_tab(&uri) {
                post(Ev::Loading(tab, true));
            } else {
                args.SetCancel(true)?;
                opened_outside(&uri);
            }
            Ok(())
        })), &mut tok)?;
        wv.add_NavigationCompleted(&NavigationCompletedEventHandler::create(Box::new(move |_, _| {
            post(Ev::Loading(tab, false));
            Ok(())
        })), &mut tok)?;
        wv.add_NewWindowRequested(&NewWindowRequestedEventHandler::create(Box::new(move |_, args| {
            let Some(args) = args else { return Ok(()) };
            let mut p = PWSTR::null();
            args.Uri(&mut p)?;
            let uri = take_pwstr(p);
            if policy::allowed_in_tab(&uri) {
                // Sign-in popups (and claude.ai links with target=_blank) become a tab in the same account,
                // so window.opener keeps working for the sign-in flow.
                let deferral = args.GetDeferral()?;
                post(Ev::NewWindow { tab, uri, args, deferral });
            } else {
                args.SetHandled(true)?;
                opened_outside(&uri);
            }
            Ok(())
        })), &mut tok)?;
        wv.add_WindowCloseRequested(&WindowCloseRequestedEventHandler::create(Box::new(move |_, _| {
            post(Ev::CloseReq(tab));
            Ok(())
        })), &mut tok)?;
        wv.add_ProcessFailed(&ProcessFailedEventHandler::create(Box::new(move |_, args| {
            let Some(args) = args else { return Ok(()) };
            let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
            args.ProcessFailedKind(&mut kind)?;
            if kind == COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED {
                post(Ev::BrowserGone);
            } else if kind == COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED {
                post(Ev::RendererGone(tab));
            } else if kind == COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_UNRESPONSIVE {
                post(Ev::Unresponsive(tab)); // only busy: it may recover, and a reload would lose a typed draft
            }
            Ok(())
        })), &mut tok)?;
        web.ctl.add_GotFocus(&FocusChangedEventHandler::create(Box::new(move |_, _| {
            post(Ev::Focused(tab));
            Ok(())
        })), &mut tok)?;
        // Downloads keep WebView2's default folder (Downloads) but show our own toast with "Show"
        // instead of Edge's download flyout. Only the browser's download event is used: nothing is
        // read from or added to the page.
        if let Ok(wv4) = wv.cast::<ICoreWebView2_4>() {
            let _ = wv4.add_DownloadStarting(&DownloadStartingEventHandler::create(Box::new(|_, args| {
                let Some(args) = args else { return Ok(()) };
                args.SetHandled(true)?;
                let mut p = PWSTR::null();
                let path = if args.ResultFilePath(&mut p).is_ok() { take_pwstr(p) } else { String::new() };
                post(Ev::Toast(format!("Downloading {}…", file_name(&path))));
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
                            post(Ev::Toast(format!("Download failed: {}", file_name(&path))));
                        }
                        Ok(())
                    })), &mut t);
                }
                Ok(())
            })), &mut tok);
        }
    }
    Ok(())
}

/// Wires the internal Settings page: our own HTML, the only webview with a message channel.
pub fn setup_settings(web: &Web, scheme: &str) -> windows::core::Result<()> {
    common_settings(web, true)?;
    web.set_scheme(scheme);
    let mut tok = 0i64;
    unsafe {
        web.wv.add_NavigationStarting(&NavigationStartingEventHandler::create(Box::new(|_, args| {
            let Some(args) = args else { return Ok(()) };
            let uri = uri_of_nav(&args);
            let s = crate::util::url_scheme(&uri);
            if s != "about" && s != "data" {
                args.SetCancel(true)?;
                open_external(&uri);
            }
            Ok(())
        })), &mut tok)?;
        web.wv.add_NewWindowRequested(&NewWindowRequestedEventHandler::create(Box::new(|_, args| {
            if let Some(args) = args {
                args.SetHandled(true)?;
                let mut p = PWSTR::null();
                if args.Uri(&mut p).is_ok() { open_external(&take_pwstr(p)); }
            }
            Ok(())
        })), &mut tok)?;
        web.wv.add_WebMessageReceived(&WebMessageReceivedEventHandler::create(Box::new(|_, args| {
            let Some(args) = args else { return Ok(()) };
            let mut p = PWSTR::null();
            if args.TryGetWebMessageAsString(&mut p).is_ok()
                && let Ok(v) = serde_json::from_str::<serde_json::Value>(&take_pwstr(p)) { post(Ev::SettingsMsg(v)); }
            Ok(())
        })), &mut tok)?;
    }
    Ok(())
}

pub fn post_json(web: &Web, json: &str) {
    unsafe { let _ = web.wv.PostWebMessageAsJson(&HSTRING::from(json)); }
}

pub fn navigate_to_string(web: &Web, html: &str) {
    unsafe { let _ = web.wv.NavigateToString(&HSTRING::from(html)); }
}

/// Removing an account: clear everything stored in its profile, then delete the profile itself.
/// Runs on a hidden controller opened on that profile.
pub fn wipe_profile(profile: String, ctl: ICoreWebView2Controller) {
    let Ok(wv) = (unsafe { ctl.CoreWebView2() }) else { unsafe { let _ = ctl.Close(); } return };
    let web = Web { ctl: ctl.clone(), wv };
    web.set_visible(false);
    let Some(p2) = web.profile().and_then(|p| p.cast::<ICoreWebView2Profile2>().ok()) else {
        post(Ev::WipeCleared { profile, ctl, cleared: false });
        return;
    };
    let (ctl2, profile2) = (ctl.clone(), profile.clone());
    let h = ClearBrowsingDataCompletedHandler::create(Box::new(move |hr| {
        post(Ev::WipeCleared { profile: profile2, ctl: ctl2, cleared: hr.is_ok() });
        Ok(())
    }));
    if unsafe { p2.ClearBrowsingDataAll(&h) }.is_err() { post(Ev::WipeCleared { profile, ctl, cleared: false }); }
}

/// True when the runtime accepted the deletion.
pub fn delete_profile(ctl: ICoreWebView2Controller) -> bool {
    let mut deleted = false;
    unsafe {
        if let Ok(wv) = ctl.CoreWebView2()
            && let Ok(p8) = wv.cast::<ICoreWebView2_13>().and_then(|w| w.Profile()).and_then(|p| p.cast::<ICoreWebView2Profile8>())
        {
            deleted = p8.Delete().is_ok(); // closes every webview on that profile and removes its folder
        }
        let _ = ctl.Close();
    }
    deleted
}

/// Process list for perf mode: pid, kind and the frames each renderer hosts.
pub fn request_process_info(env: &ICoreWebView2Environment) {
    if let Ok(e13) = env.cast::<ICoreWebView2Environment13>() {
        let h = GetProcessExtendedInfosCompletedHandler::create(Box::new(|hr, list| {
            let mut rows = Vec::new();
            if let (Ok(()), Some(list)) = (hr, list) {
                unsafe {
                    let mut n = 0u32;
                    let _ = list.Count(&mut n);
                    for i in 0..n {
                        let Ok(ext) = list.GetValueAtIndex(i) else { continue };
                        let Ok(info) = ext.ProcessInfo() else { continue };
                        let mut pid = 0i32;
                        let _ = info.ProcessId(&mut pid);
                        let mut kind = COREWEBVIEW2_PROCESS_KIND::default();
                        let _ = info.Kind(&mut kind);
                        let mut frames = Vec::new();
                        if let Ok(fs) = ext.AssociatedFrameInfos()
                            && let Ok(it) = fs.GetIterator()
                        {
                            let mut has = BOOL(0);
                            let _ = it.HasCurrent(&mut has);
                            while has.as_bool() {
                                if let Ok(fi) = it.GetCurrent().and_then(|f| f.cast::<ICoreWebView2FrameInfo2>()) {
                                    let mut id = 0u32;
                                    if fi.FrameId(&mut id).is_ok() { frames.push(id); }
                                }
                                if it.MoveNext(&mut has).is_err() { break; }
                            }
                        }
                        rows.push(crate::perf::ProcRow { pid: pid as u32, kind: kind.0, frames });
                    }
                }
            }
            post(Ev::ProcInfo(rows));
            Ok(())
        }));
        unsafe { let _ = e13.GetProcessExtendedInfos(&h); }
    }
}

