//! Cosmos Mail engine for the phone: the laptop app's IMAP/SMTP/MIME/HTML code (copied from
//! apps/mail/src/mail, trimmed: password sign-in only, Android CA store, no SQLite) plus a small
//! JSON cache and the phone's sync. No UI, no Android APIs: shared by the UI library and the
//! background job library.

pub mod account;
pub mod html;
pub mod imap;
pub mod mime;
pub mod net;
pub mod smtp;
pub mod store;
pub mod sync;
pub mod util;
