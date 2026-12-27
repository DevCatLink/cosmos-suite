# Cosmos Mail — how to use

Cosmos Mail is the e-mail app of Cosmos Suite, made for your Galaxy Book S. It starts fast, uses no
CPU while it waits for mail, and keeps your passwords in Windows Credential Manager (never in a file).

## Start

1. Keep `GalaxyMail.exe` and `libunwind.dll` together in `C:\Cosmos Suite\GalaxyMail\`.
2. Double-click `GalaxyMail.exe`. The first time, the whole window is the **Add your e-mail**
   screen: pick your provider from the grid, then sign in. The inbox appears once the account works.

If something goes wrong at start, a message box says why, and details are in
`%LOCALAPPDATA%\GalaxyStudio\Mail\mail.log`.

## Add an account

1. Pick your provider: Gmail, Outlook (Outlook.com, Hotmail, Microsoft 365), GMX, WEB.DE, iCloud,
   Yahoo or Other (any IMAP account). More accounts later: Settings → Accounts → Add account.
2. Type your name and e-mail address.
3. Choose how to sign in:
   - **App password** (works for Gmail, GMX, WEB.DE, iCloud, Yahoo and most others). Click
     **Create an app password**; the provider's page opens in your browser. Copy the password it
     shows and paste it into Cosmos Mail.
     - Gmail: 2-Step Verification must be on. Page: <https://myaccount.google.com/apppasswords>
     - Microsoft: <https://account.live.com/proofs/AppPassword> — but most Outlook.com accounts no
       longer allow passwords for IMAP. Use **Sign in with Microsoft** instead.
     - GMX / WEB.DE: first allow "POP3/IMAP" in the web mail settings.
     - iCloud: account.apple.com → Sign-In and Security → App-Specific Passwords.
   - **Sign in with Google / Microsoft** (OAuth). This needs your own client ID — see below.
4. Click **Sign in**. Cosmos Mail tests receiving and sending. Only when both work is the account
   saved, and the password goes into Windows Credential Manager.

Server settings are filled in for you. Open **Server settings** only for unusual providers.

## Your own client ID for "Sign in with Google / Microsoft"

Cosmos Mail has no built-in client ID (it doesn't borrow another app's). Make one once:

### Google (Gmail)
1. Open <https://console.cloud.google.com/>, create a project (any name, e.g. "Cosmos Mail").
2. **APIs & Services → Library**: enable **Gmail API**.
3. **APIs & Services → OAuth consent screen**: User type **External**, app name "Cosmos Mail",
   your e-mail as support and developer contact. Under **Test users** add your Gmail address.
4. **APIs & Services → Credentials → Create credentials → OAuth client ID**,
   Application type **Desktop app**. Copy the **Client ID** and **Client secret**.
5. In Cosmos Mail: **Settings → More → Sign-in apps**, paste the Client ID, paste the secret and click
   **Save** (the secret goes to Credential Manager).
6. Note: while the Google project is in "Testing", Google ends the sign-in after 7 days and you'll
   see "Sign in again". To avoid that, press **Publish app** on the consent screen (Google then
   shows an "unverified app" warning once — that's your own app, you can continue), or simply use
   a Gmail app password instead.

### Microsoft (Outlook.com, Hotmail, Microsoft 365)
1. Open <https://entra.microsoft.com/> → **App registrations → New registration**.
2. Name "Cosmos Mail". Supported account types: **Accounts in any organizational directory and
   personal Microsoft accounts**.
3. Redirect URI: platform **Public client/native (mobile & desktop)** (in "Authentication" it is called **Mobile and desktop applications**), URI `http://localhost`.
4. After creating: **API permissions → Add a permission → APIs my organization uses** → search
   "Office 365 Exchange Online" → Delegated → **IMAP.AccessAsUser.All** and **SMTP.Send**.
   Also add Microsoft Graph → **offline_access**.
5. **Authentication**: make sure "Allow public client flows" is **Yes**.
6. Copy the **Application (client) ID** into Cosmos Mail → **Settings → More → Sign-in apps**.

When you sign in, your browser opens the Google/Microsoft page. After you agree, the tab says
"Cosmos Mail is signed in" and you can close it.

