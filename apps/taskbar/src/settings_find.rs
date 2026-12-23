//! Settings in the search: the pages of Windows' own Settings app (URIs from Microsoft's list
//! "Launch Windows Settings"), a few classic control panels, and every row of Cosmos Settings
//! (settings_index.rs). English and German words find them.

use std::sync::OnceLock;

use crate::launcher::fold;
use crate::settings_index::{INDEX, SYNONYMS};

/// One result, best first in `find`.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    /// Lower is better, on the scale the search uses for apps and actions.
    pub rank: u32,
    pub title: String,
    pub subtitle: String,
    pub glyph: &'static str,
    /// What `open` takes: a "ms-settings:" address, a control panel, or "galaxy-settings:page|sub|card|row".
    pub id: String,
}

const GALAXY: &str = "galaxy-settings:";
const GEAR: &str = "\u{E713}";

/// English name, German name, further words (English and German), address.
type Win = (&'static str, &'static str, &'static str, &'static str);
#[rustfmt::skip]
const WINDOWS: &[Win] = &[
    // ---- System
    ("Display", "Bildschirm", "screen monitor resolution scale brightness anzeige auflösung skalierung helligkeit hdr", "ms-settings:display"),
    ("Advanced display settings", "Erweiterte Anzeigeeinstellungen", "refresh rate hz bildwiederholrate aktualisierungsrate monitor", "ms-settings:display-advanced"),
    ("Night light", "Nachtmodus", "nachtlicht blue light blaulicht warm", "ms-settings:nightlight"),
    ("Graphics settings", "Grafikeinstellungen", "gpu graphics card grafikkarte grafik hardware acceleration vrr games spiele", "ms-settings:display-advancedgraphics"),
    ("Sound", "Sound", "audio volume output input lautstärke ton klang ausgabe eingabe lautsprecher speakers kopfhörer headphones", "ms-settings:sound"),
    ("Volume mixer", "Lautstärkemixer", "app volume per app lautstärke mixer", "ms-settings:apps-volume"),
    ("Sound devices", "Audiogeräte", "all sound devices alle audiogeräte speakers lautsprecher", "ms-settings:sound-devices"),
    ("Default microphone", "Standardmikrofon", "mic input mikrofon eingabe pegel level", "ms-settings:sound-defaultinputproperties"),
    ("Notifications", "Benachrichtigungen", "toasts banners mitteilungen", "ms-settings:notifications"),
    ("Do not disturb & focus", "Nicht stören und Fokus", "quiet hours focus assist benachrichtigungsassistent ruhezeiten konzentration", "ms-settings:quiethours"),
    ("Power & battery", "Netzbetrieb und Akku", "sleep screen off power mode energie strom standby bildschirm aus energiemodus leistung", "ms-settings:powersleep"),
    ("Battery saver", "Energiesparmodus", "energy saver stromsparen akku battery", "ms-settings:batterysaver"),
    ("Battery usage", "Akkuverbrauch", "battery use per app akkunutzung verbrauch", "ms-settings:batterysaver-usagedetails"),
    ("Storage", "Speicher", "disk space drive free speicherplatz festplatte laufwerk", "ms-settings:storagesense"),
    ("Storage Sense", "Speicheroptimierung", "cleanup temp files automatic bereinigung temporäre dateien aufräumen", "ms-settings:storagepolicies"),
    ("Cleanup recommendations", "Bereinigungsempfehlungen", "clean up large unused files aufräumen große dateien", "ms-settings:storagerecommendations"),
    ("Disks & volumes", "Datenträger und Volumes", "partition format drive letter ssd festplatte laufwerksbuchstabe formatieren", "ms-settings:disksandvolumes"),
    ("Default save locations", "Standardspeicherorte", "where new content is saved speicherort neue inhalte", "ms-settings:savelocations"),
    ("Multitasking", "Multitasking", "snap windows virtual desktops alt tab fenster andocken einrasten virtuelle desktops", "ms-settings:multitasking"),
    ("Clipboard", "Zwischenablage", "clipboard history copy paste verlauf kopieren einfügen", "ms-settings:clipboard"),
    ("Remote Desktop", "Remotedesktop", "rdp remote access fernzugriff", "ms-settings:remotedesktop"),
    ("Projecting to this PC", "Auf diesen PC projizieren", "wireless display miracast cast drahtlos anzeigen", "ms-settings:project"),
    ("Nearby sharing", "Umgebungsfreigabe", "share across devices geräteübergreifend teilen freigabe", "ms-settings:crossdevice"),
    ("Activation", "Aktivierung", "product key licence license edition produktschlüssel lizenz", "ms-settings:activation"),
    ("Troubleshoot", "Problembehandlung", "fix problems troubleshooter fehler beheben reparieren", "ms-settings:troubleshoot"),
    ("Recovery", "Wiederherstellung", "reset this pc advanced startup uefi go back zurücksetzen erweiterter start", "ms-settings:recovery"),
    ("For developers", "Für Entwickler", "developer mode sudo terminal entwicklermodus", "ms-settings:developers"),
    ("Device encryption", "Geräteverschlüsselung", "bitlocker encryption verschlüsselung", "ms-settings:deviceencryption"),
    ("Find my device", "Mein Gerät suchen", "lost laptop locate verloren orten", "ms-settings:findmydevice"),
    ("About", "Info", "pc name rename specs windows version ram processor device id umbenennen gerätename prozessor systeminfo", "ms-settings:about"),
    // ---- Bluetooth & devices
    ("Bluetooth", "Bluetooth", "pair headphones buds koppeln kopfhörer geräte devices", "ms-settings:bluetooth"),
    ("Devices", "Geräte", "connected devices usb verbundene geräte", "ms-settings:connecteddevices"),
    ("Printers & scanners", "Drucker und Scanner", "print add printer drucken scannen", "ms-settings:printers"),
    ("Phone Link", "Smartphone-Link", "mobile devices android iphone handy telefon mobile geräte", "ms-settings:mobile-devices"),
    ("Cameras", "Kameras", "webcam", "ms-settings:camera"),
    ("Mouse", "Maus", "pointer speed scroll wheel buttons mausgeschwindigkeit zeigergeschwindigkeit mausrad mausbeschleunigung", "ms-settings:mousetouchpad"),
    ("Touchpad", "Touchpad", "gestures tap gesten tippen scrollen", "ms-settings:devices-touchpad"),
    ("Touch", "Toucheingabe", "touchscreen gestures gesten", "ms-settings:devices-touch"),
    ("Pen & Windows Ink", "Stift und Windows Ink", "s pen stylus handwriting handschrift", "ms-settings:pen"),
    ("AutoPlay", "Automatische Wiedergabe", "usb stick memory card speicherkarte", "ms-settings:autoplay"),
    ("USB", "USB", "usb notifications charging verbindungsbenachrichtigungen laden", "ms-settings:usb"),
    ("Typing", "Eingabe", "autocorrect text suggestions spelling keyboard autokorrektur textvorschläge rechtschreibung tastatur", "ms-settings:typing"),
    // ---- Network & internet
    ("Network & internet", "Netzwerk und Internet", "network status connection verbindung", "ms-settings:network-status"),
    ("Wi-Fi", "WLAN", "wifi wireless internet funknetz", "ms-settings:network-wifi"),
    ("Manage known networks", "Bekannte Netzwerke verwalten", "saved wifi password forget wlan passwort gespeichert vergessen", "ms-settings:network-wifisettings"),
    ("Ethernet", "Ethernet", "lan cable ip address dns kabel ip-adresse", "ms-settings:network-ethernet"),
    ("VPN", "VPN", "virtual private network", "ms-settings:network-vpn"),
    ("Mobile hotspot", "Mobiler Hotspot", "tethering share internet teilen", "ms-settings:network-mobilehotspot"),
    ("Airplane mode", "Flugzeugmodus", "flight mode flugmodus", "ms-settings:network-airplanemode"),
    ("Mobile data", "Mobilfunk", "cellular sim lte 5g esim datentarif", "ms-settings:network-cellular"),
    ("Proxy", "Proxy", "proxy server script", "ms-settings:network-proxy"),
    ("Advanced network settings", "Erweiterte Netzwerkeinstellungen", "adapters network reset data usage adapter netzwerk zurücksetzen datennutzung", "ms-settings:network-advancedsettings"),
    // ---- Personalization
    ("Personalization", "Personalisierung", "look theme design aussehen", "ms-settings:personalization"),
    ("Background", "Hintergrund", "wallpaper desktop picture slideshow hintergrundbild diashow", "ms-settings:personalization-background"),
    ("Colors", "Farben", "dark mode light accent colour transparency dunkelmodus dunkel hell akzentfarbe transparenz", "ms-settings:personalization-colors"),
    ("Themes", "Designs", "desktop icon settings mouse cursor desktopsymbole mauszeiger", "ms-settings:themes"),
    ("Lock screen", "Sperrbildschirm", "screen saver spotlight bildschirmschoner blickpunkt", "ms-settings:lockscreen"),
    ("Start menu (Windows)", "Startmenü (Windows)", "start pinned recommended empfohlen", "ms-settings:personalization-start"),
    ("Taskbar (Windows)", "Taskleiste (Windows)", "taskbar corner overflow behaviours icons symbole", "ms-settings:taskbar"),
    ("Fonts", "Schriftarten", "install font typeface schrift installieren", "ms-settings:fonts"),
    ("Text input", "Texteingabe", "touch keyboard emoji voice typing bildschirmtastatur spracheingabe", "ms-settings:personalization-textinput"),
    ("Touch keyboard", "Bildschirmtastatur", "on-screen keyboard size theme touch tastatur", "ms-settings:personalization-touchkeyboard"),
    ("Dynamic Lighting", "Dynamische Beleuchtung", "rgb keyboard mouse led beleuchtung tastatur", "ms-settings:personalization-lighting"),
    ("Device usage", "Gerätenutzung", "gaming family creativity nutzung", "ms-settings:deviceusage"),
    // ---- Apps
    ("Installed apps", "Installierte Apps", "apps & features uninstall remove programs deinstallieren programme entfernen", "ms-settings:appsfeatures"),
    ("Default apps", "Standard-Apps", "default browser pdf open with file types standardbrowser standardprogramme öffnen mit dateitypen", "ms-settings:defaultapps"),
    ("Startup apps", "Autostart", "startup login sign in starten anmeldung hochfahren", "ms-settings:startupapps"),
    ("Optional features", "Optionale Features", "add feature openssh language packs funktionen hinzufügen", "ms-settings:optionalfeatures"),
    ("Apps for websites", "Apps für Websites", "links open in app", "ms-settings:appsforwebsites"),
    ("Video playback", "Videowiedergabe", "hdr streaming video", "ms-settings:videoplayback"),
    // ---- Accounts
    ("Your info", "Ihre Infos", "account picture microsoft account profile kontobild profilbild benutzerkonto konto", "ms-settings:yourinfo"),
    ("Sign-in options", "Anmeldeoptionen", "pin password hello fingerprint face security key passwort kennwort fingerabdruck gesicht passkey anmelden", "ms-settings:signinoptions"),
    ("Email & accounts", "E-Mail und Konten", "mail accounts used by apps konto", "ms-settings:emailandaccounts"),
    ("Other users", "Andere Benutzer", "add user family child account benutzer hinzufügen familie kind konto", "ms-settings:otherusers"),
    ("Windows backup", "Windows-Sicherung", "sync settings onedrive backup sicherung synchronisieren", "ms-settings:sync"),
    ("Access work or school", "Auf Arbeits- oder Schulkonto zugreifen", "work account domain firma schule arbeit", "ms-settings:workplace"),
    // ---- Time & language
    ("Date & time", "Datum und Uhrzeit", "clock time zone sync uhr zeitzone zeit synchronisieren", "ms-settings:dateandtime"),
    ("Language & region", "Sprache und Region", "display language keyboard layout language pack anzeigesprache tastaturlayout deutsch englisch", "ms-settings:regionlanguage"),
    ("Regional format", "Regionales Format", "date format currency number datumsformat währung format", "ms-settings:regionformatting"),
    ("Advanced keyboard settings", "Erweiterte Tastatureinstellungen", "input method language bar switch layout eingabemethode sprachenleiste", "ms-settings:keyboard-advanced"),
    ("Speech", "Spracherkennung", "voice language microphone stimme sprache", "ms-settings:speech"),
    // ---- Gaming
    ("Game Bar", "Game Bar", "xbox controller overlay spiele", "ms-settings:gaming-gamebar"),
    ("Game captures", "Spielaufzeichnungen", "game dvr recording clips aufnahme spiele", "ms-settings:gaming-gamedvr"),
    ("Game Mode", "Spielemodus", "gaming performance spiele leistung", "ms-settings:gaming-gamemode"),
    // ---- Accessibility
    ("Text size", "Textgröße", "bigger text larger font größere schrift", "ms-settings:easeofaccess-display"),
    ("Visual effects", "Visuelle Effekte", "animations scroll bars transparency animationen bildlaufleisten transparenz", "ms-settings:easeofaccess-visualeffects"),
    ("Mouse pointer & touch", "Mauszeiger und Toucheingabe", "cursor size colour zeiger größe farbe", "ms-settings:easeofaccess-mousepointer"),
    ("Text cursor", "Textcursor", "cursor thickness indicator", "ms-settings:easeofaccess-cursor"),
    ("Magnifier", "Bildschirmlupe", "zoom vergrößern lupe", "ms-settings:easeofaccess-magnifier"),
    ("Color filters", "Farbfilter", "colour blind greyscale grayscale farbenblind graustufen", "ms-settings:easeofaccess-colorfilter"),
    ("Contrast themes", "Kontrastdesigns", "high contrast hoher kontrast", "ms-settings:easeofaccess-highcontrast"),
    ("Narrator", "Sprachausgabe", "screen reader vorlesen", "ms-settings:easeofaccess-narrator"),
    ("Mono audio", "Mono-Audio", "accessibility audio flash barrierefreiheit blitz", "ms-settings:easeofaccess-audio"),
    ("Captions", "Untertitel", "live captions subtitles liveuntertitel", "ms-settings:easeofaccess-closedcaptioning"),
    ("Sticky keys & keyboard", "Einrastfunktion und Tastatur", "sticky keys filter toggle print screen anschlagverzögerung drucktaste barrierefreiheit accessibility", "ms-settings:easeofaccess-keyboard"),
    ("Mouse keys", "Maustasten", "control mouse with keypad zehnertastatur", "ms-settings:easeofaccess-mouse"),
    ("Voice access", "Sprachzugriff", "dictation control by voice diktieren", "ms-settings:easeofaccess-speechrecognition"),
    // ---- Privacy & security
    ("Privacy & security", "Datenschutz und Sicherheit", "general advertising id tracking werbe-id", "ms-settings:privacy"),
    ("Windows Security", "Windows-Sicherheit", "defender antivirus firewall virus virenschutz", "ms-settings:windowsdefender"),
    ("Location access", "Standort", "location gps ortung", "ms-settings:privacy-location"),
    ("Camera access", "Kamerazugriff", "camera permission webcam kamera berechtigung", "ms-settings:privacy-webcam"),
    ("Microphone access", "Mikrofonzugriff", "microphone permission mikrofon berechtigung", "ms-settings:privacy-microphone"),
    ("Diagnostics & feedback", "Diagnose und Feedback", "telemetry data telemetrie diagnosedaten", "ms-settings:privacy-feedback"),
    ("Activity history", "Aktivitätsverlauf", "timeline verlauf", "ms-settings:privacy-activityhistory"),
    ("Search permissions", "Suchberechtigungen", "windows search history safesearch cloud suche suchverlauf", "ms-settings:search-permissions"),
    ("Searching Windows", "Windows durchsuchen", "indexing index search folders indizierung suche", "ms-settings:search"),
    ("App access to files", "Dateisystemzugriff", "file system permission dateien berechtigung", "ms-settings:privacy-broadfilesystemaccess"),
    ("App access to notifications", "Benachrichtigungszugriff", "notification permission benachrichtigungen berechtigung", "ms-settings:privacy-notifications"),
    // ---- Windows Update
    ("Windows Update", "Windows Update", "updates check for updates aktualisierung nach updates suchen", "ms-settings:windowsupdate"),
    ("Update history", "Updateverlauf", "installed uninstall updates installierte deinstallieren", "ms-settings:windowsupdate-history"),
    ("Optional updates", "Optionale Updates", "driver updates treiber", "ms-settings:windowsupdate-optionalupdates"),
    ("Advanced update options", "Erweiterte Updateoptionen", "windows update metered pause", "ms-settings:windowsupdate-options"),
    ("Active hours", "Nutzungszeit", "windows update restart neustart", "ms-settings:windowsupdate-activehours"),
    ("Delivery Optimization", "Übermittlungsoptimierung", "update bandwidth download bandbreite", "ms-settings:delivery-optimization"),
    ("Windows Insider Program", "Windows-Insider-Programm", "beta dev canary preview", "ms-settings:windowsinsider"),
    // ---- classic
    ("Device Manager", "Geräte-Manager", "drivers hardware treiber geräte", "devmgmt.msc"),
    ("Disk Management", "Datenträgerverwaltung", "partition format volume formatieren festplatte", "diskmgmt.msc"),
    ("Services", "Dienste", "background services hintergrunddienste", "services.msc"),
    ("Event Viewer", "Ereignisanzeige", "logs errors crash fehler protokoll absturz", "eventvwr.msc"),
    ("Programs and Features", "Programme und Features", "uninstall classic control panel deinstallieren systemsteuerung", "appwiz.cpl"),
    ("Network connections", "Netzwerkverbindungen", "adapter ip address dns ipv4 ip-adresse netzwerkadapter", "ncpa.cpl"),
    ("Sound control panel", "Sound-Systemsteuerung", "playback recording devices communications wiedergabe aufnahme classic", "mmsys.cpl"),
    ("Mouse properties", "Eigenschaften von Maus", "double click speed pointer precision doppelklick zeigerbeschleunigung mausbeschleunigung enhance", "main.cpl"),
    ("Power Options", "Energieoptionen", "power plan energiesparplan high performance höchstleistung", "powercfg.cpl"),
    ("Windows Defender Firewall", "Windows Defender Firewall", "firewall allow app port zulassen", "firewall.cpl"),
    ("System properties", "Systemeigenschaften", "environment variables path restore point computer name umgebungsvariablen wiederherstellungspunkt", "sysdm.cpl"),
    ("Internet options", "Internetoptionen", "certificates proxy zertifikate", "inetcpl.cpl"),
];

