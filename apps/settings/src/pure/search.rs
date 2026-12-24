//! One search over every setting, Cosmos and Windows alike. Each entry names the page (its
//! `--page` id), an optional sub-page, the card and the row, so a result opens the page and
//! highlights exactly that row. German and English words both work through `SYNONYMS`.

pub struct Entry {
    /// `--page` id of the page.
    pub page: &'static str,
    /// Sub-page id ("" = the page itself).
    pub sub: &'static str,
    /// Card title (highlighted when `row` is empty).
    pub section: &'static str,
    /// Row title, exactly as drawn ("" = the whole card).
    pub row: &'static str,
    /// Extra words people search for.
    pub keys: &'static str,
}

const fn e(page: &'static str, sub: &'static str, section: &'static str, row: &'static str, keys: &'static str) -> Entry {
    Entry { page, sub, section, row, keys }
}

/// German (and colloquial) word → English words used in the index. Keys are normalised (lower
/// case, ä→a, ö→o, ü→u, ß→ss). A query word matches a key when it is the start of it (3+ letters).
pub const SYNONYMS: &[(&str, &str)] = &[
    ("helligkeit", "brightness"), ("hell", "light brightness"), ("dunkel", "dark"), ("bildschirm", "screen display"), ("anzeige", "display"),
    ("monitor", "display screen"), ("auflosung", "resolution"), ("bildwiederholrate", "refresh hz"), ("skalierung", "scale"),
    ("nachtlicht", "night light"), ("ausrichtung", "orientation"), ("hochformat", "portrait orientation"), ("querformat", "landscape orientation"),
    ("drehen", "rotation orientation"), ("lautstarke", "volume"), ("ton", "sound audio"), ("klang", "sound"), ("audio", "sound"),
    ("lautsprecher", "speaker output"), ("kopfhorer", "headphones output"), ("mikrofon", "microphone input"), ("stumm", "mute"),
    ("lautstarkemixer", "mixer"), ("systemklange", "sounds scheme"), ("akku", "battery"), ("batterie", "battery"),
    ("energie", "power energy"), ("strom", "power"), ("energiesparmodus", "battery saver energy saver"), ("stromsparen", "battery saver energy"),
    ("ruhezustand", "sleep hibernate"), ("energiesparen", "sleep saver"), ("deckel", "lid"), ("netzschalter", "power button"),
    ("einschaltknopf", "power button"), ("leistung", "performance power mode"), ("hintergrund", "wallpaper background"), ("hintergrundbild", "wallpaper"),
    ("farbe", "colour color accent"), ("akzentfarbe", "accent colour"), ("transparenz", "transparency"), ("sperrbildschirm", "lock screen"),
    ("schriftart", "fonts"), ("design", "theme dark light"), ("taskleiste", "taskbar"), ("leiste", "taskbar bar"), ("suche", "search"),
    ("suchen", "search"), ("verlauf", "history"), ("angeheftet", "pinned pins"), ("anheften", "pin pins"), ("ausblenden", "hide autohide"),
    ("grosse", "size"), ("links", "left"), ("mitte", "centre center"), ("zentriert", "centre center"), ("unscharfe", "blur frosted"),
    ("glas", "glass frosted blur"), ("benachrichtigung", "notifications"), ("mitteilung", "notifications"), ("kontrollzentrum", "control center tiles"),
    ("schnelleinstellungen", "control center quick settings tiles"), ("kacheln", "tiles"), ("schaltflache", "button"), ("symbol", "icons"),
    ("raster", "grid"), ("wetter", "weather"), ("standort", "location"), ("ortung", "location"), ("kamera", "camera webcam"),
    ("datenschutz", "privacy"), ("sicherheit", "security"), ("virenschutz", "defender antivirus"), ("wlan", "wifi wi-fi"),
    ("netzwerk", "network"), ("internet", "network wifi"), ("flugmodus", "airplane"), ("flugzeugmodus", "airplane"), ("maus", "mouse"),
    ("tastatur", "keyboard typing"), ("stift", "pen"), ("beruhrung", "touch"), ("autostart", "startup"), ("deinstallieren", "uninstall"),
    ("entfernen", "remove uninstall"), ("standard", "default"), ("konto", "account"), ("anmeldung", "sign-in"), ("zeit", "time"),
    ("uhr", "clock time"), ("uhrzeit", "time clock"), ("datum", "date"), ("zeitzone", "time zone"), ("sprache", "language"),
    ("nicht storen", "disturb"), ("storen", "disturb"), ("fokus", "focus"), ("aktualisierung", "update"), ("nutzungszeit", "active hours"),
    ("speicher", "storage memory"), ("festplatte", "disk storage"), ("zwischenablage", "clipboard"), ("umbenennen", "rename"),
    ("geratename", "device name"), ("schnell", "fast performance"), ("reinigen", "cleanup clean"), ("aufraumen", "cleanup clean"),
    ("ruckgangig", "undo"), ("anderungen", "changes history"), ("geschwindigkeit", "speed"), ("prozessor", "processor cpu"),
    ("kerne", "cores"), ("startmenu", "start"), ("fenster", "window"), ("telefon", "phone"), ("handy", "phone"), ("spotify", "spotify now bar"),
    ("musik", "media now bar"), ("hotspot", "hotspot tethering"), ("drucker", "printer"), ("gerate", "devices"), ("koppeln", "pair add device"),
];

