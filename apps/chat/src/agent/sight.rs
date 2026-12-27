//! Reads a window from a picture. For programs that don't tell Windows what is in their window: many apps that draw
//! everything themselves, games, and most Cosmos apps.
//!
//! The picture stays in memory and is dropped as soon as the words in it are found. Nothing is saved or sent.
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Storage::Xps::{PRINT_WINDOW_FLAGS, PrintWindow};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::BOOL;

#[path = "../../../common/ocr/ocr.rs"]
mod ocr;
use ocr::Word;

/// A text in the picture. Its place counts from the window's top left corner, so the window may move.
pub struct Label { pub text: String, pub rect: RECT, look: Vec<u8> }

struct Shot { w: usize, h: usize, bgra: Vec<u8>, from_screen: bool }

/// Browsers and apps built on them describe their pages themselves. A picture of them could show a private chat that
/// can only be recognised by its address.
pub fn allowed(h: HWND, class: &str, exe: &str) -> bool {
    !class.starts_with("Chrome_") && !class.starts_with("Mozilla") && (!has_web(h) || exe.to_lowercase().starts_with("galaxy"))
}
/// Shows a web page in a part of its window.
pub fn has_web(h: HWND) -> bool {
    unsafe extern "system" fn each(h: HWND, p: LPARAM) -> BOOL {
        let mut b = [0u16; 64];
        let n = unsafe { GetClassNameW(h, &mut b) }.max(0) as usize;
        let web = String::from_utf16_lossy(&b[..n]).starts_with("Chrome_");
        if web { unsafe { *(p.0 as *mut bool) = true; } }
        (!web).into()
    }
    let mut web = false;
    unsafe { let _ = EnumChildWindows(Some(h), Some(each), LPARAM(&mut web as *mut _ as isize)); }
    web
}

impl Shot {
    fn take(h: HWND) -> Option<Shot> {
        unsafe {
            let mut r = RECT::default();
            GetWindowRect(h, &mut r).ok()?;
            let (w, hh) = (r.right - r.left, r.bottom - r.top);
            if !(40..=12_000).contains(&w) || !(30..=12_000).contains(&hh) { return None; }
            let screen = GetDC(None);
            let mem = CreateCompatibleDC(Some(screen));
            let info = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -hh, biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() };
            // only the content counts: some programs hand out their frame and nothing in it
            let (mut c, mut at) = (RECT::default(), POINT::default());
            let _ = GetClientRect(h, &mut c);
            let _ = ClientToScreen(h, &mut at);
            let (x0, y0) = ((at.x - r.left).clamp(0, w), (at.y - r.top).clamp(0, hh));
            let (x1, y1) = ((x0 + c.right).min(w), (y0 + c.bottom).min(hh));
            let empty = |px: &[u8]| px.is_empty() || blank(&(y0..y1).step_by(2).flat_map(|y| px[((y * w + x0) * 4) as usize..((y * w + x1) * 4) as usize].iter().copied()).collect::<Vec<u8>>());
            let mut bits = std::ptr::null_mut();
            let mut out = None;
            if let Ok(bmp) = CreateDIBSection(Some(screen), &info, DIB_RGB_COLORS, &mut bits, None, 0) {
                let old = SelectObject(mem, bmp.into());
                let copy = || { let _ = GdiFlush(); std::slice::from_raw_parts(bits as *const u8, (w * hh * 4) as usize).to_vec() };
                // the window's own picture, without what lies on top of it (2: also what the graphics chip drew)
                let mut bgra = if PrintWindow(h, mem, PRINT_WINDOW_FLAGS(2)).as_bool() { copy() } else { Vec::new() };
                let from_screen = empty(&bgra);
                // our small window must not be in the picture
                if from_screen && super::ask::OPEN.load(std::sync::atomic::Ordering::Relaxed) && super::screen::front_by_handle(h) { std::thread::sleep(std::time::Duration::from_millis(100)); }
                if from_screen && BitBlt(mem, 0, 0, w, hh, Some(screen), r.left, r.top, SRCCOPY).is_ok() { bgra = copy(); }
                if !empty(&bgra) { out = Some(Shot { w: w as usize, h: hh as usize, bgra, from_screen }); }
                SelectObject(mem, old);
                let _ = DeleteObject(bmp.into());
            }
            let _ = DeleteDC(mem);
            ReleaseDC(None, screen);
            out
        }
    }

    fn grey(&self) -> Vec<u8> { self.bgra.chunks_exact(4).map(|p| ((p[0] as u32 * 29 + p[1] as u32 * 150 + p[2] as u32 * 77) >> 8) as u8).collect() }
}

