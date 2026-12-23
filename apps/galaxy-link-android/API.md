# Cosmos Link API for other Cosmos Suite phone apps

Cosmos Link owns the phone ↔ laptop connection. Other suite apps (Cosmos Gallery, Cosmos Mail,
Cosmos Chat …) never talk to the laptop themselves; they hand work to Cosmos Link with an
**explicit intent** to `com.galaxystudio.link/.ApiActivity`. No AIDL, no bound service, no new
protocol messages: it maps onto the existing `send_files` / `send_url` core commands.

## Security
- Permission `com.galaxystudio.permission.LINK_API`, `protectionLevel="signature"`: only apps signed
  with the Cosmos Suite key can start ApiActivity.
- Every suite app **defines** the permission too (same signature, so Android allows it) and uses it,
  so it is granted no matter which app was installed first.
- Clients add `<queries><package android:name="com.galaxystudio.link"/></queries>` to see whether Link
  is installed (hide/explain the action when it isn't).

## Actions
| Action | Data | Effect |
|---|---|---|
| `com.galaxystudio.link.api.SEND` | `ClipData` of content URIs + `FLAG_GRANT_READ_URI_PERMISSION`; extras `open` (boolean, default false), `url_after` (String, optional) | Queues the files for the laptop (resumable, Wi-Fi/hotspot only, like the share sheet). With `open=true` Link also sends `url{href:"galaxystudio:open?name=<file name>"}` per file. `url_after` is sent after the files were queued. Shows a toast. |
| `com.galaxystudio.link.api.URL` | extra `href` | Sends `url{href}` if connected. Allowed schemes: `https`, `http`, `mailto`, `galaxystudio`. |

Client helper: `galaxy-android-kit/java/com/galaxystudio/kit/LinkClient.java`.

## Laptop side (Cosmos Share) — needed for the `galaxystudio:` links
Cosmos Share's `open_url` currently opens only http(s) links. For "Open on laptop" and
"Continue on laptop" it must also handle:

- `galaxystudio:open?name=<percent-encoded file name>` — open that received file with its default
  app (images → Cosmos Gallery/Photo, videos → Cosmos Gallery). The URL can arrive **before** the
  file (files are queued, the link is sent right away): remember pending names for 10 minutes and
  open the file when `incoming_done` finishes a file whose offered name matches (Share may rename
  it to a unique name on disk; match the offered name). If the file already arrived in the last
  10 minutes, open it immediately.
- `galaxystudio:compose?to=…&cc=…&subject=…&body=…&attach=<name>&attach=<name>` (Cosmos Mail's
  "Continue on laptop") — run `GalaxyMail.exe --compose --to … --subject … --body … --attach <path>`
  with each `attach` resolved like `open` above (wait for the attachments to arrive first).
- `mailto:` — hand to the default mail app (Cosmos Mail when it is the default).

Until Cosmos Share does this, files still arrive in Downloads\Galaxy Share; only the automatic
opening / draft hand-off is missing.