/// Lower case with ä→a, ö→o, ü→u, ß→ss, so "Lautstärke" and "lautstarke" are the same word.
pub fn normalize(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            'ä' | 'Ä' => out.push('a'), 'ö' | 'Ö' => out.push('o'), 'ü' | 'Ü' => out.push('u'), 'ß' => out.push_str("ss"),
            c => out.extend(c.to_lowercase()),
        }
    }
    out
}

/// The word itself plus the English words of every synonym it starts (3+ letters) or equals.
pub fn alternatives(word: &str) -> Vec<String> {
    let mut v = vec![word.to_string()];
    for (de, en) in SYNONYMS {
        if *de == word || (word.chars().count() >= 3 && de.starts_with(word)) {
            // tiny words ("do", "on") would match inside almost anything
            v.extend(en.split_whitespace().filter(|w| w.len() >= 3).map(str::to_string));
        }
    }
    v
}

/// Matching entries, best first: every query word (or one of its synonyms) must occur in the
/// page name, card, row or keywords; words in the row title count most, and a word that also
/// names the page lifts that page's entries. `page_name` turns a page
/// id into the name shown in the sidebar (so "Sound" finds the whole Sound page).
pub fn search<'a>(index: &'a [Entry], q: &str, page_name: impl Fn(&str) -> &'static str) -> Vec<&'a Entry> {
    let words: Vec<Vec<String>> = normalize(q).split_whitespace().map(alternatives).collect();
    if words.is_empty() { return vec![]; }
    let mut hits: Vec<(u32, usize, &Entry)> = vec![];
    for (i, en) in index.iter().enumerate() {
        // a whole-card entry's title is its card title
        let row = normalize(if en.row.is_empty() { en.section } else { en.row });
        let (sec, page, keys) = (normalize(en.section), normalize(page_name(en.page)), normalize(en.keys));
        let mut score = 0;
        let mut all = true;
        for alts in &words {
            let s = alts.iter().map(|a| {
                let a = a.as_str();
                let base = if row.contains(a) { 3 } else if sec.contains(a) || page.contains(a) { 2 } else if keys.contains(a) { 1 } else { 0 };
                // the word also names the page ("battery" on Power & battery): that page first
                if base > 0 && page.contains(a) { base + 1 } else { base }
            }).max().unwrap_or(0);
            if s == 0 { all = false; break; }
            score += s;
        }
        if all { hits.push((score, i, en)); }
    }
    hits.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    hits.into_iter().map(|h| h.2).take(40).collect()
}

/// The value after `name` on the command line.
pub fn arg<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).map(String::as_str)
}

/// `--page <id> [--sub <sub>] --card "<section>" [--row "<row>"]` with the texts of `INDEX`, as the
/// Start menu's search of Cosmos Taskbar starts us. None when that names no setting of this version.
pub fn target(args: &[String]) -> Option<&'static Entry> {
    let (page, card) = (arg(args, "--page")?, arg(args, "--card")?);
    let (sub, row) = (arg(args, "--sub").unwrap_or(""), arg(args, "--row").unwrap_or(""));
    INDEX.iter().find(|e| (e.page, e.sub, e.section, e.row) == (page, sub, card, row))
}

