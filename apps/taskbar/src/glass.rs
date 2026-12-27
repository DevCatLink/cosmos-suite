//! One UI 9 frosted glass: real background blur behind our surfaces.
//!
//! - Popups and panels (rounded, with our own shadow in transparent margins): a Windows.UI.Composition
//!   visual tree *behind* the DirectComposition swap chain (`CreateDesktopWindowTarget(hwnd, false)`),
//!   holding one sprite with the **host backdrop brush** (what DWM blurs for in-app acrylic),
//!   clipped to the card's rounded rectangle. Our egui content draws the tint (no grain) and the 1 px
//!   highlight on top with premultiplied alpha. DWM does the blur; we do nothing per frame unless
//!   the card moves (the sprite is updated only when its rect/radius/opacity change).
//! - The edge-to-edge bar: the window-wide acrylic accent (`SetWindowCompositionAttribute`, as
//!   TranslucentTB does), which keeps blurring while the bar is inactive (the bar never is active).
//! - Off (solid #121214) when Windows' Transparency effects are off, Battery saver is on, or the
//!   "Frosted glass" switch is off.
//!
//! The WinRT interfaces are called through their vtables (indexes from the Windows SDK metadata, as
//! generated in windows-rs 0.101) instead of enabling the 1.6 MB `UI_Composition` bindings, which
//! would not compile within the shared build machine's memory.

use std::cell::RefCell;
use std::ffi::c_void;

use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Dwm::DwmSetWindowAttribute;
use windows::core::{GUID, HRESULT, HSTRING, PCSTR, w};

type P = *mut c_void;

#[repr(C)] #[derive(Clone, Copy)] struct V2 { x: f32, y: f32 }
#[repr(C)] #[derive(Clone, Copy)] struct V3 { x: f32, y: f32, z: f32 }

const IID_ICOMPOSITOR: GUID = GUID::from_u128(0xb403ca50_7f8c_4e83_985f_cc45060036d8);
const IID_ICOMPOSITOR3: GUID = GUID::from_u128(0xc9dd8ef0_6eb1_4e3c_a658_675d9c64d4ab);
const IID_ICOMPOSITOR5: GUID = GUID::from_u128(0x48ea31ad_7fcd_4076_a79c_90cc4b852c9b);
const IID_ICOMPOSITOR6: GUID = GUID::from_u128(0x7a38b2bd_cec8_4eeb_830f_d8d07aedebc3);
const IID_IDESKTOP_INTEROP: GUID = GUID::from_u128(0x29e691fa_4567_4dca_b319_d0f207eb6807);
const IID_IVISUAL: GUID = GUID::from_u128(0x117e202d_a859_4c89_873b_c2aa566788e3);
const IID_ICONTAINERVISUAL: GUID = GUID::from_u128(0x02f6bc74_ed20_4773_afe6_d49b4a93db32);
const IID_ITARGET: GUID = GUID::from_u128(0xa1bea8ba_d726_4663_8129_6b5e7927ffa6);
const IID_IBRUSH: GUID = GUID::from_u128(0xab0d7608_30c0_40e9_b568_b60a6bd1fb46);
const IID_ICLIP: GUID = GUID::from_u128(0x1ccd2a52_cfc7_4ace_9983_146bb8eb6a3c);
const IID_IGEOMETRY: GUID = GUID::from_u128(0xe985217c_6a17_4207_abd8_5fd3dd612a9d);

// vtable slots (IUnknown 0-2, IInspectable 3-5)
const COMPOSITOR_CREATE_CONTAINER_VISUAL: usize = 9;
const COMPOSITOR_CREATE_SPRITE_VISUAL: usize = 22;
const COMPOSITOR3_CREATE_HOST_BACKDROP_BRUSH: usize = 6;
const COMPOSITOR5_CREATE_ROUNDED_RECT_GEOMETRY: usize = 20;
const COMPOSITOR6_CREATE_GEOMETRIC_CLIP_WITH_GEOMETRY: usize = 7;
const INTEROP_CREATE_DESKTOP_WINDOW_TARGET: usize = 3;
const TARGET_SET_ROOT: usize = 7;
const VISUAL_SET_CLIP: usize = 15;
const VISUAL_SET_IS_VISIBLE: usize = 19;
const VISUAL_SET_OFFSET: usize = 21;
const VISUAL_SET_OPACITY: usize = 23;
const VISUAL_SET_SIZE: usize = 36;
const CONTAINER_CHILDREN: usize = 6;
const COLLECTION_INSERT_AT_TOP: usize = 9;
const SPRITE_SET_BRUSH: usize = 7;
const RRGEOM_SET_CORNER_RADIUS: usize = 7;
const RRGEOM_SET_SIZE: usize = 11;

