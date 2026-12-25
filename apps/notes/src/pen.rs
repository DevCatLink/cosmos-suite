//! Pen input straight from Windows: pressure, the eraser end, the side button and every point between
//! two frames. Only over the page; everywhere else the pen works like a mouse, as winit does it.

use std::cell::RefCell;

use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::UI::Input::Pointer::*;
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum What { Down, Move, Up, Cancel, Hover, Leave }

#[derive(Clone, Copy, Debug)]
pub struct Event { pub what: What, /** Physical pixels in the window. */ pub x: f32, pub y: f32, pub pressure: f32, pub eraser: bool, pub button: bool }

#[derive(Default)]
struct State { events: Vec<Event>, /** The page on screen, in physical pixels. */ area: [f32; 4], down: Option<u32>, seen: bool }

thread_local! { static PEN: RefCell<State> = RefCell::default(); }

pub fn set_area(a: [f32; 4]) { PEN.with_borrow_mut(|s| s.area = a); }
pub fn take() -> Vec<Event> { PEN.with_borrow_mut(|s| std::mem::take(&mut s.events)) }

type Files = Box<dyn Fn(Vec<std::path::PathBuf>)>;
thread_local! { static FILES: RefCell<Option<(usize, Files)>> = const { RefCell::new(None) }; }
/// What to do with files that a second start of the app sends to this window.
pub fn on_files(tag: usize, f: impl Fn(Vec<std::path::PathBuf>) + 'static) { FILES.set(Some((tag, Box::new(f)))); }

pub fn hook(h: HWND) { unsafe { let _ = SetWindowSubclass(h, Some(proc), 1, 0); } }

unsafe extern "system" fn proc(h: HWND, msg: u32, w: WPARAM, l: LPARAM, _: usize, _: usize) -> LRESULT {
    unsafe {
        if matches!(msg, WM_POINTERDOWN | WM_POINTERUPDATE | WM_POINTERUP | WM_POINTERLEAVE | WM_POINTERCAPTURECHANGED) && pointer(h, msg, (w.0 & 0xffff) as u32) {
            let _ = windows::Win32::Graphics::Gdi::InvalidateRect(Some(h), None, false);
            return LRESULT(0);
        }
        if msg == WM_COPYDATA && let Some(c) = (l.0 as *const windows::Win32::System::DataExchange::COPYDATASTRUCT).as_ref() {
            let b = if c.lpData.is_null() || c.cbData > 1 << 20 { &[] } else { std::slice::from_raw_parts(c.lpData as *const u8, c.cbData as usize) };
            let v = String::from_utf8_lossy(b).lines().map(std::path::PathBuf::from).filter(|p| p.is_absolute()).collect();
            return LRESULT(FILES.with_borrow(|f| match f { Some((t, f)) if *t == c.dwData => { f(v); 1 } _ => 0 }));
        }
        // holding the pen still is part of drawing a shape, not a right click
        if msg == WM_TABLET_QUERYSYSTEMGESTURESTATUS { return LRESULT((TABLET_DISABLE_PRESSANDHOLD | TABLET_DISABLE_FLICKS) as isize); }
        DefSubclassProc(h, msg, w, l)
    }
}
const WM_TABLET_QUERYSYSTEMGESTURESTATUS: u32 = 0x02CC;
const TABLET_DISABLE_PRESSANDHOLD: u32 = 0x0001;
const TABLET_DISABLE_FLICKS: u32 = 0x0001_0000;

unsafe fn pointer(h: HWND, msg: u32, id: u32) -> bool {
    unsafe {
        let mut kind = POINTER_INPUT_TYPE::default();
        if GetPointerType(id, &mut kind).is_err() || kind != PT_PEN { return false; }
        let mine = PEN.with_borrow(|s| s.down == Some(id));
        if matches!(msg, WM_POINTERCAPTURECHANGED | WM_POINTERLEAVE) {
            PEN.with_borrow_mut(|s| {
                let e = Event { what: if mine { What::Cancel } else { What::Leave }, x: 0.0, y: 0.0, pressure: 0.0, eraser: false, button: false };
                s.events.push(e);
                if mine { s.down = None; }
            });
            return false;
        }
        let mut n = 0u32;
        if GetPointerPenInfoHistory(id, &mut n, None).is_err() || n == 0 { return false; }
        let mut v = vec![POINTER_PEN_INFO::default(); n as usize];
        if GetPointerPenInfoHistory(id, &mut n, Some(v.as_mut_ptr())).is_err() { return false; }
        v.truncate(n as usize);
        // finer than whole pixels
        let (mut dev, mut scr) = (RECT::default(), RECT::default());
        let fine = GetPointerDeviceRects(v[0].pointerInfo.sourceDevice, &mut dev, &mut scr).is_ok() && dev.right > dev.left && dev.bottom > dev.top;
        let mut o = POINT::default();
        let _ = ScreenToClient(h, &mut o);
        let at = |i: &POINTER_PEN_INFO| {
            let p = &i.pointerInfo;
            let (x, y) = if fine {
                (scr.left as f32 + (p.ptHimetricLocationRaw.x - dev.left) as f32 * (scr.right - scr.left) as f32 / (dev.right - dev.left) as f32,
                 scr.top as f32 + (p.ptHimetricLocationRaw.y - dev.top) as f32 * (scr.bottom - scr.top) as f32 / (dev.bottom - dev.top) as f32)
            } else { (p.ptPixelLocationRaw.x as f32, p.ptPixelLocationRaw.y as f32) };
            (x + o.x as f32, y + o.y as f32)
        };
        let (x, y) = at(&v[0]);
        let inside = PEN.with_borrow(|s| x >= s.area[0] && y >= s.area[1] && x < s.area[2] && y < s.area[3]);
        if !mine && !inside { return false; }
        PEN.with_borrow_mut(|s| {
            s.seen = true;
            // newest first in Windows' list
            for i in v.iter().rev() {
                let (x, y) = at(i);
                let touching = i.pointerInfo.pointerFlags.0 & POINTER_FLAG_INCONTACT.0 != 0;
                let what = match msg { WM_POINTERDOWN => What::Down, WM_POINTERUP => What::Up, _ if touching => What::Move, _ => What::Hover };
                if what == What::Down && s.down.is_some() { continue; }
                match what { What::Down => s.down = Some(id), What::Up => s.down = None, _ => {} }
                s.events.push(Event { what, x, y, pressure: if i.penMask & PEN_MASK_PRESSURE != 0 { i.pressure as f32 / 1024.0 } else { 0.5 },
                    eraser: i.penFlags & (PEN_FLAG_ERASER | PEN_FLAG_INVERTED) != 0, button: i.penFlags & PEN_FLAG_BARREL != 0 });
            }
        });
        true
    }
}
