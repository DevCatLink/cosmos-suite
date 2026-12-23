//! Videos and songs in a browser on the Now Bar: which browser it is, the site they play on (from
//! the window's title), clean titles, and the browser's volume in Windows' mixer. Browsers get the
//! same pill and card as Cosmos Music; what only Cosmos Music knows stays empty.

use std::sync::{Arc, Mutex, OnceLock, mpsc::Sender};
use std::time::{Duration, Instant};

use crate::musicbar::MusicInfo;
use crate::nowbar::{MediaInfo, WinMedia};
use crate::tasks::Group;

/// AUMID / exe names of browsers (lower case, how they begin), the exe, the name.
const BROWSERS: [(&str, &str, &str); 8] = [("chrome", "chrome", "Chrome"), ("msedge", "msedge", "Edge"), ("microsoftedge", "msedge", "Edge"), ("firefox", "firefox", "Firefox"),
    ("brave", "brave", "Brave"), ("operasoftware", "opera", "Opera"), ("vivaldi", "vivaldi", "Vivaldi"), ("thebrowsercompany.arc", "arc", "Arc")];

/// Firefox and its relatives use a hash of their folder as the AUMID; this is Firefox's usual one.
const FIREFOX: &str = "308046b0af4a39cb";

fn hashed(app: &str) -> bool { app.len() >= 15 && app.len() <= 16 && app.bytes().all(|b| b.is_ascii_hexdigit()) }

/// The exe (without ".exe") and the name of the browser a media session belongs to.
pub fn browser(app: &str, groups: &[Group]) -> Option<(String, String)> {
    let l = app.to_lowercase();
    let own = |e: &str, n: &str| Some((e.to_string(), n.to_string()));
    if let Some((_, e, n)) = BROWSERS.iter().find(|b| l.starts_with(b.0) && !l.starts_with("msedgewebview")) { return own(e, n); }
    if l == "opera.exe" { return own("opera", "Opera"); }
    // Samsung Internet: its id isn't documented. "Samsung" and "Internet" are in it, or it is only "Internet" (.exe)
    let last = l.rsplit(['!', '\\', '/']).next().unwrap_or(&l);
    let last = last.strip_suffix(".exe").unwrap_or(last);
    let samsung = (l.contains("samsung") && (l.contains("internet") || l.contains("browser"))) || last.rsplit('.').next() == Some("internet");
    if !hashed(&l) && !samsung { return None; }
    // a window with this id tells which one it is
    let g = groups.iter().find(|g| g.aumid.as_deref().is_some_and(|a| a.eq_ignore_ascii_case(app)));
    if samsung {
        // its windows can have another id than its player: its folder is ...\Samsung\Internet\
        let g = g.or_else(|| groups.iter().find(|g| g.exe.as_deref().is_some_and(|e| e.to_lowercase().replace('/', "\\").contains("\\samsung\\internet\\"))));
        let exe = g.and_then(|g| stem(g.exe.as_deref()?)).unwrap_or_else(|| "samsunginternet".into());
        return Some((exe, "Samsung Internet".into()));
    }
    if let Some((g, e)) = g.and_then(|g| Some((g, stem(g.exe.as_deref()?)?))) { return Some((e, g.name.clone())); }
    (l == FIREFOX).then(|| own("firefox", "Firefox"))?
}

fn stem(exe: &str) -> Option<String> { exe.rsplit(['\\', '/']).next()?.to_lowercase().strip_suffix(".exe").map(str::to_string) }

/// Is this the browser's exe?
pub fn is_exe(path: &str, exe: &str) -> bool { stem(path).as_deref() == Some(exe) }

/// Without "(3) " (unread messages) and " - YouTube", which pages without song details send.
pub fn clean_title(t: &str) -> String {
    let mut s = t.trim();
    if let Some((n, rest)) = s.strip_prefix('(').and_then(|r| r.split_once(") ")) && !n.is_empty() && n.trim_end_matches('+').bytes().all(|b| b.is_ascii_digit()) { s = rest; }
    let s = s.strip_suffix(" - YouTube").unwrap_or(s).trim();
    if s.is_empty() { t.trim().to_string() } else { s.to_string() }
}