/// Name and picture of Cosmos Settings' pages (its `Page::name` and `Page::icon`).
fn page(id: &str) -> Option<(&'static str, &'static str)> {
    Some(match id {
        "performance" => ("Performance", "\u{EC4A}"), "diet" => ("Process diet", "\u{E945}"), "battery" => ("Power & battery", "\u{E83F}"),
        "background" => ("Startup & background", "\u{E8FC}"), "storage" => ("Storage", "\u{EDA2}"), "display" => ("Display", "\u{E7F4}"),
        "privacy" => ("Privacy", "\u{E72E}"), "security" => ("Windows Security", "\u{EA18}"), "apps" => ("Cosmos Suite", "\u{E8F1}"),
        "device" => (if samsung_pc() { "Galaxy Book" } else { "This PC" }, "\u{E7F8}"), "changes" => ("Change history", "\u{E81C}"),
        "taskbar" => ("Cosmos Taskbar", "\u{ECA5}"), "desktop" => ("Cosmos Desktop", "\u{E80F}"), "network" => ("Network & internet", "\u{E701}"),
        "bluetooth" => ("Bluetooth & devices", "\u{E702}"), "sound" => ("Sound", "\u{E767}"), "personalization" => ("Personalization", "\u{E771}"),
        "winapps" => ("Apps", "\u{E71D}"), "accounts" => ("Accounts", "\u{E77B}"), "time" => ("Time & language", "\u{E823}"),
        "notifications" => ("Notifications", "\u{EA8F}"), "winupdate" => ("Windows Update", "\u{E895}"), "system" => ("System", "\u{E770}"),
        _ => return None,
    })
}

