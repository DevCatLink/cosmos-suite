# Hosting Cosmos Relay in Cosmos Share (laptop side)

Cosmos Relay = "send it to my laptop; if the laptop isn't reachable, the relay server keeps it and
hands it over the moment the laptop is online again" (and the same laptop → phone).
All logic is in the `galaxy_relay` crate (this folder). Cosmos Share only needs one new module and
a few one-line calls, all marked `GALAXY RELAY HOOK`.

## The calls in Cosmos Share

| File | Call |
|---|---|
| `Cargo.toml` | `galaxy-relay = { path = "../relay/galaxy-relay" }` |
| `src/relay_hook.rs` | the module |
| `src/lib.rs` | `relay_hook::start()` at the end of `start_services()`, `relay_hook::network_changed()` in `on_network_change()` |
| `src/link/mod.rs` | `relay_hook::on_hello(s)` after the phone's hello, `relay_hook::on_frame(s, &m)` for `Msg::RelayKeys`, `relay_hook::on_revoke(id)` when either side unpairs |
| `src/ipc.rs`, `src/ui/main_view.rs` | "send to phone" calls `relay_hook::send_files` (direct if the phone is connected or connects within 5 s, else via the relay server) |
| `src/ui/main_view.rs` | `relay_hook::settings_card(ui, cardc)`, and `relay_hook::transfer_lines(ui, cardc)` under the transfer cards |

Cosmos Taskbar hosts Share unchanged (HOSTING.md): nothing to do in the taskbar.

## What runs

* One thread `galaxy-relay` (sleeps on a condvar when off/idle) + one idle TCP connection while
  online: a long-poll answered by the server the moment something arrives (≤ 1 request / 4 min).
* Received files: `Downloads\Galaxy Share` (same as Cosmos Link/Quick Share), a normal history
  entry + "received" pop-up (peer shown as "<phone> (relay server)").
* Metered network (phone hotspot): no automatic downloads (SUITE rule); the card says
  "N files waiting for you (40 MB) · uses phone data" with **Download now**.
* State: `%LOCALAPPDATA%\GalaxyStudio\Share\relay\` — `config.json` (device id, relay token,
  X25519 key pair: per-user folder), `queue.json`, `in\` (partial downloads).

## SSH (registration only)

`ssh.exe -i %USERPROFILE%\.ssh\<key_file> -o BatchMode=yes -o StrictHostKeyChecking=yes -o IdentitiesOnly=yes <user>@<lan_host> /usr/local/bin/galaxy-relay devices-put`
(then `<host>` if the home address doesn't answer). The device list (ids + token SHA-256 only)
goes in on stdin; the server answers with its LAN address, LAN certificate fingerprint and public
URL. The key is never opened by our code.

Nothing about the server is built in. `user`, `lan_host`, `host`, `port` and `key_file` come from
`%LOCALAPPDATA%\GalaxyStudio\update.json`, which Cosmos Update owns (read only here;
`SshTarget::from_settings`). Without them the card says "Not set up on this PC". A PC that is
already registered keeps working without the file: it is only needed to register a PC or a phone.

## Status the UI can show (`Host::status()`)

`line` for the card: "Off" · "Setting up your relay server…" · "On · open Cosmos Link on your phone
once to finish" · "On · nothing waiting" · "2 files on the way to your phone" · "Relay server not
reachable · trying again in 1 min" · "Couldn't set up the relay server: …". `items[]` = one line per
transfer: "Uploading to relay server · 40 %", "Waiting on relay server · delivered when your phone is
online", "Delivered via relay server", "Receiving via relay server · 40 %".