## Reading mail

- **All inboxes** shows every account together. Each account shows Inbox, Drafts, Sent and Trash;
  everything else is under **More folders**. On smaller windows the folder list opens from the ☰ button.
- Replies are grouped into conversations. Click the header of an older message to open it.
- **Images from the internet are hidden** to protect your privacy (senders can see when you open a
  mail). Click **Show images**, or **Always from this sender**. Settings → More → Reading & privacy changes this.
- The **⋯** menu at the top has Read/unread, Flag, Move, Spam and **Open in browser** (shows complicated
  newsletters exactly as designed). The ⋯ on a single message replies to that message.
- Attachments: click one for **Open**, **Save to Downloads**, **Save as…**, **Open in Galaxy
  Gallery**, **Edit in Cosmos Photo**, **Show in Cosmos Files**, **Share with Cosmos Share**.

## Touch (One UI style)

- **Swipe** a message left = Delete, right = Archive (change in Settings → More → Reading & privacy).
- **Long-press** a message (or tap its round picture) to select several; a floating bar appears
  with Read, Flag, Archive, Move, Spam, Delete.
- **Undo** appears for 6 seconds after archiving, deleting or moving.

## Writing

- The blue **Compose** button (or Ctrl+N).
- Formatting: **B**, *I*, lists, quote and link buttons. You see it styled while typing; the mail is
  sent as normal formatted e-mail plus a plain-text copy.
- Attach: the paper clip (any file), the photo button (Cosmos picker), or drag files onto the window.
- Closing the editor saves it to **Drafts**. While typing it's saved every few seconds, so nothing
  is lost if the laptop turns off.
- Without internet, messages wait in the **Outbox** and go out automatically when you're online.

## Search

Type in the search pill (Ctrl+E). Results from downloaded mail appear instantly; press **Enter** or
**Search on server** to include older mail that isn't on the laptop.

## Notifications and the tray

- New mail shows a Windows notification; click it to open the message.
- Closing the window keeps Cosmos Mail in the tray (blue envelope by the clock) so push mail keeps
  working. Right-click the tray icon for **New message**, **Check for mail now**, **Quit**.
- The taskbar button shows the unread count.
- Settings → Notifications: **Start with Windows**. With notifications on, Cosmos Mail adds itself to
  Start (folder Cosmos Suite) once — that makes Windows notifications reliable.

## Phone hotspot