/// Nearly everything has one colour: there is no picture.
fn blank(bgra: &[u8]) -> bool {
    let Some(first) = bgra.get(..3) else { return true };
    let mid = &bgra[bgra.len() / 8 * 4..][..3];
    let n = bgra.len() / 4;
    let step = (n / 20_000).max(1) | 1;
    let (mut all, mut same, mut same_mid) = (0, 0, 0);
    for p in bgra.chunks_exact(4).step_by(step) { all += 1; same += (&p[..3] == first) as usize; same_mid += (&p[..3] == mid) as usize; }
    same.max(same_mid) * 1000 > all * 998
}

/// Dark letters on white, whatever the colours were: how far each pixel is from the main colour of its surroundings.
/// White letters on a coloured button are often missed without it.
fn flat(grey: &[u8], w: usize, h: usize, tile: usize) -> Vec<u8> {
    let mut out = vec![255u8; w * h];
    for y0 in (0..h).step_by(tile) {
        for x0 in (0..w).step_by(tile) {
            let (x1, y1) = ((x0 + tile).min(w), (y0 + tile).min(h));
            let mut count = [0u32; 32];
            for y in y0..y1 { for &g in &grey[y * w + x0..y * w + x1] { count[g as usize / 8] += 1; } }
            let main = (0..32).max_by_key(|&i| count[i]).unwrap_or(0) as i32 * 8 + 4;
            for y in y0..y1 { for x in x0..x1 { out[y * w + x] = (255 - 2 * (grey[y * w + x] as i32 - main).abs()).max(0) as u8; } }
        }
    }
    out
}

/// Four bytes per pixel, `k` times as large, with soft steps.
fn enlarge(px: &[u8], w: usize, h: usize, k: usize) -> Vec<u8> {
    if k == 1 { return px.to_vec(); }
    let (ww, hh) = (w * k, h * k);
    let mut out = vec![255u8; ww * hh * 4];
    let at = |i: usize, n: usize| { let p = ((i as f32 + 0.5) / k as f32 - 0.5).max(0.0); let a = (p as usize).min(n - 1); (a, (a + 1).min(n - 1), ((p - a as f32) * 256.0) as u32) };
    let xs: Vec<_> = (0..ww).map(|x| at(x, w)).collect();
    for y in 0..hh {
        let (ya, yb, fy) = at(y, h);
        for (x, &(xa, xb, fx)) in xs.iter().enumerate() {
            let o = (y * ww + x) * 4;
            for c in 0..3 {
                let p = |x: usize, y: usize| px[(y * w + x) * 4 + c] as u32;
                let (a, b) = (p(xa, ya) * (256 - fx) + p(xb, ya) * fx, p(xa, yb) * (256 - fx) + p(xb, yb) * fx);
                out[o + c] = ((a * (256 - fy) + b * fy) >> 16) as u8;
            }
        }
    }
    out
}

fn letters(s: &str) -> usize { s.chars().filter(|c| c.is_alphanumeric()).count() }

/// Words of one line that stand close together are one label; a wide gap starts the next one (menus, tabs, toolbars).
fn join(words: &[Word]) -> Vec<(String, [f32; 4])> {
    let mut out: Vec<(String, [f32; 4], u32)> = Vec::new();
    let mut sorted: Vec<&Word> = words.iter().filter(|w| !w.text.trim().is_empty()).collect();
    sorted.sort_by(|a, b| a.line.cmp(&b.line).then(a.rect[0].total_cmp(&b.rect[0])));
    for w in sorted {
        let [x, y, ww, h] = w.rect;
        if let Some((text, r, line)) = out.last_mut() && *line == w.line && x - (r[0] + r[2]) < 0.75 * h.max(r[3]) && y < r[1] + r[3] && y + h > r[1] {
            text.push(' ');
            text.push_str(w.text.trim());
            let (right, bottom) = ((r[0] + r[2]).max(x + ww), (r[1] + r[3]).max(y + h));
            r[1] = r[1].min(y);
            (r[2], r[3]) = (right - r[0], bottom - r[1]);
        } else { out.push((w.text.trim().into(), w.rect, w.line)); }
    }
    // the symbol on a button is often taken for a letter or a zero
    let symbol = |w: &str| w.chars().count() <= 2 && letters(w) <= 1 && !w.chars().any(|c| matches!(c, '1'..='9'));
    out.into_iter().filter_map(|(t, r, _)| {
        let t = match t.split_once(' ') { Some((a, b)) if symbol(a) && a != "I" && a != "A" && letters(b) >= 2 => b.to_string(), _ => t };
        // "OK" and "Ja" are labels, "ee" and "al" are what is left of a picture
        let label = letters(&t) >= 3 || letters(&t) == 2 && t.chars().any(char::is_uppercase);
        (label || t.chars().any(|c| matches!(c, '1'..='9'))).then_some((t, r))
    }).collect()
}