fn samsung_pc() -> bool {
    static IS: OnceLock<bool> = OnceLock::new();
    *IS.get_or_init(|| {
        use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
        let mut b = [0u16; 128];
        let mut n = (b.len() * 2) as u32;
        let ok = unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, windows::core::w!(r"HARDWARE\DESCRIPTION\System\BIOS"), windows::core::w!("SystemManufacturer"), RRF_RT_REG_SZ, None, Some(b.as_mut_ptr() as _), Some(&mut n)) }.is_ok();
        ok && String::from_utf16_lossy(&b[..(n as usize / 2).min(b.len())]).to_lowercase().contains("samsung")
    })
}

fn has_battery() -> bool {
    use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    static HAS: OnceLock<bool> = OnceLock::new();
    *HAS.get_or_init(|| { let mut s = SYSTEM_POWER_STATUS::default(); !(unsafe { GetSystemPowerStatus(&mut s) }.is_ok() && s.BatteryFlag == 128) })
}

/// Rows Cosmos Settings leaves out on this PC (the same rules as its own search).
fn missing(page: &str, card: &str, row: &str, samsung: bool, battery: bool) -> bool {
    (!samsung && matches!((page, card), ("device", "Fn keys") | ("battery", "Protect battery")))
        || (!battery && (matches!((page, card), ("battery", "Battery health" | "Right now" | "Protect battery" | "Energy saver")) || row == "Closing the lid"))
}