/// Every setting. Keep `row` identical to the row title drawn on the page (that's how the
/// highlight finds it).
pub const INDEX: &[Entry] = &[
    // ---- Display
    e("display", "", "Brightness", "Brightness", "brightness screen dim bright"),
    e("display", "", "Brightness", "Adaptive brightness", "auto brightness light sensor adaptive"),
    e("display", "", "Brightness", "Night light", "night light blue light warm"),
    e("display", "", "Screen", "Resolution", "resolution pixels 1920 1080"),
    e("display", "", "Screen", "Refresh rate", "refresh rate hz frequency"),
    e("display", "", "Screen", "Orientation", "orientation portrait landscape rotate flipped"),
    e("display", "", "Screen", "Scale", "scale dpi zoom 125 text size"),
    e("display", "", "Screen", "HDR", "hdr colour color advanced"),
    e("display", "", "Multiple displays", "", "multiple displays second monitor extend duplicate tablet galaxy display"),
    e("display", "", "Touch and pen", "Touch keyboard", "touch keyboard typing osk"),
    e("display", "", "Touch and pen", "Pen & Windows Ink", "pen ink stylus s pen"),
    e("display", "", "Touch and pen", "Touch gestures", "touch gestures swipe fingers"),
    // ---- Sound
    e("sound", "", "Output", "", "output speakers headphones device default"),
    e("sound", "", "Output", "Volume", "volume loud master output"),
    e("sound", "", "Output", "Mute", "mute silent sound off"),
    e("sound", "", "Input", "", "input microphone mic device recording"),
    e("sound", "", "Input", "Microphone volume", "microphone mic volume level input"),
    e("sound", "", "Volume mixer", "", "mixer app volume per app spotify edge"),
    e("sound", "", "More sound settings", "Sound scheme", "system sounds scheme beep"),
    e("sound", "", "More sound settings", "Default device", "default output input device change switch"),
    // ---- Sound: Galaxy Buds3 Pro, only there while they are connected (ui/search.rs leaves them out otherwise)
    e("sound", "", "Galaxy Buds", "Battery", "galaxy buds earbuds battery left right case charge"),
    e("sound", "", "Galaxy Buds", "Noise control", "galaxy buds noise cancelling canceling anc ambient adaptive transparency gerauschunterdruckung umgebungsgerausche"),
    e("sound", "", "Galaxy Buds", "Noise cancelling level", "galaxy buds anc strength intensity"),
    e("sound", "", "Galaxy Buds", "Ambient sound volume", "galaxy buds ambient loud transparency umgebungsgerausche"),
    e("sound", "", "Galaxy Buds", "Equalizer", "galaxy buds equalizer eq bass treble"),
    e("sound", "", "Galaxy Buds", "Voice detect", "galaxy buds conversation speak voice sprache erkennen"),
    e("sound", "", "Galaxy Buds", "Siren detect", "galaxy buds siren emergency sirene"),
    e("sound", "", "Galaxy Buds", "Noise control with one earbud", "galaxy buds one single earbud"),
    e("sound", "", "Galaxy Buds", "Pause when an earbud is taken out", "galaxy buds pause media remove ear"),
    e("sound", "", "Galaxy Buds", "Find my Buds", "galaxy buds find lost ring beep suchen verloren"),
    // ---- Personalization
    e("personalization", "", "Colours", "Dark mode", "dark mode theme light black"),
    e("personalization", "", "Colours", "Apps use dark mode", "app mode dark light"),
    e("personalization", "", "Colours", "Accent colour", "accent colour color highlight"),
    e("personalization", "", "Colours", "Accent colour from wallpaper", "automatic accent wallpaper colour"),
    e("personalization", "", "Colours", "Accent colour on Start and taskbar", "accent start taskbar colour prevalence"),
    e("personalization", "", "Colours", "Accent colour on title bars", "accent title bar window borders"),
    e("personalization", "", "Colours", "Transparency effects", "transparency mica acrylic glass"),
    e("personalization", "", "Wallpaper", "", "wallpaper background picture photo desktop image"),
    e("personalization", "", "Wallpaper", "Fit", "fill fit stretch tile centre span wallpaper position"),
    e("personalization", "", "More", "Lock screen", "lock screen spotlight"),
    e("personalization", "", "More", "Themes", "themes"),
    e("personalization", "", "More", "Fonts", "fonts typeface"),
    e("personalization", "", "More", "Start", "start menu recommended"),
    // ---- Power & battery
    e("battery", "", "Power mode", "", "power mode best performance efficiency balanced overlay slider speed"),
    e("battery", "", "Battery health", "", "battery health capacity design wear cycles"),
    e("battery", "", "Right now", "", "drain watts time remaining charge"),
    e("battery", "", "Protect battery", "", "80 85 percent battery life extender protect samsung settings charging limit"),
    e("battery", "", "Energy saver", "Energy saver turns on at", "battery saver threshold energy saver percent"),
    e("battery", "", "Energy saver", "Always on battery", "energy saver always turn on now battery saver"),
    e("battery", "", "Energy saver", "Battery usage per app", "battery usage apps drain"),
    e("battery", "", "Screen and sleep", "Turn off the screen after", "screen off timeout display monitor"),
    e("battery", "", "Screen and sleep", "Sleep after", "sleep standby timeout"),
    e("battery", "", "Screen and sleep", "Hibernate after", "hibernate"),
    e("battery", "", "Lid and power button", "Closing the lid", "lid close"),
    e("battery", "", "Lid and power button", "Pressing the power button", "power button press"),
    // ---- Privacy
    e("privacy", "", "Location", "Let apps access your location", "location gps apps store"),
    e("privacy", "", "Location", "Let desktop apps access your location", "location desktop apps wifi strength taskbar weather"),
    e("privacy", "", "Location", "Location services", "location services machine"),
    e("privacy", "", "Camera and microphone", "Let apps use your camera", "camera webcam apps"),
    e("privacy", "", "Camera and microphone", "Let desktop apps use your camera", "camera webcam desktop apps"),
    e("privacy", "", "Camera and microphone", "Let apps use your microphone", "microphone mic apps"),
    e("privacy", "", "Camera and microphone", "Let desktop apps use your microphone", "microphone mic desktop apps"),
    e("privacy", "", "Windows privacy", "", "advertising id ads tracking tailored language inking typing feedback suggestions"),
    e("privacy", "", "Diagnostic data", "", "telemetry diagnostic data"),
    // ---- Network & internet
    e("network", "", "Wi-Fi and radios", "Wi-Fi", "wifi wi-fi wlan wireless"),
    e("network", "", "Wi-Fi and radios", "Airplane mode", "airplane flight mode"),
    e("network", "", "Connection", "Connected to", "connection network metered ethernet status"),
    e("network", "", "Connection", "Mobile hotspot", "hotspot tethering share connection"),
    e("network", "", "Connection", "Proxy", "proxy server script pac"),
    e("network", "", "Known networks", "", "known networks forget saved wifi profiles password"),
    e("network", "", "More", "Data usage", "data usage limit mobile data"),
    // ---- Bluetooth & devices
    e("bluetooth", "", "Bluetooth", "Bluetooth", "bluetooth radio on off"),
    e("bluetooth", "", "Bluetooth", "Add a device", "pair add device headphones earbuds buds"),
    e("bluetooth", "", "Paired devices", "", "paired devices remove unpair headphones buds mouse keyboard"),
    e("bluetooth", "", "Mouse", "Pointer speed", "mouse pointer speed cursor sensitivity"),
    e("bluetooth", "", "Mouse", "Cosmos pointers", "mouse pointer cursor look style theme scheme arrow mauszeiger zeiger cursor"),
    e("bluetooth", "", "Mouse", "Primary mouse button", "left right handed swap buttons"),
    e("bluetooth", "", "Mouse", "Lines to scroll at a time", "scroll wheel lines"),
    e("bluetooth", "", "Mouse", "Touchpad", "touchpad gestures tap"),
    e("bluetooth", "", "Keyboard", "Repeat delay", "keyboard repeat delay"),
    e("bluetooth", "", "Keyboard", "Repeat rate", "keyboard repeat rate speed"),
    // ---- Apps
    e("winapps", "", "Installed apps", "", "installed apps programs uninstall remove size"),
    e("winapps", "", "More", "Startup apps", "startup autostart"),
    e("winapps", "", "More", "Default apps", "default apps browser pdf"),
    e("winapps", "", "More", "Optional features", "optional features"),
    // ---- Accounts
    e("accounts", "", "Your account", "", "account name user microsoft account picture"),
    e("accounts", "", "Sign-in options", "Sign-in options", "sign in pin password hello fingerprint face"),
    e("accounts", "", "More", "Windows backup", "backup onedrive"),
    // ---- Time & language
    e("time", "", "Date and time", "Time zone", "time zone berlin utc"),
    e("time", "", "Date and time", "Set time zone automatically", "automatic time zone"),
    e("time", "", "Date and time", "Set time automatically", "automatic time sync ntp clock"),
    e("time", "", "Formats", "24-hour clock", "24 hour 12 hour am pm clock time format"),
    e("time", "", "Formats", "Short date", "date format"),
    e("time", "", "Formats", "First day of the week", "week monday sunday calendar"),
    e("time", "", "Language and keyboards", "Languages", "language display language german english"),
    e("time", "", "Language and keyboards", "Keyboards", "keyboard layout qwertz input"),
    // ---- Notifications
    e("notifications", "", "Notifications", "Notifications", "notifications banners toasts all"),
    e("notifications", "", "Notifications", "Do not disturb", "do not disturb dnd quiet hours silent"),
    e("notifications", "", "Notifications", "Focus", "focus session"),
    e("notifications", "", "Apps", "", "app notifications per app banners"),
    e("notifications", "", "Cosmos notification panel", "Cosmos notifications", "galaxy notification panel phone"),
    e("notifications", "", "Cosmos notification panel", "Replace Windows' notifications", "windows notification center banners toasts hide"),
    // ---- Windows Update
    e("winupdate", "", "Windows Update", "", "windows update updates restart status"),
    e("winupdate", "", "Active hours", "", "active hours restart time"),
    e("winupdate", "", "Active hours", "Adjust automatically", "active hours automatic smart"),
    // ---- System
    e("system", "", "Storage", "", "storage disk space drive free"),
    e("system", "", "Storage", "Storage Sense", "storage sense automatic cleanup"),
    e("system", "", "Clipboard", "Clipboard history", "clipboard history win+v copy paste"),
    e("system", "", "About", "Device name", "device name pc name computer"),
    e("system", "", "About", "Serial number", "serial number"),
    e("system", "", "About", "Rename this PC", "rename pc computer name"),
    // ---- Cosmos Taskbar
    e("taskbar", "", "Taskbar", "Position", "align alignment left centre center icons"),
    e("taskbar", "", "Taskbar", "Size", "height large medium small big"),
    e("taskbar", "", "Taskbar", "Style", "floating docked edge to edge shape"),
    e("taskbar", "", "Taskbar", "Hide when not in use", "autohide auto hide"),
    e("taskbar", "", "Taskbar", "Cosmos Taskbar running", "start stop quit taskbar on off"),
    e("taskbar", "", "Taskbar", "Start with Windows", "autostart sign in login startup"),
    e("taskbar", "", "Windows taskbar", "Hide the Windows taskbar", "explorer stock original windows taskbar hidden"),
    e("taskbar", "", "Windows taskbar", "Windows taskbar missing?", "restore windows taskbar back"),
    e("taskbar", "", "Search", "Search box", "search field type bar"),
    e("taskbar", "", "Search", "Search button opens", "launcher windows search galaxy"),
    e("taskbar", "", "Search", "Left Alt+Space opens search", "alt space hotkey shortcut powertoys run"),
    e("taskbar", "", "Search", "Search history", "recent history remember"),
    e("taskbar", "", "Search", "Clear search history", "delete history recent clear"),
    e("taskbar", "", "Buttons", "Cosmos Select button", "select ai screen search button"),
    e("taskbar", "", "Buttons", "Touch keyboard button", "keyboard on-screen osk button"),
    e("taskbar", "", "Buttons", "Right Ctrl opens Cosmos Select", "right control ctrl select hotkey"),
    e("taskbar", "", "Buttons", "^ button", "tray overflow hidden icons quick settings chevron"),
    e("taskbar", "", "Buttons", "Battery", "battery icon pill number style taskbar"),
    e("taskbar", "", "Buttons", "Percentage in the battery icon", "battery percentage percent number"),
    e("taskbar", "", "Buttons", "Phone battery in the taskbar", "phone battery galaxy link"),
    e("taskbar", "", "Now Bar", "Now Bar position", "now bar media live activities left status"),
    e("taskbar", "", "Now Bar", "Spotify Client ID", "spotify heart liked songs client id developer"),
    e("taskbar", "", "Now Bar", "Spotify", "spotify connect disconnect"),
    e("taskbar", "", "Control Center", "One panel for both", "combine panels control center notifications"),
    e("taskbar", "", "Control Center", "Ctrl+Alt+A opens it", "hotkey shortcut control center"),
    e("taskbar", "", "Control Center", "Show all toggles", "expanded collapsed tiles rows"),
    e("taskbar", "tiles", "Control Center tiles", "", "tiles toggles order reorder hide show quick settings"),
    e("taskbar", "", "Notifications", "Cosmos notifications", "notification panel clock calendar win+n"),
    e("taskbar", "", "Notifications", "Replace Windows' notifications", "windows notification center banners toasts policy hide"),
    e("taskbar", "", "Notifications", "Calendar starts collapsed", "calendar collapsed agenda"),
    e("taskbar", "", "Built into the taskbar", "Cosmos Select", "host built in run separately select"),
    e("taskbar", "", "Built into the taskbar", "Quick Share", "host built in run separately share galaxy share"),
    e("taskbar", "", "Built into the taskbar", "Cosmos Record", "host built in run separately record screen recorder"),
    e("taskbar", "", "Built into the taskbar", "Safe mode", "safe mode troubleshoot misbehaving"),
    e("taskbar", "", "Look", "Blur behind panels", "frosted glass blur acrylic transparency"),
    e("taskbar", "glass", "Glass (advanced)", "Bar blur method", "glass bar accent backdrop auto advanced"),
    e("taskbar", "glass", "Glass (advanced)", "Panel blur method", "glass popup accent blurbehind hostbackdrop auto advanced"),
    e("taskbar", "glass", "Glass (advanced)", "Glass tint", "tint darkness opacity glass advanced"),
    e("taskbar", "pins", "Pinned apps", "", "pins pinned apps unpin reorder order"),
    e("taskbar", "pins", "Pinned apps", "Import Windows taskbar pins", "import windows pins shortcuts"),
    // ---- Cosmos Desktop
    e("desktop", "", "Cosmos Desktop", "Cosmos Desktop running", "desktop widgets on off start"),
    e("desktop", "", "Cosmos Desktop", "Start with Windows", "autostart desktop sign in"),
    e("desktop", "", "Cosmos Desktop", "Edit widgets on the desktop", "edit mode widgets add move resize"),
    e("desktop", "", "Cosmos Desktop", "Restore Windows desktop", "restore explorer icons quit"),
    e("desktop", "", "Widgets", "", "widgets clock weather and clock wetter uhr battery phone notes photo frame calendar mail recent search add remove"),
    e("desktop", "", "Desktop icons", "Replace desktop icons", "icons grid explorer own icons"),
    e("desktop", "", "Desktop icons", "Auto arrange", "arrange icons auto"),
    e("desktop", "", "Desktop icons", "Sort by", "sort name type date size"),
    e("desktop", "", "Desktop icons", "Icon size", "icon size small medium large"),
    e("desktop", "", "Desktop icons", "Edit button", "pencil edit button"),
    e("desktop", "", "Grid", "Grid density", "grid snapping density comfortable compact cells"),
    e("desktop", "", "Grid", "Show grid while editing", "grid outlines cells snap"),
    e("desktop", "", "Weather", "Units", "celsius fahrenheit units temperature"),
    e("desktop", "", "Weather", "Use Windows location", "location weather city gps"),
    e("desktop", "", "Desktop wallpaper", "Wallpaper", "wallpaper gradient video live one ui"),
    e("desktop", "", "Desktop wallpaper", "Pause on battery", "video wallpaper battery pause"),
    // ---- Cosmos Suite
    e("apps", "", "Apps", "", "galaxy suite apps default apps open version studio video editor gallery photo motion files chat claude ai messenger whatsapp select share mail record play tasks write grammar spelling checker rechtschreibung grammatik"),
    e("apps", "", "Apps", "Remember window size and position", "remember window size position maximized reopen"),
    e("apps", "", "App settings", "", "app settings open galaxy studio video settings record select desktop"),
    e("apps", "", "Cosmos Update", "Check for updates in the background", "updates background tray daily check"),
    e("apps", "", "Cosmos Update", "Open Cosmos Update", "updates check now winget install all"),
    e("apps", "", "Cosmos Messenger", "Keep running when closed", "messenger whatsapp tray close background"),
    e("apps", "", "Cosmos Messenger", "Message notifications", "messenger whatsapp notifications messages toast"),
    e("apps", "", "Cosmos Messenger", "Chat zoom", "messenger whatsapp zoom text size bigger"),
    e("apps", "", "Cosmos Index", "Search engine", "index ai backend npu dsp gpu cpu directml qnn snpe"),
    e("apps", "", "Cosmos Index", "Index all drives now", "index all drives whole pc every disk photos documents pause resume progress ai models download alle laufwerke indizieren indexieren festplatten fotos dokumente"),
    e("apps", "", "Cosmos Index", "Index the folders above now", "reindex re-index index now photos pdf"),
    e("apps", "", "Cosmos Index", "Folders", "index folders documents pdf"),
    e("apps", "", "Cosmos Index", "Text in photos", "ocr text recognition"),
    e("apps", "", "Cosmos Suite look", "", "theme mica acrylic palette colour color look appearance black blue material"),
    e("apps", "", "Updates", "", "update updates new version server ssh check now roll back rollback channel beta stable"),
    // ---- Tune-up (existing pages)
    e("performance", "", "Live", "", "cpu core load usage ram memory gpu graphics battery watts drain dashboard big little fast efficiency frequency"),
    e("performance", "", "Process diet", "", "processes services trim running background"),
    e("performance", "", "Processor tuning", "", "processor cpu cores big little prefer performance cool quiet boost parking min max state scheduling heterogeneous epp bigcores"),
    e("performance", "", "Visual effects", "", "animations snappy transparency shadows menu delay fade smooth scrolling"),
    e("diet", "", "Make it faster", "", "faster speed processes trim diet light one tap optimise optimize"),
    e("diet", "", "Right now", "", "process count ram explorer measure before after boot time idle cpu"),
    e("diet", "", "Presets", "", "light strong max explorer lite widgets copilot recall game bar xbox tips spotlight edge startup boost services telemetry diagtrack sysmain search indexer appx bloat clipchamp news weather scheduled tasks restore point taskbar recent files folder type"),
    e("diet", "", "Running now", "", "inventory processes essential optional bloat what is"),
    e("background", "", "Startup apps", "", "startup autostart boot run login sign in"),
    e("background", "", "Background apps", "", "background permission store apps run in background"),
    e("background", "", "Heaviest processes", "", "task manager end task kill memory cpu process"),
    e("storage", "", "Drives", "", "disk drive space free microsd sd card"),
    e("storage", "", "Biggest folders", "", "folders size scan wiztree large"),
    e("storage", "", "Cleanup", "", "clean temp thumbnail cache recycle bin delivery optimization junk free space"),
    e("security", "", "Microsoft Defender", "", "defender antivirus virus scan quick full signatures threats real-time security"),
    e("security", "", "Make scans cheaper", "", "defender cpu priority idle scan schedule 3am catch-up"),
    e("security", "", "Exclusions for Cosmos caches", "", "defender exclusions exclude cache"),
    e("device", "", "About this PC", "", "about device model galaxy book s book4 edge snapdragon x elite plus oryon 8cx ram windows build uptime version serial"),
    e("device", "", "Fn keys", "", "fn function keys hotkeys brightness volume mute touchpad keyboard backlight fn lock samsung"),
    e("changes", "", "Undo", "Undo last change", "undo restore defaults revert reset last"),
    e("changes", "", "Change history", "", "history changes log undo"),
];