/// Two readings of the same picture. Where both saw something, the one with more letters counts.
fn merge(mut a: Vec<(String, [f32; 4])>, b: Vec<(String, [f32; 4])>) -> Vec<(String, [f32; 4])> {
    let over = |a: &[f32; 4], b: &[f32; 4]| {
        let (w, h) = ((a[0] + a[2]).min(b[0] + b[2]) - a[0].max(b[0]), (a[1] + a[3]).min(b[1] + b[3]) - a[1].max(b[1]));
        w > 0.0 && h > 0.0 && w * h > 0.2 * (a[2] * a[3]).min(b[2] * b[3])
    };
    for x in b {
        let there: usize = a.iter().filter(|y| over(&x.1, &y.1)).map(|y| letters(&y.0)).sum();
        if there == 0 || letters(&x.0) > there + 1 { a.retain(|y| !over(&x.1, &y.1)); a.push(x); }
    }
    a
}

/// The texts in a picture and their places.
fn texts(shot: &Shot, grey: &[u8], dpi: usize) -> Option<Vec<(String, RECT)>> {
    let k = if dpi < 144 && (shot.w.max(shot.h) * 2) as u32 <= ocr::max_side() { 2 } else { 1 };
    if (shot.w.max(shot.h) * k) as u32 > ocr::max_side() { return None; }
    let read = |px: &[u8]| ocr::words(&enlarge(px, shot.w, shot.h, k), (shot.w * k) as u32, (shot.h * k) as u32).map(|w| join(&w));
    let a = read(&shot.bgra);
    let b = read(&flat(grey, shot.w, shot.h, 12 * dpi / 96).iter().flat_map(|&g| [g, g, g, 255]).collect::<Vec<u8>>());
    #[cfg(test)]
    if let Err(e) = &a { eprintln!("{e}"); }
    let all = match (a, b) { (Ok(a), Ok(b)) => merge(a, b), (Ok(a), _) | (_, Ok(a)) => a, _ => return None };
    let k = k as f32;
    Some(all.into_iter().map(|(t, r)| (t, RECT { left: (r[0] / k) as i32, top: (r[1] / k) as i32, right: ((r[0] + r[2]) / k).ceil() as i32, bottom: ((r[1] + r[3]) / k).ceil() as i32 })).collect())
}

/// The texts in a window, row by row from the top. None: no picture, or Windows has no text recognition.
pub fn look(h: HWND) -> Option<Vec<Vec<Label>>> {
    let shot = Shot::take(h)?;
    let grey = shot.grey();
    let all = texts(&shot, &grey, unsafe { GetDpiForWindow(h) }.max(96) as usize)?;
    let (mut origin, mut inner) = (RECT::default(), POINT::default());
    unsafe { GetWindowRect(h, &mut origin).ok()?; let _ = ClientToScreen(h, &mut inner); }
    let labels = all.into_iter().map(|(text, rect)| {
        let look = crop(&grey, shot.w, shot.h, &rect);
        Label { text, rect, look }
    }).filter(|l| {
        // Windows' own title bar is not part of the content
        if l.rect.bottom <= inner.y - origin.top { return false; }
        // from the screen: what other windows show there is not part of this one
        !shot.from_screen || unsafe { GetAncestor(WindowFromPoint(POINT { x: origin.left + (l.rect.left + l.rect.right) / 2, y: origin.top + (l.rect.top + l.rect.bottom) / 2 }), GA_ROOT) } == h
    }).collect();
    Some(rows(labels))
}

fn rows(mut labels: Vec<Label>) -> Vec<Vec<Label>> {
    let mid = |l: &Label| (l.rect.top + l.rect.bottom) / 2;
    labels.sort_by_key(mid);
    let mut out: Vec<Vec<Label>> = Vec::new();
    for l in labels {
        match out.last_mut().filter(|r| (mid(&l) - mid(&r[0])) * 2 < l.rect.bottom - l.rect.top) { Some(r) => r.push(l), None => out.push(vec![l]) }
    }
    for r in &mut out { r.sort_by_key(|l| l.rect.left); }
    out
}