/// The site from a window title "<video> - <site> - <browser>". None when the window shows another
/// tab, or a title without a site.
fn site(window: &str, video: &str, browser: &str) -> Option<String> {
    let rest = &window[window.find(video)? + video.len()..];
    let mut rest = rest.to_string();
    for sep in [" \u{2014} ", " \u{2013} ", " | ", " \u{b7} "] { rest = rest.replace(sep, " - "); }
    let first = rest.strip_prefix(" - ")?.split(" - ").next()?;
    // Edge: "YouTube and 3 more pages", "YouTube und 3 weitere Seiten"
    let first = [" and ", " und "].iter().find_map(|w| first.split_once(w).filter(|x| x.1.starts_with(|c: char| c.is_ascii_digit()))).map_or(first, |x| x.0).trim();
    let app = first.to_lowercase();
    (!first.is_empty() && first.chars().count() <= 24 && !app.contains(&browser.to_lowercase()) && !app.starts_with("mozilla")).then(|| first.to_string())
}

/// The browser's window with this video in front, else the one used last.
pub fn window(exe: &str, title: &str, tasks: &crate::tasks::Tasks) -> Option<isize> {
    let of = || tasks.groups.iter().filter(|g| g.exe.as_deref().is_some_and(|e| is_exe(e, exe)));
    of().flat_map(|g| &g.windows).find(|w| w.title.contains(title)).map(|w| w.hwnd)
        .or_else(|| of().find_map(|g| tasks.mru_in(g).or(g.windows.first().map(|w| w.hwnd))))
}

/// Fill in what the card shows for a browser; does nothing for other players.
pub fn dress(m: &mut WinMedia, groups: &[Group]) {
    let Some((exe, name)) = browser(&m.info.app, groups) else { return };
    m.title = clean_title(&m.title);
    // the site stays known when another tab comes to the front
    static SITE: Mutex<(String, String)> = Mutex::new((String::new(), String::new()));
    let mut s = SITE.lock().unwrap();
    if s.0 != m.title { *s = (m.title.clone(), String::new()); }
    if s.1.is_empty() && let Some(x) = groups.iter().filter(|g| g.exe.as_deref().is_some_and(|e| is_exe(e, &exe))).flat_map(|g| &g.windows).find_map(|w| site(&w.title, &m.title, &name)) { s.1 = x; }
    let context = s.1.clone();
    drop(s);
    if m.artist.is_empty() { m.artist = context.clone(); }
    // (an endless stream reports a length of days)
    if m.info.dur_ms > 48 * 3_600_000 { m.info.dur_ms = 0; }
    m.info.app_name = name;
    m.info.music = Some(Arc::new(MusicInfo { title: m.title.clone(), artist: m.artist.clone(), context, volume: volume(&exe), browser: exe, ..Default::default() }));
}

/// Where `by` ms from here is.
pub fn skip(m: &MediaInfo, playing: bool, by: i64) -> i64 { (m.position(playing) + by).clamp(0, m.dur_ms.max(0)) }

// ------------------------------------------------------------------ volume

enum Job { Read(String), Set(String, u8) }
struct Volume { exe: String, at: Option<Instant>, value: Option<u8> }
static VOLUME: Mutex<Volume> = Mutex::new(Volume { exe: String::new(), at: None, value: None });

/// Windows' mixer can take a moment to answer, so a thread of its own asks it.
fn worker() -> &'static Mutex<Sender<Job>> {
    static TX: OnceLock<Mutex<Sender<Job>>> = OnceLock::new();
    TX.get_or_init(|| {
        let (tx, rx) = std::sync::mpsc::channel::<Job>();
        let _ = std::thread::Builder::new().name("web-volume".into()).spawn(move || {
            crate::power::eco_thread();
            let _ = unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED) };
            while let Ok(j) = rx.recv() {
                match j {
                    Job::Set(exe, v) => crate::sound::set_exe_volume(&exe, v),
                    Job::Read(exe) => {
                        let v = crate::sound::exe_volume(&exe);
                        let mut c = VOLUME.lock().unwrap();
                        // (a paused video can have no sound session: the last volume stays)
                        if c.exe == exe && v.is_some() && c.at.is_none_or(|t| t.elapsed() >= Duration::from_millis(300)) { c.value = v; }
                    }
                }
            }
        });
        Mutex::new(tx)
    })
}