struct Item { name: Vec<String>, also: Vec<String>, keys: Vec<String>, whole: String, galaxy: bool, out: Found }

fn words(s: &str) -> Vec<String> {
    let f = fold(s);
    let mut v: Vec<String> = f.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_string).collect();
    // "Wi-Fi" is also found by "wifi", "E-Mail" by "email"
    v.extend(f.split_whitespace().filter(|w| w.contains('-')).map(|w| w.replace('-', "")));
    v
}

fn items() -> &'static [Item] {
    static ALL: OnceLock<Vec<Item>> = OnceLock::new();
    ALL.get_or_init(|| {
        let mut v = Vec::new();
        for en in INDEX {
            // this card only exists while the Buds are connected
            if en.section == "Galaxy Buds" { continue; }
            let Some((name, glyph)) = page(en.page) else { continue };
            if missing(en.page, en.section, en.row, samsung_pc(), has_battery()) { continue; }
            let title = if en.row.is_empty() { en.section } else { en.row };
            let place = if en.row.is_empty() { name.to_string() } else { format!("{name} \u{203a} {}", en.section) };
            v.push(Item { name: words(title), also: words(&place), keys: words(en.keys), whole: fold(title), galaxy: true,
                out: Found { rank: 0, title: title.into(), subtitle: format!("Cosmos Settings \u{b7} {place}"), glyph, id: format!("{GALAXY}{}|{}|{}|{}", en.page, en.sub, en.section, en.row) } });
        }
        for (en, de, keys, uri) in WINDOWS {
            if !has_battery() && uri.contains("batterysaver") { continue; }
            let mut name = words(en);
            name.extend(words(de));
            let kind = if uri.starts_with("ms-settings:") { "Windows Settings" } else { "Control panel" };
            v.push(Item { name, also: Vec::new(), keys: words(keys), whole: fold(en), galaxy: false,
                out: Found { rank: 0, title: en.to_string(), subtitle: if en == de { kind.into() } else { format!("{kind} \u{b7} {de}") }, glyph: GEAR, id: uri.to_string() } });
        }
        v
    })
}