unsafe fn slot(p: P, i: usize) -> usize { unsafe { *(*(p as *const *const usize)).add(i) } }

/// An owned COM/WinRT pointer (released on drop).
struct Obj(P);
impl Drop for Obj {
    fn drop(&mut self) {
        if !self.0.is_null() { unsafe { let f: extern "system" fn(P) -> u32 = std::mem::transmute(slot(self.0, 2)); f(self.0); } }
    }
}
impl Obj {
    fn qi(&self, iid: &GUID) -> Option<Obj> {
        let mut o: P = std::ptr::null_mut();
        let f: extern "system" fn(P, *const GUID, *mut P) -> HRESULT = unsafe { std::mem::transmute(slot(self.0, 0)) };
        (f(self.0, iid, &mut o).is_ok() && !o.is_null()).then_some(Obj(o))
    }
    /// A method returning one interface: `HRESULT f(this, out)`.
    fn make(&self, i: usize) -> Option<Obj> {
        let mut o: P = std::ptr::null_mut();
        let f: extern "system" fn(P, *mut P) -> HRESULT = unsafe { std::mem::transmute(slot(self.0, i)) };
        (f(self.0, &mut o).is_ok() && !o.is_null()).then_some(Obj(o))
    }
    fn make_with(&self, i: usize, arg: &Obj) -> Option<Obj> {
        let mut o: P = std::ptr::null_mut();
        let f: extern "system" fn(P, P, *mut P) -> HRESULT = unsafe { std::mem::transmute(slot(self.0, i)) };
        (f(self.0, arg.0, &mut o).is_ok() && !o.is_null()).then_some(Obj(o))
    }
    fn set_obj(&self, i: usize, arg: &Obj) -> bool {
        let f: extern "system" fn(P, P) -> HRESULT = unsafe { std::mem::transmute(slot(self.0, i)) };
        f(self.0, arg.0).is_ok()
    }
    fn set_v2(&self, i: usize, v: V2) { let f: extern "system" fn(P, V2) -> HRESULT = unsafe { std::mem::transmute(slot(self.0, i)) }; let _ = f(self.0, v); }
    fn set_v3(&self, i: usize, v: V3) { let f: extern "system" fn(P, V3) -> HRESULT = unsafe { std::mem::transmute(slot(self.0, i)) }; let _ = f(self.0, v); }
    fn set_f32(&self, i: usize, v: f32) { let f: extern "system" fn(P, f32) -> HRESULT = unsafe { std::mem::transmute(slot(self.0, i)) }; let _ = f(self.0, v); }
    fn set_bool(&self, i: usize, v: bool) { let f: extern "system" fn(P, bool) -> HRESULT = unsafe { std::mem::transmute(slot(self.0, i)) }; let _ = f(self.0, v); }
}

