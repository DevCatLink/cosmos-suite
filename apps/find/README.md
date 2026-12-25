# Cosmos Find

Finds any file on the PC by its name, at once. `GalaxyFind.exe` ships in the folder of Cosmos Index and does nothing
until someone switches it on (`--install`, off again with `--uninstall`). Windows asks for an administrator both times.

- **How:** a Windows service reads the names of all files from the table of each built-in NTFS drive, and later only
  what changed, from the drive's change journal. It looks at the journal when a question comes and every five minutes,
  so it does nothing in between. If a drive has no journal yet, it asks Windows to keep one. Otherwise it never writes
  to a drive, except its own lists in `Program Files\Cosmos Suite\Find\data`.
- **Not covered:** USB sticks, network folders, drives that aren't NTFS. `NotCovered` tells the app to search folder by
  folder. A file with several names (hard links) is found by one of them.
- **Who sees what:** the service knows everyone's file names, so before it answers it opens each folder in the name of
  the person asking, and leaves out what they may not open. Only people signed in at this PC can ask, not the network.
- **Rights:** the program runs as a service from `Program Files`, where only administrators can replace it, and gives
  up all rights of the system account but three. After an update of the suite the running service stays as it is; run
  `--install` again to replace it (`status()` has its version).
- **For apps:** `client/` is a small crate; the protocol is in `src/proto.rs`.

Tests: `cargo test --target x86_64-unknown-linux-gnu` for the list, the search and the saved file. `cargo build --release
--features test-source`, then `GalaxyFind.exe --test-service C:\some\folder` serves one normal folder through the
real pipe, without a service or an administrator, also in Wine. Never ship a build with that feature.