/// Words that say nothing when there are others ("wlan einstellungen", "change the volume").
const FILLER: [&str; 20] = ["settings", "setting", "einstellungen", "einstellung", "options", "optionen", "change", "andern", "the", "my", "der", "die", "das", "und", "and", "to", "for", "in", "mein", "meine"];

/// A typed word, "ae"/"oe"/"ue" also as the umlaut, and the English words of German ones.
fn alternatives(w: &str) -> Vec<(String, bool)> {
    let mut v = vec![(w.to_string(), true)];
    let short = w.replace("ae", "a").replace("oe", "o").replace("ue", "u");
    if short != w { v.push((short, true)); }
    if w.chars().count() >= 3 {
        let direct: Vec<String> = v.iter().map(|x| x.0.clone()).collect();
        for (de, en) in SYNONYMS { if direct.iter().any(|d| de.starts_with(d.as_str())) { v.extend(en.split_whitespace().filter(|e| e.len() >= 3).map(|e| (e.to_string(), false))); } }
    }
    v
}

/// Settings for what was typed, best first: at most `n` of Cosmos Settings' rows (none when it isn't
/// installed) and `n` of Windows' pages. Every word has to fit the beginning of a word of the setting.
pub fn find(q: &str, galaxy: bool, n: usize) -> Vec<Found> {
    let mut typed = fold(q).split(|c: char| !(c.is_alphanumeric() || c == '-')).map(|w| w.replace('-', "")).filter(|w| !w.is_empty()).collect::<Vec<_>>();
    if typed.iter().any(|w| !FILLER.contains(&w.as_str())) { typed.retain(|w| !FILLER.contains(&w.as_str())); }
    if typed.is_empty() { return Vec::new(); }
    let whole = typed.join(" ");
    let alts: Vec<Vec<(String, bool)>> = typed.iter().map(|w| alternatives(w)).collect();
    let mut hits: Vec<(u32, bool, Found)> = Vec::new();
    for it in items().iter().filter(|i| galaxy || !i.galaxy) {
        let mut sum = 0;
        let mut fits = true;
        for a in &alts {
            let has = |l: &[String], w: &str| l.iter().any(|x| x.starts_with(w));
            // 0 its name, 1 its name through a German word, 2 the page or card, 3 a search word
            let best = a.iter().filter_map(|(w, own)| {
                if has(&it.name, w) { Some(if *own { 0 } else { 1 }) }
                else if w.chars().count() < 2 { None }
                else if has(&it.also, w) { Some(2) }
                // (two letters, like "hz", have to be the whole word)
                else if it.keys.iter().any(|x| if w.chars().count() < 3 { x == w } else { x.starts_with(w.as_str()) }) { Some(3) } else { None }
            }).min();
            match best { Some(b) => sum += b, None => { fits = false; break; } }
        }
        if !fits { continue; }
        let worst = (sum as f32 / alts.len() as f32).ceil() as u32;
        // the same scale as apps (1, 3, 5, 7) and actions (2, 4, 6)
        let rank = if it.whole == whole { 1 } else if worst == 0 { if it.whole.starts_with(&whole) { 3 } else { 4 } } else { 4 + worst };
        hits.push((rank * 100 + it.name.len().min(90) as u32, it.galaxy, Found { rank, ..it.out.clone() }));
    }
    hits.sort_by_key(|h| (h.0, !h.1));
    let (mut g, mut w) = (0, 0);
    hits.into_iter().filter(|h| { let c = if h.1 { &mut g } else { &mut w }; *c += 1; *c <= n }).map(|h| h.2).collect()
}