fn volume(exe: &str) -> Option<u8> {
    let c = VOLUME.lock().unwrap();
    if c.exe == exe { c.value } else { None }
}

/// Ask for the browser's volume again (its card is open, or something changed there).
pub fn refresh_volume(exe: &str) {
    let mut c = VOLUME.lock().unwrap();
    if c.exe != exe { *c = Volume { exe: exe.into(), at: None, value: None }; }
    drop(c);
    let _ = worker().lock().unwrap().send(Job::Read(exe.into()));
}

pub fn set_volume(exe: &str, v: u8) {
    *VOLUME.lock().unwrap() = Volume { exe: exe.into(), at: Some(Instant::now()), value: Some(v) };
    let _ = worker().lock().unwrap().send(Job::Set(exe.into(), v));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browsers_are_told_from_players() {
        let b = |a: &str| browser(a, &[]).map(|b| b.1);
        assert_eq!(b("Chrome").as_deref(), Some("Chrome"));
        assert_eq!(b("Chrome._crx_agimnkijcaah").as_deref(), Some("Chrome"));
        assert_eq!(b("MSEdge").as_deref(), Some("Edge"));
        assert_eq!(b("308046B0AF4A39CB").as_deref(), Some("Firefox"));
        assert_eq!(b("SamsungInternet.ABC123").as_deref(), Some("Samsung Internet"));
        for a in ["Internet", "Internet.exe", r"C:\Program Files\Samsung\Internet\Internet.exe", "Samsung.Internet", "SamsungElectronics.Browser_x!Internet"] { assert_eq!(b(a).as_deref(), Some("Samsung Internet"), "{a}"); }
        // its window has another id: found by its folder
        let g = Group { key: String::new(), name: "Internet".into(), aumid: Some("Other".into()), exe: Some(r"C:\Program Files\Samsung\Internet\Application\SBrowser.exe".into()), pin: None, suite: false, windows: Vec::new() };
        assert_eq!(browser("Internet", &[g]).unwrap().0, "sbrowser");
        for a in ["InternetRadio.exe", "Some.InternetRadio!App"] { assert_eq!(b(a), None, "{a}"); }
        assert_eq!(b("Brave.exe").as_deref(), Some("Brave"));
        for a in ["Spotify.exe", "GalaxyStudio.Music", "Microsoft.ZuneMusic_8wekyb3d8bbwe!Microsoft.ZuneMusic", "msedgewebview2.exe", ""] { assert_eq!(b(a), None, "{a}"); }
    }

    #[test]
    fn titles_and_sites() {
        assert_eq!(clean_title("(3) How to build a shed - YouTube"), "How to build a shed");
        assert_eq!(clean_title("(I Can't Get No) Satisfaction"), "(I Can't Get No) Satisfaction");
        assert_eq!(clean_title(" - YouTube"), "- YouTube");
        let s = |w: &str| site(w, "My video", "Chrome");
        assert_eq!(s("(3) My video - YouTube - Google Chrome").as_deref(), Some("YouTube"));
        assert_eq!(site("My video - YouTube and 3 more pages - Personal - Microsoft\u{200b} Edge", "My video", "Edge").as_deref(), Some("YouTube"));
        assert_eq!(site("My video \u{2013} YouTube \u{2014} Mozilla Firefox", "My video", "Firefox").as_deref(), Some("YouTube"));
        assert_eq!(s("My video - Google Chrome"), None);
        assert_eq!(s("Mail - Google Chrome"), None);
    }

    #[test]
    fn skipping_stays_inside() {
        let m = MediaInfo { pos_ms: 5000, dur_ms: 20_000, ..Default::default() };
        assert_eq!((skip(&m, false, -10_000), skip(&m, false, 30_000), skip(&m, false, 10_000)), (0, 20_000, 15_000));
    }
}
