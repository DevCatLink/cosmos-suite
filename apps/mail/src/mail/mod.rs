//! Mail engine: protocols (IMAP, SMTP, OAuth), the local cache and the background sync.
//! Nothing in here touches the UI; the UI talks to `sync::Engine` and reads the cache.

pub mod account;
pub mod creds;
#[path = "../../../common/mail/html.rs"]
pub mod html;
#[path = "../../../common/mail/imap.rs"]
pub mod imap;
#[path = "../../../common/mail/mime.rs"]
pub mod mime;
pub mod net;
pub mod oauth;
#[path = "../../../common/mail/smtp.rs"]
pub mod smtp;
pub mod store;
pub mod sync;
#[path = "../../../common/mail/util.rs"]
pub mod util;

/// %LOCALAPPDATA%\GalaxyStudio\Mail
pub fn data_dir() -> std::path::PathBuf {
    std::env::var_os("LOCALAPPDATA").map(std::path::PathBuf::from).unwrap_or_else(std::env::temp_dir).join("GalaxyStudio").join("Mail")
}