fn proc(dll: windows::core::PCWSTR, name: &[u8]) -> Option<usize> {
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
    unsafe {
        let m = LoadLibraryExW(dll, None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
        GetProcAddress(m, PCSTR(name.as_ptr())).map(|f| f as usize)
    }
}

/// The UI thread's compositor (with the DispatcherQueue WinRT composition needs on a Win32 thread).
struct Comp { c: Obj, c3: Obj, c5: Obj, c6: Obj, interop: Obj, _dq: Obj }

thread_local! {
    /// Never released: a thread_local is dropped while the process ends, when CoreMessaging has already
    /// cleaned up, and the release then crashes in there. Windows takes it back with the process.
    static COMP: RefCell<Option<Option<std::mem::ManuallyDrop<Comp>>>> = const { RefCell::new(None) };
}

fn create_comp() -> Result<Comp, String> {
    #[repr(C)] struct DqOptions { size: u32, thread_type: u32, apartment: u32 }
    let cdqc = proc(w!("CoreMessaging.dll"), b"CreateDispatcherQueueController\0").ok_or("no CoreMessaging")?;
    let cdqc: extern "system" fn(DqOptions, *mut P) -> HRESULT = unsafe { std::mem::transmute(cdqc) };
    let mut dq: P = std::ptr::null_mut();
    // DQTYPE_THREAD_CURRENT, DQTAT_COM_NONE: our own message loop pumps it
    let hr = cdqc(DqOptions { size: 12, thread_type: 2, apartment: 0 }, &mut dq);
    if hr.is_err() || dq.is_null() { return Err(format!("DispatcherQueue {:#x}", hr.0)); }
    let dq = Obj(dq);
    let act = proc(w!("combase.dll"), b"RoActivateInstance\0").ok_or("no combase")?;
    let act: extern "system" fn(P, *mut P) -> HRESULT = unsafe { std::mem::transmute(act) };
    let class = HSTRING::from("Windows.UI.Composition.Compositor");
    let mut ins: P = std::ptr::null_mut();
    let hr = act(unsafe { std::mem::transmute_copy::<HSTRING, P>(&class) }, &mut ins);
    if hr.is_err() || ins.is_null() { return Err(format!("Compositor {:#x}", hr.0)); }
    let ins = Obj(ins);
    let q = |iid: &GUID, what: &str| ins.qi(iid).ok_or_else(|| format!("no {what}"));
    Ok(Comp { c: q(&IID_ICOMPOSITOR, "ICompositor")?, c3: q(&IID_ICOMPOSITOR3, "ICompositor3")?, c5: q(&IID_ICOMPOSITOR5, "ICompositor5")?,
        c6: q(&IID_ICOMPOSITOR6, "ICompositor6")?, interop: q(&IID_IDESKTOP_INTEROP, "desktop interop")?, _dq: dq })
}

/// Set up composition on the UI thread once (false = host-backdrop glass unavailable).
pub fn init() -> bool {
    COMP.with(|c| {
        let mut c = c.borrow_mut();
        if c.is_none() {
            *c = Some(match create_comp() {
                Ok(v) => Some(std::mem::ManuallyDrop::new(v)),
                Err(e) => { crate::modules::log(&format!("Frosted glass: composition unavailable ({e}); using solid surfaces")); None }
            });
        }
        c.as_ref().is_some_and(|v| v.is_some())
    })
}

static BROKEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// A window couldn't get its backdrop: glass goes solid everywhere (a tint without blur behind
/// it would just look see-through).
pub fn mark_broken() { BROKEN.store(true, std::sync::atomic::Ordering::Relaxed); }
pub fn broken() -> bool { BROKEN.load(std::sync::atomic::Ordering::Relaxed) }

/// The blurred backdrop behind one window's card.
pub struct Backdrop {
    _target: Obj,
    _root: Obj,
    sprite: Obj,
    geom: Obj,
    last: Option<(i32, i32, i32, i32, i32, u8)>,
}

impl Backdrop {
    pub fn new(hwnd: HWND) -> Result<Self, String> {
        unsafe {
            let on: i32 = 1;
            // DWMWA_USE_HOSTBACKDROPBRUSH: let DWM produce the blurred host backdrop for this window
            let _ = DwmSetWindowAttribute(hwnd, windows::Win32::Graphics::Dwm::DWMWINDOWATTRIBUTE(17), &on as *const _ as _, 4);
        }
        COMP.with(|c| {
            let c = c.borrow();
            let Some(Some(c)) = c.as_ref() else { return Err("no compositor".to_string()) };
            let mut t: P = std::ptr::null_mut();
            let f: extern "system" fn(P, HWND, windows::core::BOOL, *mut P) -> HRESULT = unsafe { std::mem::transmute(slot(c.interop.0, INTEROP_CREATE_DESKTOP_WINDOW_TARGET)) };
            // not topmost: behind the DirectComposition swap chain (which is topmost)
            let hr = f(c.interop.0, hwnd, false.into(), &mut t);
            if hr.is_err() || t.is_null() { return Err(format!("CreateDesktopWindowTarget {:#x}", hr.0)); }
            let t = Obj(t);
            let target = t.qi(&IID_ITARGET).ok_or("target")?;
            let container = c.c.make(COMPOSITOR_CREATE_CONTAINER_VISUAL).ok_or("container")?;
            let root = container.qi(&IID_IVISUAL).ok_or("root visual")?;
            if !target.set_obj(TARGET_SET_ROOT, &root) { return Err("SetRoot".into()); }
            let sprite = c.c.make(COMPOSITOR_CREATE_SPRITE_VISUAL).ok_or("sprite")?;
            let brush = c.c3.make(COMPOSITOR3_CREATE_HOST_BACKDROP_BRUSH).ok_or("host backdrop brush")?;
            let brush = brush.qi(&IID_IBRUSH).ok_or("brush")?;
            if !sprite.set_obj(SPRITE_SET_BRUSH, &brush) { return Err("SetBrush".into()); }
            let geom = c.c5.make(COMPOSITOR5_CREATE_ROUNDED_RECT_GEOMETRY).ok_or("rounded geometry")?;
            let g = geom.qi(&IID_IGEOMETRY).ok_or("geometry")?;
            let clip = c.c6.make_with(COMPOSITOR6_CREATE_GEOMETRIC_CLIP_WITH_GEOMETRY, &g).ok_or("clip")?;
            let clip = clip.qi(&IID_ICLIP).ok_or("clip iface")?;
            let sv = sprite.qi(&IID_IVISUAL).ok_or("sprite visual")?;
            if !sv.set_obj(VISUAL_SET_CLIP, &clip) { return Err("SetClip".into()); }
            sv.set_bool(VISUAL_SET_IS_VISIBLE, false);
            let children = container.qi(&IID_ICONTAINERVISUAL).and_then(|cv| cv.make(CONTAINER_CHILDREN)).ok_or("children")?;
            if !children.set_obj(COLLECTION_INSERT_AT_TOP, &sv) { return Err("InsertAtTop".into()); }
            Ok(Backdrop { _target: t, _root: root, sprite: sv, geom, last: None })
        })
    }

    /// Put the blur under `rect` (window pixels) with `radius` px corners. Cheap when unchanged.
    pub fn show(&mut self, rect: [f32; 4], radius: f32, opacity: f32) {
        let k = (rect[0].round() as i32, rect[1].round() as i32, rect[2].round() as i32, rect[3].round() as i32, radius.round() as i32, (opacity.clamp(0.0, 1.0) * 255.0) as u8);
        if self.last == Some(k) { return; }
        let (w, h) = ((k.2 - k.0).max(0) as f32, (k.3 - k.1).max(0) as f32);
        self.sprite.set_v3(VISUAL_SET_OFFSET, V3 { x: k.0 as f32, y: k.1 as f32, z: 0.0 });
        self.sprite.set_v2(VISUAL_SET_SIZE, V2 { x: w, y: h });
        self.geom.set_v2(RRGEOM_SET_SIZE, V2 { x: w, y: h });
        let r = (k.4 as f32).min(w / 2.0).min(h / 2.0);
        self.geom.set_v2(RRGEOM_SET_CORNER_RADIUS, V2 { x: r, y: r });
        self.sprite.set_f32(VISUAL_SET_OPACITY, k.5 as f32 / 255.0);
        if self.last.is_none() { self.sprite.set_bool(VISUAL_SET_IS_VISIBLE, true); }
        self.last = Some(k);
    }

    pub fn hide(&mut self) {
        if self.last.take().is_some() { self.sprite.set_bool(VISUAL_SET_IS_VISIBLE, false); }
    }
}

// ------------------------------------------------------------------ the bar's acrylic accent

/// Window-wide acrylic blur with `tint` (ARGB) baked in, or None to switch it off.
/// Plain blur (ACCENT_ENABLE_BLURBEHIND): no acrylic noise or luminosity layer (asked for: "only the
/// live blur"); our egui content draws the tint on top. `tint` only says on/off.
pub fn set_accent(hwnd: HWND, tint: Option<u32>) -> bool { set_accent_state(hwnd, if tint.is_some() { 3 } else { 0 }, 0) }

/// SetWindowCompositionAttribute(WCA_ACCENT_POLICY): 0 off, 3 ACCENT_ENABLE_BLURBEHIND,
/// 4 ACCENT_ENABLE_ACRYLICBLURBEHIND (with `tint` ARGB as its GradientColor, which is ABGR).
/// Unlike the host backdrop brush, an accent keeps blurring while the window is inactive.
fn set_accent_state(hwnd: HWND, state: u32, tint: u32) -> bool {
    #[repr(C)] struct Accent { state: u32, flags: u32, gradient: u32, anim: u32 }
    #[repr(C)] struct Data { attr: u32, data: *mut c_void, size: usize }
    let Some(f) = proc(w!("user32.dll"), b"SetWindowCompositionAttribute\0") else { return false };
    let f: extern "system" fn(HWND, *mut Data) -> windows::core::BOOL = unsafe { std::mem::transmute(f) };
    let (aa, r, g, b) = (tint >> 24, (tint >> 16) & 0xff, (tint >> 8) & 0xff, tint & 0xff);
    let gradient = if state == 4 { (aa.max(1) << 24) | (b << 16) | (g << 8) | r } else { 0 };
    let mut a = Accent { state, flags: 0, gradient, anim: 0 };
    let mut d = Data { attr: 19 /* WCA_ACCENT_POLICY */, data: &mut a as *mut _ as _, size: std::mem::size_of::<Accent>() };
    f(hwnd, &mut d).as_bool()
}

// ------------------------------------------------------------------ how popups get their blur

/// `settings.json` "glass_popup": how panels, menus, previews, search and banners are blurred.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Method {
    /// Default: surfaces that take the focus (Control Center, notifications, search, menus) use
    /// the rounded composition backdrop, which blurs while they are active (and they close when
    /// they lose the focus); surfaces that never take it (tooltips, previews, banners) are solid.
    /// On Windows build 26340 the window accent ignores the window region and blurred the whole
    /// popup rectangle (the "dark square box" around tooltips, previews and the Control Center).
    Auto,
    /// Window acrylic accent clipped to the card by a rounded window region (default): DWM keeps
    /// blurring while the popup is inactive (our popups mostly are: WS_EX_NOACTIVATE / MA_NOACTIVATE).
    Accent,
    /// Plain blur-behind accent (no acrylic noise/luminosity); our egui content draws the tint.
    BlurBehind,
    /// Windows.UI.Composition host backdrop brush behind the swap chain (the 0.2.0 way). DWM
    /// renders it flat for inactive windows, which is why 0.2.0 looked like a dark tinted panel.
    HostBackdrop,
}
impl Method {
    pub fn parse(s: &str) -> Method {
        match s.to_ascii_lowercase().as_str() { "hostbackdrop" | "backdrop" => Method::HostBackdrop, "blurbehind" | "blur" => Method::BlurBehind, "accent" => Method::Accent, _ => Method::Auto }
    }
    pub fn name(self) -> &'static str { match self { Method::Auto => "auto", Method::Accent => "accent", Method::BlurBehind => "blurbehind", Method::HostBackdrop => "hostbackdrop" } }
    /// What a surface actually uses: Auto resolves per surface (`takes_focus`); None = solid.
    pub fn for_surface(self, takes_focus: bool) -> Option<Method> {
        match self { Method::Auto => takes_focus.then_some(Method::HostBackdrop), m => Some(m) }
    }
}
static METHOD: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
pub fn set_method(m: Method) { METHOD.store(match m { Method::Auto => 0, Method::Accent => 1, Method::BlurBehind => 2, Method::HostBackdrop => 3 }, std::sync::atomic::Ordering::Relaxed); }

