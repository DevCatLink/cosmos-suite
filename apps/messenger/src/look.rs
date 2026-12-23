//! The Cosmos look: our colours and shapes for WhatsApp Web, as one style sheet (assets/look/galaxy.css).
//!
//! It is loaded as a browser extension that holds nothing but that style sheet: no script runs in the
//! page, nothing is read from it, and no request is made. The browser adds the styles while the page
//! loads. When the runtime can't do this, or the style sheet no longer fits the page (see its header),
//! WhatsApp Web simply looks the way WhatsApp made it.
use std::path::Path;
use std::rc::Rc;

use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::*;
use windows::core::{HSTRING, Interface, PWSTR};

use crate::util::data_dir;

const NAME: &str = "Cosmos look";
const FILES: [(&str, &str); 2] = [
    ("manifest.json", include_str!("../assets/look/manifest.json")),
    ("galaxy.css", include_str!("../assets/look/galaxy.css")),
];

/// Writes the extension's files where they are missing or from another version.
fn write_files(folder: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(folder)?;
    for (name, text) in FILES {
        let p = folder.join(name);
        if std::fs::read(&p).ok().as_deref() != Some(text.as_bytes()) { std::fs::write(&p, text)?; }
    }
    Ok(())
}

/// Adds or removes the look in this browser profile. It counts for pages loaded afterwards. `done` gets
/// whether the look is as asked, and is always called once.
pub fn apply(profile: Option<ICoreWebView2Profile>, on: bool, done: impl Fn(bool) + 'static) {
    let done: Rc<dyn Fn(bool)> = Rc::new(done);
    let Some(p7) = profile.and_then(|p| p.cast::<ICoreWebView2Profile7>().ok()) else { return done(!on) };
    let started = if on { add(&p7, done.clone()) } else { remove(&p7, done.clone()) };
    if started.is_err() { done(!on); }
}

/// Adding it again from the same folder reinstalls it, so a new version's styles are picked up.
fn add(p7: &ICoreWebView2Profile7, done: Rc<dyn Fn(bool)>) -> windows::core::Result<()> {
    let folder = data_dir().join("look");
    write_files(&folder).map_err(|_| windows::core::Error::from(windows::Win32::Foundation::E_FAIL))?;
    let h = ProfileAddBrowserExtensionCompletedHandler::create(Box::new(move |hr, ext| {
        done(hr.is_ok() && ext.is_some());
        Ok(())
    }));
    unsafe { p7.AddBrowserExtension(&HSTRING::from(folder.as_os_str()), &h) }
}

fn remove(p7: &ICoreWebView2Profile7, done: Rc<dyn Fn(bool)>) -> windows::core::Result<()> {
    let h = ProfileGetBrowserExtensionsCompletedHandler::create(Box::new(move |_, list| {
        let Some(ext) = list.and_then(|l| find(&l)) else { done(true); return Ok(()) };
        let d = done.clone();
        let h = BrowserExtensionRemoveCompletedHandler::create(Box::new(move |hr| { d(hr.is_ok()); Ok(()) }));
        if unsafe { ext.Remove(&h) }.is_err() { done(false); }
        Ok(())
    }));
    unsafe { p7.GetBrowserExtensions(&h) }
}

fn find(list: &ICoreWebView2BrowserExtensionList) -> Option<ICoreWebView2BrowserExtension> {
    let mut n = 0u32;
    unsafe {
        list.Count(&mut n).ok()?;
        (0..n).filter_map(|i| list.GetValueAtIndex(i).ok()).find(|e| {
            let mut p = PWSTR::null();
            e.Name(&mut p).is_ok() && take_pwstr(p) == NAME
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn styles_only() {
        let m: serde_json::Value = serde_json::from_str(FILES[0].1).unwrap();
        assert_eq!(m["name"], NAME);
        for key in ["permissions", "host_permissions", "background", "web_accessible_resources"] { assert!(m.get(key).is_none()); }
        let scripts = m["content_scripts"].as_array().unwrap();
        assert_eq!(scripts.len(), 1);
        assert!(scripts[0].get("js").is_none());
        assert_eq!(scripts[0]["matches"], serde_json::json!(["https://web.whatsapp.com/*"]));
        assert_eq!(scripts[0]["css"], serde_json::json!([FILES[1].0]));
    }

    /// A style sheet can only reach the network through these; comments may mention them.
    #[test]
    fn no_requests() {
        let mut css = String::new();
        let mut rest = FILES[1].1;
        while let Some((before, after)) = rest.split_once("/*") {
            css += before;
            rest = after.split_once("*/").unwrap().1;
        }
        css += rest;
        for word in ["url(", "@import", "image-set(", "http"] { assert!(!css.contains(word), "{word}"); }
        assert_eq!(css.matches('{').count(), css.matches('}').count());
    }

    #[test]
    fn files_are_updated() {
        let dir = std::env::temp_dir().join(format!("galaxy-look-{}", std::process::id()));
        write_files(&dir).unwrap();
        std::fs::write(dir.join("galaxy.css"), "old").unwrap();
        write_files(&dir).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("galaxy.css")).unwrap(), FILES[1].1);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