#[cfg(test)]
mod tests {
    use super::*;

    fn name(p: &str) -> &'static str {
        match p { "sound" => "Sound", "display" => "Display", "battery" => "Power & battery", "taskbar" => "Cosmos Taskbar",
            "personalization" => "Personalization", "privacy" => "Privacy", "time" => "Time & language", "system" => "System", _ => "Other" }
    }
    fn first(q: &str) -> Option<(&'static str, &'static str, &'static str)> {
        search(INDEX, q, name).first().map(|e| (e.page, e.section, e.row))
    }

    #[test]
    fn german_words_find_english_settings() {
        assert_eq!(first("Helligkeit"), Some(("display", "Brightness", "Brightness")));
        assert_eq!(first("Lautstärke").map(|r| r.0), Some("sound"));
        assert_eq!(first("lautstarke").map(|r| r.0), Some("sound"));
        assert_eq!(first("Akku").map(|r| r.0), Some("battery"));
        assert_eq!(first("Hintergrund").map(|r| r.0), Some("personalization"));
        assert_eq!(first("Taskleiste Position"), Some(("taskbar", "Taskbar", "Position")));
        assert_eq!(first("standort desktop").map(|r| r.2), Some("Let desktop apps access your location"));
    }

    #[test]
    fn stage2_pages() {
        assert_eq!(first("Zeitzone").map(|r| r.2), Some("Time zone"));
        assert_eq!(first("Zwischenablage").map(|r| r.2), Some("Clipboard history"));
        assert_eq!(first("Maus").map(|r| r.1), Some("Mouse"));
        assert_eq!(first("deinstallieren").map(|r| r.0), Some("winapps"));
        assert_eq!(first("nicht stören").map(|r| r.2), Some("Do not disturb"));
        assert_eq!(first("umbenennen").map(|r| r.2), Some("Rename this PC"));
    }

    #[test]
    fn english_and_prefixes() {
        assert_eq!(first("bluetooth").map(|r| r.0), Some("bluetooth"));
        assert_eq!(first("brightn"), Some(("display", "Brightness", "Brightness")));
        assert_eq!(first("dark mode").map(|r| r.2), Some("Dark mode"));
        assert_eq!(first("index all drives").map(|r| r.2), Some("Index all drives now"));
        assert_eq!(first("alle laufwerke").map(|r| r.2), Some("Index all drives now"));
        assert_eq!(first("whatsapp zoom").map(|r| r.2), Some("Chat zoom"));
        assert!(first("Spotify").is_some_and(|r| r.0 == "taskbar"));
    }

    #[test]
    fn every_word_must_match() {
        assert!(search(INDEX, "xyzzy", name).is_empty());
        assert!(search(INDEX, "brightness xyzzy", name).is_empty());
        assert!(search(INDEX, "   ", name).is_empty());
    }

    #[test]
    fn row_hits_rank_first() {
        // "volume" is a row title on Sound and a keyword elsewhere
        let r = search(INDEX, "volume", name);
        assert_eq!(r[0].row, "Volume");
    }

    #[test]
    fn short_words_dont_expand() {
        // "ha" must not pull in every synonym starting with "ha"
        assert_eq!(alternatives("ha"), vec!["ha".to_string()]);
        assert!(alternatives("akk").contains(&"battery".to_string()));
    }

    #[test]
    fn index_is_well_formed() {
        for en in INDEX {
            assert!(!en.page.is_empty() && !en.section.is_empty(), "{}", en.section);
            assert_eq!(en.row.trim(), en.row);
        }
    }

    #[test]
    fn command_line_targets() {
        let v = |s: &str| s.split('|').map(str::to_string).collect::<Vec<_>>();
        let t = |s: &str| target(&v(s)).map(|e| (e.page, e.sub, e.section, e.row));
        assert_eq!(t("x|--page|display|--card|Brightness|--row|Night light"), Some(("display", "", "Brightness", "Night light")));
        assert_eq!(t("x|--page|taskbar|--sub|pins|--card|Pinned apps"), Some(("taskbar", "pins", "Pinned apps", "")));
        assert_eq!(t("x|--page|display"), None);
        assert_eq!(t("x|--page|display|--card|Brightness|--row"), t("x|--page|display|--card|Brightness"));
        assert_eq!(t("x|--page|display|--card|Nonsense"), None);
        // every setting can be reached
        for e in INDEX {
            let mut a = v(&format!("x|--page|{}|--card|{}", e.page, e.section));
            if !e.sub.is_empty() { a.extend(v(&format!("--sub|{}", e.sub))); }
            if !e.row.is_empty() { a.extend(v(&format!("--row|{}", e.row))); }
            assert_eq!(target(&a).map(|x| (x.sub, x.row)), Some((e.sub, e.row)));
        }
    }
}