thread_local! {
    /// The method of the surface drawing right now (set by Surface::frame; None = solid card).
    static CURRENT: std::cell::Cell<Option<Method>> = const { std::cell::Cell::new(Some(Method::HostBackdrop)) };
}
pub fn set_current(m: Option<Method>) { CURRENT.with(|c| c.set(m)); }
pub fn current() -> Option<Method> { CURRENT.with(|c| c.get()) }
pub fn method() -> Method { match METHOD.load(std::sync::atomic::Ordering::Relaxed) { 0 => Method::Auto, 2 => Method::BlurBehind, 3 => Method::HostBackdrop, _ => Method::Accent } }

/// Accent-based glass for one popup window: the accent blurs the whole window, so a rounded window
/// region cuts it to the card (our soft shadow in the transparent margin is cut with it; DWM's
/// corner rounding doesn't apply to windows with a region). Updated only when the card moves.
#[derive(Default)]
pub struct WindowGlass {
    region: Option<(i32, i32, i32, i32, i32)>,
    accent: Option<(u32, u32)>,
}

impl WindowGlass {
    /// `rect` in window pixels, `radius` in pixels, `tint` = ARGB of the accent's colour layer.
    /// Returns false when Windows refused the accent.
    pub fn show(&mut self, hwnd: HWND, rect: [f32; 4], radius: f32, m: Method, tint: u32) -> bool {
        // never the acrylic accent (4) any more: it adds a grain and luminosity layer
        let _ = m;
        let state = 3;
        let mut ok = true;
        if self.accent != Some((state, tint)) {
            ok = set_accent_state(hwnd, state, tint);
            self.accent = ok.then_some((state, tint));
        }
        self.clip(hwnd, rect, radius);
        ok
    }

