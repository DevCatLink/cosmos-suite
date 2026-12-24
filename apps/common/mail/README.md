# Mail protocol code

IMAP, SMTP, MIME, HTML clean-up and small helpers (dates, Base64) for Cosmos Mail on Windows (`apps/mail`) and on Android (`apps/mail-android/engine`).

These are source files, not a crate: each app takes them in as modules with `#[path]`, because they use its own
`net` (connections and certificates) and `store::NewMsg` through `super::`.
