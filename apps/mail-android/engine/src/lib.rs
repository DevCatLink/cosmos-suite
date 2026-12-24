//! Cosmos Mail engine for the phone: the laptop app's IMAP/SMTP/MIME/HTML code (copied from
//! apps/mail/src/mail, trimmed: password sign-in only, Android CA store, no SQLite) plus a small
//! JSON cache and the phone's sync. No UI, no Android APIs: shared by the UI library and the
//! background job library.

pub mod account;
#[path = "../../../common/mail/html.rs"]
pub mod html;
#[path = "../../../common/mail/imap.rs"]
pub mod imap;
#[path = "../../../common/mail/mime.rs"]
pub mod mime;
pub mod net;
#[path = "../../../common/mail/smtp.rs"]
pub mod smtp;
pub mod store;
pub mod sync;
#[path = "../../../common/mail/util.rs"]
pub mod util;
