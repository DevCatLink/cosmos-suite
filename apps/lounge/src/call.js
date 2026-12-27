// Runs in Discord's page, only from call.rs. It looks at the call's part of the panel at the bottom left: at
// Discord's own buttons for mute, deafen, disconnect, camera and screen share, and at the line with the
// channel's name. Nothing else: no messages, nobody's name. Without a disconnect button there is no call.
//   press: null = only look; "mute", "deafen", "camera", "screen" or "hang_up" = press that button once.
//   on: the state wanted (not for hang_up); a button that has it already isn't pressed.
// The names are Discord's own translations (27 Dec 2026). Camera and screen share have no name of their own:
// they are the first two on/off buttons in the row under the disconnect button.
(press, on) => {
  const MUTE = [
    "Demp", "Dempen", "Gør stum", "Isključi mikrofon", "Mute", "Mykistä", "Nutildyti", "Némítás", "Oprește sunetul",
    "Rendre muet", "Silenciar", "Silenzia", "Stummschalten", "Sustur", "Tysta", "Tắt âm", "Wycisz", "Ztlumit", "Σίγαση",
    "Заглушити", "Заглушить", "Изкл. на звука", "म्यूट करें", "ปิดเสียง", "ミュート", "静音", "靜音", "음소거",
  ];
  const DEAFEN = [
    "Deafen", "Desativar áudio", "Dezactivează sunetul", "Ein- und Ausgabe deaktivieren", "Ensordecer", "Gør døv",
    "Hiljennä", "Isključi zvuk", "Išjungti garsą", "Ljud av", "Mettre en sourdine", "Onhoorbaar maken", "Sağırlaştır",
    "Silenzia l'audio", "Slå av lyd", "Süketítés", "Tắt tiếng", "Wyłącz dźwięk", "Ztlumit zvuk", "Κώφωση", "Вимкнути звук",
    "Заглушаване", "Откл. звук", "आवाज़ बंद करना", "ปิดการได้ยิน", "スピーカーミュート", "拒聽", "耳机静音", "헤드셋 음소거",
  ];
  const HANG_UP = [
    "Atsijungti", "Bağlantıyı Kes", "Deconectează-te", "Desconectar", "Disconnect", "Disconnetti", "Déconnecter", "Frakobl",
    "Katkaise yhteys", "Koble fra", "Koppla från", "Ngắt kết nối", "Odpojit", "Prekini vezu", "Rozłącz", "Szétkapcsolás",
    "Verbinding verbreken", "Verbindung trennen", "Αποσύνδεση", "Відключитися", "Отключиться", "Прекъсни връзката",
    "डिस्कनेक्ट करें", "ตัดการเชื่อมต่อ", "中斷連接", "切断", "断开连接", "연결 끊기", "Afbryd diskret", "Atsijungti tyliai",
    "Deconectează-te discret", "Desconectar discretamente", "Desconectarse en silencio", "Disconnect Quietly",
    "Disconnetti silenziosamente", "Katkaise yhteys hiljaisesti", "Koble fra diskré", "Koppla från tyst",
    "Leválasztás csendben", "Ngắt kết nối trong yên lặng", "Prekini vezu u tišini", "Rozłącz po cichu",
    "Se déconnecter en silence", "Sessizce Bağlantıyı Kes", "Tiše odpojit", "Verbinding stilletjes verbreken",
    "Verbindung still trennen", "Αθόρυβη αποσύνδεση", "Відключитися без сповіщення", "Отключиться без оповещения",
    "Тихо прекъсване на връзката", "चुपके से डिस्कनेक्ट करें", "ยกเลิกการเชื่อมต่อแบบไม่มีเสียง", "こっそり接続切断", "安静地断开连接",
    "悄悄中斷連線", "조용히 연결 끊기",
  ];
  for (const panel of document.querySelectorAll("section")) {
    const find = (names, more) => [...panel.querySelectorAll("button[aria-label]" + more)].find(b => names.includes(b.getAttribute("aria-label").trim()));
    const hang_up = find(HANG_UP, "");
    const mute = find(MUTE, "[role=switch]"), deafen = find(DEAFEN, "[role=switch]");
    if (!hang_up || !mute || !deafen) continue;
    // the smallest part around the disconnect button that has it, but never the part with the account
    const near = what => {
      for (let e = hang_up.parentElement; e && !e.contains(mute); e = e.parentElement) {
        const found = [...e.querySelectorAll(what)];
        if (found.length) return found;
      }
      return [];
    };
    const two = near("button[aria-pressed]"), [camera, screen] = two.length >= 2 ? two : [];
    const is_on = b => b.getAttribute(b.hasAttribute("aria-pressed") ? "aria-pressed" : "aria-checked") === "true";
    const usable = b => !!b && !b.disabled;
    const button = { mute, deafen, camera, screen, hang_up }[press];
    const pressed = usable(button);
    if (pressed && (press === "hang_up" || is_on(button) !== on)) button.click();
    return {
      muted: is_on(mute), deafened: is_on(deafen), pressed,
      camera: usable(camera) ? is_on(camera) : null, screen: usable(screen) ? is_on(screen) : null,
      place: near('a[href^="/channels/"]')[0]?.textContent.trim().slice(0, 200) ?? "",
    };
  }
  return null;
}
