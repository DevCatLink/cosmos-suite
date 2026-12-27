//! One UI 9 frosted glass for Cosmos Record's toolbar and cards, the same technique and look as
//! Cosmos Taskbar's pop-ups (ported from apps/taskbar/src/glass.rs), so the cards the taskbar shows
//! for Record match its own:
//! - a Windows.UI.Composition visual tree *behind* the DirectComposition swap chain
//!   (`CreateDesktopWindowTarget(hwnd, false)`) holding sprites with the **host backdrop brush**
//!   (what DWM blurs for in-app acrylic), clipped to the cards' rounded rectangles. Our egui content
//!   draws the tint and the 1 px highlight on top with premultiplied alpha. DWM does the blur;
//!   nothing runs per frame unless a card moves (sprites are updated only when their rect changes).
//! - Off (solid #171717 cards) when Windows' Transparency effects are off, Battery saver is on, the
//!   taskbar's "Frosted glass" switch is off, or composition is unavailable.
//!
//! The WinRT interfaces are called through their vtables (indexes from the Windows SDK metadata, as
//! generated in windows-rs 0.101) instead of enabling the large `UI_Composition` bindings.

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
    /// Never released: a thread_local is dropped while the process ends, when CoreMessaging has already cleaned up,
    /// and releasing the compositor then crashes in there. Windows takes it back with the process.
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
            // none on an old build or in a remote session: solid surfaces
            *c = Some(create_comp().ok().map(std::mem::ManuallyDrop::new));
        }
        c.as_ref().is_some_and(|v| v.is_some())
    })
}

static BROKEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// A window couldn't get its backdrop: glass goes solid everywhere (a tint without blur behind
/// it would just look see-through).
pub fn mark_broken() { BROKEN.store(true, std::sync::atomic::Ordering::Relaxed); }
pub fn broken() -> bool { BROKEN.load(std::sync::atomic::Ordering::Relaxed) }

/// Where a sprite is: left, top, right, bottom, corner radius, opacity.
type Placed = (i32, i32, i32, i32, i32, u8);

/// The blurred backdrop behind one window's cards (up to `MAX_CARDS` rounded rectangles).
pub struct Backdrop {
    _target: Obj,
    _root: Obj,
    children: Obj,
    sprites: Vec<(Obj, Obj, Option<Placed>)>,
}

pub const MAX_CARDS: usize = 2;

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
            let children = container.qi(&IID_ICONTAINERVISUAL).and_then(|cv| cv.make(CONTAINER_CHILDREN)).ok_or("children")?;
            Ok(Backdrop { _target: t, _root: root, children, sprites: Vec::new() })
        })
    }

    fn add_sprite(&mut self) -> Result<(), String> {
        COMP.with(|c| {
            let c = c.borrow();
            let Some(Some(c)) = c.as_ref() else { return Err("no compositor".to_string()) };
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
            if !self.children.set_obj(COLLECTION_INSERT_AT_TOP, &sv) { return Err("InsertAtTop".into()); }
            self.sprites.push((sv, geom, None));
            Ok(())
        })
    }

    /// Put the blur under `cards` (window pixels: left, top, right, bottom; corner radius px;
    /// opacity). Cheap when unchanged; sprites not needed any more are hidden.
    pub fn show(&mut self, cards: &[([f32; 4], f32, f32)]) -> Result<(), String> {
        while self.sprites.len() < cards.len().min(MAX_CARDS) { self.add_sprite()?; }
        for (i, (sprite, geom, last)) in self.sprites.iter_mut().enumerate() {
            let Some(&(rect, radius, opacity)) = cards.get(i) else {
                if last.take().is_some() { sprite.set_bool(VISUAL_SET_IS_VISIBLE, false); }
                continue;
            };
            let k = (rect[0].round() as i32, rect[1].round() as i32, rect[2].round() as i32, rect[3].round() as i32, radius.round() as i32, (opacity.clamp(0.0, 1.0) * 255.0) as u8);
            if *last == Some(k) { continue; }
            let (w, h) = ((k.2 - k.0).max(0) as f32, (k.3 - k.1).max(0) as f32);
            sprite.set_v3(VISUAL_SET_OFFSET, V3 { x: k.0 as f32, y: k.1 as f32, z: 0.0 });
            sprite.set_v2(VISUAL_SET_SIZE, V2 { x: w, y: h });
            geom.set_v2(RRGEOM_SET_SIZE, V2 { x: w, y: h });
            let r = (k.4 as f32).min(w / 2.0).min(h / 2.0);
            geom.set_v2(RRGEOM_SET_CORNER_RADIUS, V2 { x: r, y: r });
            sprite.set_f32(VISUAL_SET_OPACITY, k.5 as f32 / 255.0);
            if last.is_none() { sprite.set_bool(VISUAL_SET_IS_VISIBLE, true); }
            *last = Some(k);
        }
        Ok(())
    }

    pub fn hide(&mut self) { let _ = self.show(&[]); }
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
