//! Errors in plain words: these strings are shown to the user as they are.

use std::fmt;

#[derive(Debug, Clone, PartialEq)]
pub enum Error {
    /// Something in Server settings is missing or invalid (the message says what).
    NotSetUp(String),
    /// Windows' OpenSSH client isn't installed.
    SshMissing,
    /// The key file named in Server settings doesn't exist (the path is shown, never the key).
    KeyMissing(String),
    HostNotFound(String),
    /// The server's host key isn't in known_hosts yet.
    HostNotTrusted(String),
    /// The server's host key differs from the one in known_hosts.
    HostKeyChanged(String),
    KeyRejected,
    /// The downloads are private and the server wants the access code (true = the one stored here is wrong).
    NeedsCode(bool),
    Unreachable(String),
    TimedOut,
    /// A file or folder doesn't exist on the server.
    RemoteMissing(String),
    /// The manifest isn't signed with the Cosmos Suite key (or was changed after signing).
    BadSignature,
    BadManifest(String),
    /// A downloaded file isn't the one the manifest describes.
    HashMismatch(String),
    /// A path would leave the galaxy-studio folder or the install folder.
    Unsafe(String),
    Io(String),
    Failed(String),
}

pub type Result<T> = std::result::Result<T, Error>;

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::NotSetUp(m) => write!(f, "{m}"),
            Error::SshMissing => write!(f, "Windows' SSH client isn't installed. Turn on \"OpenSSH Client\" in Windows Settings → System → Optional features."),
            Error::KeyMissing(p) => write!(f, "The key file {p} doesn't exist. Check the key file name in Server settings."),
            Error::HostNotFound(h) => write!(f, "Couldn't find the server \"{h}\". Check the server name and your internet connection."),
            Error::HostNotTrusted(h) => write!(f, "This PC doesn't trust {h} yet: run ssh once in a terminal to trust the server, then try again."),
            Error::HostKeyChanged(h) => write!(f, "The server {h} identifies itself differently than before. If you changed the server, run ssh once in a terminal to trust the server again; otherwise don't continue."),
            Error::KeyRejected => write!(f, "The server didn't accept the key. Check the user name and the key file name in Server settings."),
            Error::NeedsCode(false) => write!(f, "The downloads are private. Open Cosmos Update and enter the access code under Settings → Private downloads."),
            Error::NeedsCode(true) => write!(f, "The server doesn't accept the access code stored on this PC. Open Cosmos Update and enter it again under Settings → Private downloads."),
            Error::Unreachable(h) => write!(f, "Couldn't reach {h}. Check your internet connection or try again later."),
            Error::TimedOut => write!(f, "The server took too long to answer. Try again later."),
            Error::RemoteMissing(p) => write!(f, "{p} doesn't exist on the server."),
            Error::BadSignature => write!(f, "The update list on the server isn't signed by your laptop's Cosmos Suite key, so it was ignored."),
            Error::BadManifest(m) => write!(f, "The update list on the server is damaged: {m}"),
            Error::HashMismatch(p) => write!(f, "The download of {p} was damaged or changed, so it was thrown away."),
            Error::Unsafe(m) => write!(f, "Refused for safety: {m}"),
            Error::Io(m) => write!(f, "{m}"),
            Error::Failed(m) => write!(f, "{m}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self { Error::Io(e.to_string()) }
}