/// Is this id one of ours (and not a file or an app)?
pub fn is(id: &str) -> bool { id.starts_with(GALAXY) || id.starts_with("ms-settings:") || WINDOWS.iter().any(|w| w.3 == id) }

/// Its picture, for the list of what was opened lately.
pub fn glyph(id: &str) -> &'static str { id.strip_prefix(GALAXY).and_then(|r| page(r.split('|').next()?)).map_or(GEAR, |p| p.1) }

/// The command line for a row of Cosmos Settings (older versions only look at --page).
fn args(id: &str) -> Option<String> {
    let mut p = id.strip_prefix(GALAXY)?.splitn(4, '|');
    let (page_id, sub, card, row) = (p.next()?, p.next()?, p.next()?, p.next()?);
    page(page_id)?;
    let mut a = format!("--page {page_id}");
    for (k, v) in [("sub", sub), ("card", card), ("row", row)] { if !v.is_empty() { a.push_str(&format!(" --{k} \"{}\"", v.replace('"', ""))); } }
    Some(a)
}

pub fn open(id: &str) {
    match args(id) {
        Some(a) => match crate::config::sibling_exe("GalaxySettings") { Some(e) => crate::shell::run(&e.to_string_lossy(), &a), None => crate::shell::open_path("ms-settings:") },
        None if is(id) && !id.starts_with(GALAXY) => crate::shell::open_path(id),
        None => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn titles(q: &str) -> Vec<String> { find(q, true, 4).into_iter().map(|f| f.title).collect() }
    fn win(q: &str) -> Vec<String> { find(q, false, 8).into_iter().map(|f| f.id).collect() }

    #[test]
    fn german_and_english_words_find_settings() {
        for (q, id) in [("bildschirm", "ms-settings:display"), ("Auflösung", "ms-settings:display"), ("aufloesung", "ms-settings:display"), ("wlan", "ms-settings:network-wifi"), ("wifi", "ms-settings:network-wifi"),
            ("wi-fi", "ms-settings:network-wifi"), ("wlan passwort", "ms-settings:network-wifisettings"), ("drucker", "ms-settings:printers"), ("autostart", "ms-settings:startupapps"), ("umgebungsvariablen", "sysdm.cpl"),
            ("Maus", "ms-settings:mousetouchpad"), ("maus einstellungen", "ms-settings:mousetouchpad"), ("mouse settings", "ms-settings:mousetouchpad"), ("deinstallieren", "ms-settings:appsfeatures"), ("dark mode", "ms-settings:personalization-colors"),
            ("dunkelmodus", "ms-settings:personalization-colors"), ("hz", "ms-settings:display-advanced"), ("bildwiederholrate", "ms-settings:display-advanced"), ("fingerabdruck", "ms-settings:signinoptions"), ("treiber", "devmgmt.msc"),
            ("standardbrowser", "ms-settings:defaultapps"), ("vpn", "ms-settings:network-vpn"), ("zeitzone", "ms-settings:dateandtime"), ("spielemodus", "ms-settings:gaming-gamemode"), ("email", "ms-settings:emailandaccounts")] {
            let r = win(q);
            assert!(r.iter().take(3).any(|x| x == id), "{q}: {r:?}");
        }
    }

    #[test]
    fn galaxy_settings_rows_are_found() {
        assert_eq!(titles("night light")[0], "Night light");
        assert!(titles("Helligkeit").contains(&"Brightness".to_string()));
        assert!(titles("Taskleiste position").contains(&"Position".to_string()));
        assert!(titles("spotify").iter().any(|t| t.starts_with("Spotify")));
        assert!(titles("whatsapp zoom").contains(&"Chat zoom".to_string()));
        assert!(find("night light", false, 4).iter().all(|f| !f.id.starts_with(GALAXY)));
    }

    #[test]
    fn unrelated_words_find_nothing() {
        for q in ["", "  ", "xyzzy", "brightness xyzzy", "einstellungen xyzzy"] { assert!(titles(q).is_empty(), "{q}"); }
        // "ton" (German: sound) is not the end of "button"
        assert!(!titles("ton").iter().any(|t| t.contains("button")), "{:?}", titles("ton"));
        // one letter: only names, and never more than asked for
        assert!(find("s", true, 4).len() <= 8);
    }

    #[test]
    fn ids_open_the_right_row() {
        let f = find("night light", true, 4).into_iter().find(|f| f.id.starts_with(GALAXY)).unwrap();
        assert_eq!(args(&f.id).unwrap(), "--page display --card \"Brightness\" --row \"Night light\"");
        assert!(is(&f.id) && is("devmgmt.msc") && is("ms-settings:sound") && !is(r"C:\a.pdf") && !is("devmgmt"));
        assert_eq!(args("galaxy-settings:nope|||"), None);
        assert_eq!(args("ms-settings:sound"), None);
    }

    #[test]
    fn every_page_of_the_index_is_known() {
        for e in INDEX { assert!(page(e.page).is_some(), "{}", e.page); assert!(!e.section.contains('|') && !e.row.contains(['|', '"'])); }
        let mut ids: Vec<_> = WINDOWS.iter().map(|w| w.3).collect();
        ids.sort(); let n = ids.len(); ids.dedup();
        assert_eq!(n, ids.len());
    }

    #[test]
    fn nothing_for_missing_hardware() {
        assert!(missing("battery", "Energy saver", "Always on battery", true, false) && !missing("battery", "Power mode", "", true, false));
        assert!(missing("device", "Fn keys", "", false, true) && !missing("device", "Fn keys", "", true, true));
    }
}