    /// Cut the window to exactly the painted card (window pixels): whatever DWM draws for the
    /// window (an accent, the host-backdrop material with its grain, the inactive fallback) can
    /// then never show outside the card as a second, larger rounded edge (a 0.3.3 screenshot
    /// of the Now Bar card). One rounded shape per surface. Updated only when the card moves.
    pub fn clip(&mut self, hwnd: HWND, rect: [f32; 4], radius: f32) {
        use windows::Win32::Graphics::Gdi::{CreateRoundRectRgn, SetWindowRgn};
        let k = (rect[0].round() as i32, rect[1].round() as i32, rect[2].round() as i32, rect[3].round() as i32, radius.round() as i32);
        if self.region == Some(k) { return; }
        let d = (k.4 * 2).min(k.2 - k.0).min(k.3 - k.1).max(0);
        unsafe {
            // +1: CreateRoundRectRgn excludes the right/bottom edge; the system owns the region after SetWindowRgn
            let rgn = CreateRoundRectRgn(k.0, k.1, k.2 + 1, k.3 + 1, d, d);
            if !rgn.is_invalid() { let _ = SetWindowRgn(hwnd, Some(rgn), true); }
        }
        self.region = Some(k);
    }

    /// Switch the accent and the window region off whatever we think their state is: a window
    /// that once had the accent (another method earlier in this run) must not keep blurring its
    /// whole rectangle under a rounded composition backdrop.
    pub fn force_off(&mut self, hwnd: HWND) {
        use windows::Win32::Graphics::Gdi::SetWindowRgn;
        set_accent_state(hwnd, 0, 0);
        unsafe { let _ = SetWindowRgn(hwnd, None, true); }
        self.accent = None;
        self.region = None;
    }