On a metered connection (your phone's hotspot) a **Using phone data** chip appears. Cosmos Mail then
only downloads message headers, loads a message when you open it, and keeps remote images off.

## Settings

Four sections: **Accounts**, **Notifications**, **Appearance** and **More** (Sync & storage, Reading &
privacy, Keyboard shortcuts, Default e-mail app, Sign-in apps, About). The defaults are fine for most people.

Look (version 0.2): Cosmos Mail uses the One UI 9 dark colours with Samsung Email's coral accent;
flagged mail is marked in amber. Appearance → Colours changes it for every Cosmos app.

## Battery

Sync work runs on the efficient cores. With battery saver on, folders are checked 3× less often;
push for the inbox stays on. While idle Cosmos Mail uses no CPU.

## Make it your e-mail app

Settings → More → Default e-mail app → **Set as default**. Windows Settings opens: choose Cosmos Mail for MAILTO.
Then e-mail links and the other Cosmos Suite apps ("Email it") open Cosmos Mail.

Other apps can also start it with `GalaxyMail.exe --compose --attach "C:\path\file.jpg"` or a
`mailto:` link.

## Keyboard shortcuts (change them in Settings → More → Keyboard shortcuts)

| Action | Keys |
|---|---|
| New message | Ctrl+N |
| Reply / Reply all / Forward | Ctrl+R / Ctrl+Shift+R / Ctrl+F |
| Delete | Delete |
| Archive | E |
| Send | Ctrl+Enter |
| Search | Ctrl+E |
| Next / previous message | Down / Up (or J / K) |
| Read / unread | Ctrl+Q |
| Flag | Ctrl+Shift+G |
| Sync now | F5 |
| Settings | Ctrl+, |

## Performance test

Start `GalaxyMail.exe --perf`. Once per second a line is added to
`%LOCALAPPDATA%\GalaxyStudio\Mail\perf.jsonl` with start time, frame times, memory, CPU and how long
opening a message took. Ctrl+Shift+P shows a small live overlay.

## Where things are

- Mail cache, settings, logs: `%LOCALAPPDATA%\GalaxyStudio\Mail\`
- Passwords and sign-ins: Windows Credential Manager → Windows Credentials → `GalaxyStudio.Mail/…`
- Removing an account deletes its downloaded mail and saved sign-in from this laptop only.

## What's new in 0.2.7

- **Delete and Archive with the filter "Unread":** they now only take the mails you saw in the list. Before, opening an unread conversation and deleting it also moved its older mails, your own answers in Sent included.
- After you delete or archive a mail, the next one opens, also with a filter on. Removing another mail from the list no longer closes the one you're reading.
- Attachments you open or save are marked as coming from the internet, as other mail programs do. Word and Excel then open them in their protected view first, and Windows checks programs before they start.
- "Empty folder" says how many mails it deletes, and that older mails not loaded here stay on the server.
- If you sign out of Windows or shut down while writing, the mail is kept in Drafts.

## What's new in 0.2.6

- The window comes back by itself after a graphics driver update. Before, it could stay blank until something moved.
- Opens faster from the second start on.
- The window for attaching files shows folder lists correctly and no longer downloads online-only files just to show a preview.
- The processor share in the settings is right on PCs that don't have exactly 8 cores.
- Newer SQLite for the mail storage.

## What's new in 0.2.5
Bug fixes only; nothing looks or works differently on purpose.
- While you write, Delete, Enter, the arrow keys, Escape and Ctrl+A act on your text, not on your mails.
- Mails, drafts and mails waiting in the Outbox no longer get lost or sent twice when the connection breaks, the disk is full or the laptop goes to sleep at the wrong moment.
- After standby or a change of network, new mail arrives again by itself. Without a connection you're no longer asked to sign in again.
- Attachments with the same name, long names or special names open the right file.
- Damaged mails or mails with extreme formatting no longer crash the app, and a damaged mail store is set aside instead of stopping the start.
- The window comes back after a graphics driver update or reset.
- Times of older mails are right in summer and winter time, and text in the search and address boxes is centred again.
- The photo picker shows its folders below each other, and no longer downloads pictures that are only in OneDrive.

## What's new in 0.2.4
- If you delete, archive or move a message and close the window right away, the server now gets the change after the 6 seconds for Undo. Before, that could wait until the next mail activity.
- The photo picker no longer tries again and again to load a picture it can't show.
- The Start menu folder is now called Cosmos Suite. Cosmos Mail moves its own entry there, and notifications keep working.
- Newer updater: private downloads are supported once you enter your access code in Cosmos Update.

## What's new in 0.2.3
- Cosmos Mail no longer redraws nonstop while nothing changes. That used processor time and battery.

## What's new in 0.2.2
- Bcc is kept when you save a message to Drafts or edit one waiting in the Outbox. Before, it was dropped silently. A saved draft holds its Bcc addresses in your own Drafts folder; they are not in the message that gets sent.
- Two attachments with the same name are both kept when you forward a message or reopen a draft.
- An unsent forward keeps its attachments when Cosmos Mail restarts.
- Bold, italic and links stay editable in a saved draft, and a reopened reply stays in its conversation.

## What's new in 0.2.1
- New One UI 9-style app icon: a red squircle with a white envelope, in the colour of Samsung's Samsung Email app. It shows in the taskbar, the title bar, Start, Explorer and Default apps.
- Notifications (toasts) use the new icon too: Cosmos Mail refreshes its toast icon file when it changes.
- If Windows still shows the old icon, its icon cache hasn't caught up yet: sign out and back in (or restart Explorer).
- **Reopens the way you left it**: same size, place and monitor, and maximized if it was maximized (also when you minimized it from maximized); un-maximizing still returns to your old size. If that monitor is gone it opens centred on the main screen. It also reopens the mailbox you had open (Flagged or a folder). Turn it off for every app in Cosmos Settings → Cosmos Suite → *Remember window size and position*; start the app once with `--reset-window` (with the app closed) to forget just this app's window.
