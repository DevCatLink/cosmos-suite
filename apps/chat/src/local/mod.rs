//! What the local AI keeps on this PC: chats, projects and notes (`store.rs`), and how they get to the user's other
//! PCs (`sync.rs`, `wire.rs`). The main window works with the store; the writing helper, which always runs, does the
//! sharing. The two only meet in the files of the store.
pub mod store;
pub mod sync;
pub mod wire;