    /// The accent off (the region stays: the composition backdrop path clips with it too).
    pub fn accent_off(&mut self, hwnd: HWND) {
        if self.accent.take().is_some() { set_accent_state(hwnd, 0, 0); }
    }

    pub fn hide(&mut self, hwnd: HWND) {
        use windows::Win32::Graphics::Gdi::SetWindowRgn;
        self.accent_off(hwnd);
        if self.region.take().is_some() { unsafe { let _ = SetWindowRgn(hwnd, None, true); } }
    }
}

// ------------------------------------------------------------------ when glass is allowed

/// Windows' "Transparency effects" switch.
pub fn transparency_on() -> bool {
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
    let mut v: u32 = 1;
    let mut n = 4u32;
    let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"), w!("EnableTransparency"), RRF_RT_REG_DWORD, None, Some(&mut v as *mut _ as _), Some(&mut n)) };
    r.is_err() || v != 0
}

pub fn battery_saver() -> bool {
    let mut s = windows::Win32::System::Power::SYSTEM_POWER_STATUS::default();
    unsafe { windows::Win32::System::Power::GetSystemPowerStatus(&mut s).is_ok() && s.SystemStatusFlag == 1 }
}

/// Average luminance (0..1) of the wallpaper's lower part (where the bar and its panels sit),
/// measured once off the UI thread: the desktop is painted into a memory bitmap and sampled.
pub fn wallpaper_luminance() -> Option<f32> {
    use windows::Win32::Graphics::Gdi::*;
    use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN};
    unsafe {
        let (w, h) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
        if w <= 0 || h <= 0 { return None; }
        let screen = GetDC(None);
        let dc = CreateCompatibleDC(Some(screen));
        let bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() }, ..Default::default() };
        let mut bits: *mut c_void = std::ptr::null_mut();
        let bmp = CreateDIBSection(Some(dc), &bi, DIB_RGB_COLORS, &mut bits, None, 0);
        ReleaseDC(None, screen);
        let Ok(bmp) = bmp else { let _ = DeleteDC(dc); return None };
        let old = SelectObject(dc, bmp.into());
        let painted = PaintDesktop(dc).as_bool();
        let mut sum = 0f64;
        let mut n = 0u32;
        if painted && !bits.is_null() {
            let px = std::slice::from_raw_parts(bits as *const u8, (w * h * 4) as usize);
            for y in ((h * 55 / 100)..h).step_by(8) {
                for x in (0..w).step_by(8) {
                    let i = ((y * w + x) * 4) as usize;
                    let lin = |c: u8| { let c = c as f64 / 255.0; if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) } };
                    sum += 0.2126 * lin(px[i + 2]) + 0.7152 * lin(px[i + 1]) + 0.0722 * lin(px[i]);
                    n += 1;
                }
            }
        }
        SelectObject(dc, old);
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(dc);
        // back to perceptual lightness (0..1)
        (n > 0).then(|| { let y = sum / n as f64; (if y > 0.008856 { 116.0 * y.cbrt() - 16.0 } else { 903.3 * y }) as f32 / 100.0 })
    }
}