fn crop(grey: &[u8], w: usize, h: usize, r: &RECT) -> Vec<u8> {
    let (x0, x1) = ((r.left.max(0) as usize).min(w), (r.right.max(0) as usize).min(w));
    (r.top.max(0) as usize..(r.bottom.max(0) as usize).min(h)).flat_map(|y| grey[y * w + x0..y * w + x1].iter().copied()).collect()
}

/// The same text still is in the same place. A button may have changed its colour, for example under the mouse.
pub fn still_there(h: HWND, l: &Label) -> bool {
    Shot::take(h).is_some_and(|s| alike(&l.look, &crop(&s.grey(), s.w, s.h, &l.rect)))
}
fn alike(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() || a.is_empty() { return false; }
    let n = a.len() as f64;
    let stat = |v: &[u8]| { let m = v.iter().map(|&x| x as f64).sum::<f64>() / n; (m, (v.iter().map(|&x| (x as f64 - m).powi(2)).sum::<f64>() / n).sqrt().max(1.0)) };
    let ((ma, da), (mb, db)) = (stat(a), stat(b));
    // how well the letters lie on top of each other, 1 is perfect
    let fit = a.iter().zip(b).map(|(&x, &y)| (x as f64 - ma) * (y as f64 - mb)).sum::<f64>() / n / da / db;
    fit.abs() > 0.8
}

#[cfg(test)]
mod tests {
    use super::*;
    fn word(text: &str, x: f32, y: f32, line: u32) -> Word { Word { text: text.into(), rect: [x, y, text.len() as f32 * 8.0, 14.0], line } }

    #[test]
    fn words_become_labels() {
        let l = join(&[word("Import", 10.0, 5.0, 0), word("media", 63.0, 5.0, 0), word("Export", 200.0, 5.0, 0), word("O", 300.0, 5.0, 0), word("7", 330.0, 5.0, 0), word("0", 400.0, 5.0, 0), word("View", 412.0, 5.0, 0)]);
        assert_eq!(l.iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), ["Import media", "Export", "7", "View"]);
    }

    #[test]
    fn the_better_reading_counts() {
        let a = join(&[word("lmp", 10.0, 5.0, 0), word("Save", 100.0, 5.0, 0)]);
        let b = join(&[word("Import", 10.0, 5.0, 0), word("Sav", 100.0, 5.0, 0), word("Export", 200.0, 5.0, 0)]);
        let mut m: Vec<String> = merge(a, b).into_iter().map(|x| x.0).collect();
        m.sort();
        assert_eq!(m, ["Export", "Import", "Save"]);
    }

    #[test]
    fn rows_read_like_text() {
        let l = |t: &str, x, y| Label { text: t.into(), rect: RECT { left: x, top: y, right: x + 40, bottom: y + 14 }, look: vec![] };
        let r = rows(vec![l("c", 5, 40), l("b", 90, 12), l("a", 5, 10)]);
        assert_eq!(r.iter().map(|r| r.iter().map(|l| l.text.as_str()).collect::<String>()).collect::<Vec<_>>(), ["ab", "c"]);
    }

    #[test]
    fn another_text_is_noticed() {
        let a: Vec<u8> = (0..400).map(|i| if i * i % 7 < 3 { 230 } else { 20 }).collect();
        let hover: Vec<u8> = a.iter().map(|x| x / 2 + 60).collect();
        let other: Vec<u8> = (0..400).map(|i| if i * i % 11 < 4 { 230 } else { 20 }).collect();
        assert!(alike(&a, &a) && alike(&a, &hover));
        assert!(!alike(&a, &other) && !alike(&a, &vec![20; 400]));
    }

    #[test]
    fn a_white_text_on_a_button_gets_dark_on_white() {
        let mut g = vec![15u8; 48 * 48];
        for y in 0..48 { for x in 0..24 { g[y * 48 + x] = 110; } }
        g[10 * 48 + 10] = 255;
        let f = flat(&g, 48, 48, 12);
        assert!(f[10 * 48 + 10] == 0 && f[10 * 48 + 14] > 240 && f[10 * 48 + 40] > 240);
        assert!(blank(&[9; 4000]) && !blank(&g));
    }
}
