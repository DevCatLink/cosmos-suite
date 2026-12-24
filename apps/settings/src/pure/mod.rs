//! Pure logic without any Windows calls, so it can be unit-tested on the build machine
//! (`apps/settings-tools/puretest`, `cargo test` on the host).

pub mod buds;
pub mod cmdline;
pub mod indexall;
pub mod journal;
pub mod json_merge;
pub mod pointers;
pub mod search;
pub mod speed;
pub mod startup_bits;
pub mod undo_logic;
