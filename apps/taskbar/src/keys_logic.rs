//! Pure decisions of the keyboard hook, kept free of Windows calls so they can be unit-tested on
//! any machine (`rustc --test src/keys_logic.rs`).

/// What the hook knows when a Space key-down arrives.
#[derive(Clone, Copy, Debug, Default)]
pub struct SpaceDown {
    /// SendInput / another tool made this key: never ours.
    pub injected: bool,
    /// KBDLLHOOKSTRUCT flags has LLKHF_ALTDOWN (Windows says an Alt key is down for this event).
    pub alt_flag: bool,
    /// GetAsyncKeyState(VK_LMENU) / (VK_RMENU) < 0: the real key states (keys pressed in earlier
    /// events are already reflected; only the current event's own key lags in a low-level hook).
    pub lalt: bool,
    pub ralt: bool,
    pub ctrl: bool,
    pub win: bool,
    /// Our own Left-Alt tracking (resynced from GetAsyncKeyState on every event): an extra check.
    pub tracked_lalt: bool,
    /// A full-screen game, stream or remote desktop is in front (keeps its own Alt+Space).
    pub game: bool,
}

/// Is this Space-down Left Alt+Space? Every source must agree, so a stuck tracked flag (a missed
/// Alt key-up on the secure desktop, after Alt+Tab, or after Windows dropped the hook) can never
/// turn a plain Space into Alt+Space. AltGr (= Right Alt + Ctrl) and Ctrl+Alt+Space are not ours.
pub fn is_alt_space(k: SpaceDown) -> bool {
    !k.injected && k.alt_flag && k.lalt && k.tracked_lalt && !k.ralt && !k.ctrl && !k.win && !k.game
}

/// What to do with a Space event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpaceAct {
    /// Not ours: let it through.
    Pass,
    /// Left Alt+Space: swallow it and open the search.
    Open,
    /// Swallow without opening (an auto-repeat of the Space we took, or its key-up).
    Swallow,
}

/// `taken` = we swallowed the last Space-down and its key-up hasn't come yet.
/// Returns the action and the new `taken`.
pub fn space_event(down: bool, taken: bool, k: SpaceDown) -> (SpaceAct, bool) {
    if !down {
        // only the key-up that belongs to the Space we took
        return if taken && !k.injected { (SpaceAct::Swallow, false) } else { (SpaceAct::Pass, taken) };
    }
    let alt_space = is_alt_space(k);
    match (taken, alt_space) {
        // auto-repeat while Left Alt+Space is still held: keep it from the app, don't toggle again
        (true, true) => (SpaceAct::Swallow, true),
        // a new Space-down although we still wait for an up: that up was missed; judge afresh
        (true, false) | (false, false) => (SpaceAct::Pass, false),
        (false, true) => (SpaceAct::Open, true),
    }
}

/// Does the window in front keep a shortcut for itself? `games`: also ask for full-screen apps on
/// this PC (Alt+Space); without it only another PC's desktop counts (the Win key).
pub fn keeps_keys(class: &str, exe: &str, games: bool, full: impl Fn() -> bool) -> bool {
    match exe {
        "galaxyplay.exe" | "moonlight.exe" => return true,
        "mstsc.exe" | "msrdc.exe" | "vmconnect.exe" => return games || full(),
        _ => {}
    }
    if class == "RAIL_WINDOW" { return true; }
    if matches!(class, "TscShellContainerClass" | "vmconnect") { return games || full(); }
    games && full()
}

/// The lone-Win state: Win is held, and no other key came since its press (a tap so far).
/// `kept`: we swallowed its press, so Windows doesn't know that Win is down.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WinState { pub held: bool, pub armed: bool, pub kept: bool }

/// One (non-injected) key event, Win-wise.
#[derive(Clone, Copy, Debug, Default)]
pub struct WinKey {
    pub is_win: bool,
    pub down: bool,
    /// No Explorer: there is no Windows Start to keep closed.
    pub shell: bool,
    /// Another PC's desktop (a stream, a full-screen remote desktop) is in front and keeps its Win
    /// key (the caller only evaluates this on Win's first press).
    pub game: bool,
    /// Windows says Win was already down before this event.
    pub was_down: bool,
    /// Win's last press or auto-repeat is too long ago for it to be still held.
    pub stale: bool,
}

/// What the hook does for it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WinAct {
    /// A lone Win press + release: open (or close) the Cosmos Start menu.
    pub tap: bool,
    /// Keep this event from Windows.
    pub swallow: bool,
    /// Another key while Windows doesn't know Win is down: inject Win's press first, so that
    /// Win+D and the like work as always.
    pub replay: bool,
}

/// Windows never gets to see a lone Win. Up to 0.3.4.4 it did, together with an injected spare key
/// that should have made it a "Win + key" combination; on the laptop's Windows build that doesn't keep
/// its Start closed (0.3.4.4's log: a second press with another window in front still opened it).
pub fn win_event(st: WinState, k: WinKey) -> (WinState, WinAct) {
    let none = WinAct::default();
    // a missed release (Win+L: the lock screen gets it) must not make the next press a "repeat"
    let held = st.held && if st.kept { !k.stale } else { k.was_down };
    match (k.is_win, k.down) {
        (true, true) if !held => {
            let kept = !k.shell && !k.game;
            (WinState { held: true, armed: !k.game, kept }, WinAct { swallow: kept, ..none })
        }
        (true, true) => (st, WinAct { swallow: st.kept, ..none }), // auto-repeat while held
        (true, false) => (WinState::default(), WinAct { tap: st.armed, swallow: st.kept, replay: false }),
        // Win+key: not a tap. If Win's release was missed there is no combination either: the key
        // is just a key (a replayed Win would stay down for good).
        (false, true) if st.kept && k.stale => (WinState::default(), none),
        (false, true) => (WinState { armed: false, kept: false, ..st }, WinAct { replay: st.kept, ..none }),
        (false, false) => (st, none),
    }
}

/// One event of the Print key. `other`: Ctrl, Alt, Shift or Win is down too; `remote`: another PC's
/// desktop has the keyboard; `late`: too long after the last press to be a repeat of a held key.
#[derive(Clone, Copy, Default)]
pub struct Print { pub down: bool, pub other: bool, pub remote: bool, pub late: bool }

/// The press before: `taken`: we kept it, `seen`: there was one at all; both until its release.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct PrintState { pub taken: bool, pub seen: bool }

/// Print on its own: kept from Windows (it would open the Snipping Tool) and turned into Cosmos
/// Select. Some keyboards and drivers never send the release, or only that: a late press counts as
/// a new one, and a release without a press as the press. Returns (swallow, open, new state).
pub fn print_key(k: Print, st: PrintState) -> (bool, bool, PrintState) {
    let alone = !k.other && !k.remote;
    if !k.down { return (st.taken, !st.seen && alone, PrintState::default()); }
    // (a repeat of a press we took stays ours, whatever is pressed meanwhile: Windows must not see half a key)
    if st.taken && !k.late { return (true, false, st); }
    // (a repeat of Alt+Print, with Alt already up)
    if st.seen && !k.late { return (false, false, st); }
    (alone, alone, PrintState { taken: alone, seen: true })
}

/// May this key be given to Cosmos Select? Not the ones that type, move, delete or hold: the key
/// loses what it did before.
pub fn may_open_select(vk: u32) -> bool {
    matches!(vk, 0x03 | 0x0C | 0x13 | 0x21..=0x24 | 0x29..=0x2B | 0x2D | 0x2F | 0x5D | 0x5F | 0x70..=0x87 | 0x91..=0x96 | 0xA6..=0xAC | 0xB4..=0xB7 | 0xE9..=0xFE | 0xFF)
}

/// What a key does to the Alt+Tab switcher.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum SwitchAct { Next, Previous, Left, Right, Up, Down, Close, Commit, Cancel }

impl SwitchAct {
    pub const ALL: [SwitchAct; 9] = [Self::Next, Self::Previous, Self::Left, Self::Right, Self::Up, Self::Down, Self::Close, Self::Commit, Self::Cancel];
}

/// One key event as the switcher sees it. `alt`: held after this event; `other`: Ctrl or Win is held
/// too; `theirs`: another PC's desktop is in front (asked only for the Tab that would open it).
pub struct SwitchKey { pub vk: u32, pub down: bool, pub injected: bool, pub alt: bool, pub shift: bool, pub other: bool }

/// Alt+Tab opens the switcher; while it is open every key belongs to it, except the modifiers and
/// the volume, media, Print and Fn keys. Letting go of Alt chooses.
/// Returns (open afterwards, keep the press from everyone else, what to do).
pub fn switch_event(open: bool, k: SwitchKey, theirs: impl Fn() -> bool) -> (bool, bool, Option<SwitchAct>) {
    use SwitchAct::*;
    const TAB: u32 = 0x09;
    let tab = if k.shift { Previous } else { Next };
    if !open {
        let start = k.vk == TAB && k.down && k.alt && !k.other && !k.injected && !theirs();
        return if start { (true, true, Some(tab)) } else { (false, false, None) };
    }
    if !k.alt { return (false, false, Some(Commit)); }
    if !k.down || matches!(k.vk, 0x10..=0x12 | 0xA0..=0xB7 | 0x5B | 0x5C | 0x2C | 0xE8 | 0xFF) { return (true, false, None); }
    match k.vk {
        TAB => (true, true, Some(tab)),
        0x1B => (false, true, Some(Cancel)),
        0x0D | 0x20 => (false, true, Some(Commit)),
        0x25 => (true, true, Some(Left)), 0x26 => (true, true, Some(Up)), 0x27 => (true, true, Some(Right)), 0x28 => (true, true, Some(Down)),
        0x2E => (true, true, Some(Close)),
        _ => (true, true, None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_keys_stay_what_they_are() {
        // Backspace, Tab, Enter, Shift, Ctrl, Alt, Caps Lock, Esc, Space, arrows, Delete, digits, letters, Win,
        // number pad, right Ctrl, volume, media, punctuation, Alt Gr's packet key
        for vk in [0x08, 0x09, 0x0D, 0x10, 0x11, 0x12, 0x14, 0x1B, 0x20, 0x25, 0x28, 0x2E, 0x30, 0x41, 0x5A, 0x5B, 0x60, 0x69, 0x6F, 0xA3, 0xAD, 0xB3, 0xBA, 0xC0, 0xDC, 0xE2, 0xE5, 0xE7, 0xE8] { assert!(!may_open_select(vk), "{vk:#x}"); }
        for vk in [0x2D, 0x13, 0x91, 0x7B, 0x86, 0xB6, 0xFF] { assert!(may_open_select(vk), "{vk:#x}"); }
    }

    #[test]
    fn print_opens_once_and_combinations_pass() {
        let (up, down) = (Print::default(), Print { down: true, ..Default::default() });
        let (none, ours, passed) = (PrintState::default(), PrintState { taken: true, seen: true }, PrintState { taken: false, seen: true });
        assert_eq!(print_key(down, none), (true, true, ours));
        assert_eq!(print_key(down, ours), (true, false, ours)); // repeat
        assert_eq!(print_key(Print { other: true, ..down }, ours), (true, false, ours)); // … with Ctrl pressed since
        assert_eq!(print_key(Print { other: true, ..up }, ours), (true, false, none)); // our release
        assert_eq!(print_key(Print { other: true, ..down }, none), (false, false, passed)); // Alt+Print …
        assert_eq!(print_key(down, passed), (false, false, passed)); // … Alt released first
        assert_eq!(print_key(up, passed), (false, false, none));
        assert_eq!(print_key(Print { remote: true, ..down }, none), (false, false, passed)); // remote desktop
    }

    #[test]
    fn print_works_with_half_a_key() {
        let (up, down) = (Print::default(), Print { down: true, ..Default::default() });
        let ours = PrintState { taken: true, seen: true };
        // the release never comes: the next press opens again
        assert_eq!(print_key(Print { late: true, ..down }, ours), (true, true, ours));
        // only the release comes
        assert_eq!(print_key(up, PrintState::default()), (false, true, PrintState::default()));
        assert_eq!(print_key(Print { other: true, ..up }, PrintState::default()), (false, false, PrintState::default()));
    }

    fn win(down: bool) -> WinKey { WinKey { is_win: true, down, ..Default::default() } }
    fn key(down: bool) -> WinKey { WinKey { down, ..Default::default() } }
    const KEEP: WinAct = WinAct { swallow: true, tap: false, replay: false };

    fn sw(vk: u32, down: bool) -> SwitchKey { SwitchKey { vk, down, injected: false, alt: true, shift: false, other: false } }

    #[test]
    fn alt_tab_opens_steps_and_chooses() {
        use SwitchAct::*;
        let no = || false;
        assert_eq!(switch_event(false, sw(9, true), no), (true, true, Some(Next)));
        assert_eq!(switch_event(false, SwitchKey { shift: true, ..sw(9, true) }, no), (true, true, Some(Previous)));
        assert_eq!(switch_event(true, sw(9, false), no), (true, false, None));
        assert_eq!(switch_event(true, sw(0x27, true), no), (true, true, Some(Right)));
        // Alt+F4 must not reach the app behind it; volume and Shift do
        assert_eq!(switch_event(true, sw(0x73, true), no), (true, true, None));
        assert_eq!(switch_event(true, sw(0xAE, true), no), (true, false, None));
        assert_eq!(switch_event(true, sw(0xA0, true), no), (true, false, None));
        assert_eq!(switch_event(true, sw(0x1B, true), no), (false, true, Some(Cancel)));
        assert_eq!(switch_event(true, SwitchKey { alt: false, ..sw(0xA4, false) }, no), (false, false, Some(Commit)));
        // Alt's release was missed: the next key chooses and goes where it belongs
        assert_eq!(switch_event(true, SwitchKey { alt: false, ..sw(0x41, true) }, no), (false, false, Some(Commit)));
    }

    #[test]
    fn other_tabs_pass() {
        for k in [SwitchKey { alt: false, ..sw(9, true) }, SwitchKey { other: true, ..sw(9, true) }, SwitchKey { injected: true, ..sw(9, true) }, sw(9, false), sw(0x41, true)] {
            assert_eq!(switch_event(false, k, || false), (false, false, None));
        }
        assert_eq!(switch_event(false, sw(9, true), || true), (false, false, None));
    }

    #[test]
    fn a_lone_win_never_reaches_windows() {
        let (st, a) = win_event(WinState::default(), win(true));
        assert_eq!(a, KEEP);
        let (st, a) = win_event(st, win(true)); // repeat
        assert_eq!(a, KEEP);
        let (st, a) = win_event(st, win(false));
        assert_eq!(a, WinAct { tap: true, ..KEEP });
        assert_eq!(st, WinState::default());
    }

    #[test]
    fn combos_are_replayed_once() {
        let (st, _) = win_event(WinState::default(), win(true));
        let (st, a) = win_event(st, key(true)); // Win+Shift
        assert_eq!(a, WinAct { replay: true, ..Default::default() });
        // from here on Windows has Win down
        let (st, a) = win_event(st, WinKey { was_down: true, ..key(true) }); // +S
        assert_eq!(a, WinAct::default());
        let (st, a) = win_event(st, WinKey { was_down: true, ..win(true) }); // Win repeats
        assert_eq!(a, WinAct::default());
        let (st, a) = win_event(st, WinKey { was_down: true, ..win(false) });
        assert_eq!((st, a), (WinState::default(), WinAct::default()));
    }

    #[test]
    fn a_missed_release_leaves_no_stuck_win() {
        // the lock screen or an admin window got Win's release; later a plain key, then a tap
        let (st, _) = win_event(WinState::default(), win(true));
        assert_eq!(win_event(st, WinKey { stale: true, ..key(true) }), (WinState::default(), WinAct::default()));
        let (st, a) = win_event(st, WinKey { stale: true, ..win(true) });
        assert_eq!(a, KEEP);
        assert!(win_event(st, win(false)).1.tap);
        // the same after a combination (Win+L)
        let (st, _) = win_event(WinState::default(), win(true));
        let (st, _) = win_event(st, key(true));
        let (st, a) = win_event(st, win(true));
        assert_eq!(a, KEEP);
        assert!(win_event(st, win(false)).1.tap);
    }

    #[test]
    fn a_release_without_a_press_passes() {
        assert_eq!(win_event(WinState::default(), win(false)).1, WinAct::default());
    }

    #[test]
    fn shell_mode_taps_without_swallowing() {
        let (st, a) = win_event(WinState::default(), WinKey { shell: true, ..win(true) });
        assert_eq!(a, WinAct::default());
        assert_eq!(win_event(st, WinKey { shell: true, was_down: true, ..win(false) }).1, WinAct { tap: true, ..Default::default() });
    }

    #[test]
    fn full_screen_apps_keep_alt_space_but_not_win() {
        for (class, exe) in [("Chrome_WidgetWin_1", "msedge.exe"), ("UnrealWindow", "game.exe"), ("ApplicationFrameWindow", "applicationframehost.exe")] {
            assert!(!keeps_keys(class, exe, false, || true));
            assert!(keeps_keys(class, exe, true, || true));
            assert!(!keeps_keys(class, exe, true, || false));
        }
        // another PC's desktop keeps both; a remote desktop in a window leaves Win here
        assert!(keeps_keys("x", "galaxyplay.exe", false, || false));
        assert!(keeps_keys("TscShellContainerClass", "mstsc.exe", false, || true));
        assert!(!keeps_keys("TscShellContainerClass", "mstsc.exe", false, || false));
        assert!(keeps_keys("TscShellContainerClass", "mstsc.exe", true, || false));
    }

    #[test]
    fn a_remote_pc_keeps_the_win_key() {
        let (st, a) = win_event(WinState::default(), WinKey { game: true, ..win(true) });
        assert_eq!(a, WinAct::default());
        assert_eq!(win_event(st, WinKey { was_down: true, ..win(false) }).1, WinAct::default());
    }

    fn lalt() -> SpaceDown { SpaceDown { alt_flag: true, lalt: true, tracked_lalt: true, ..Default::default() } }

    #[test]
    fn plain_space_passes() {
        assert!(!is_alt_space(SpaceDown::default()));
        assert_eq!(space_event(true, false, SpaceDown::default()), (SpaceAct::Pass, false));
        assert_eq!(space_event(false, false, SpaceDown::default()), (SpaceAct::Pass, false));
    }

    #[test]
    fn left_alt_space_opens_once_and_swallows_repeats_and_up() {
        assert_eq!(space_event(true, false, lalt()), (SpaceAct::Open, true));
        assert_eq!(space_event(true, true, lalt()), (SpaceAct::Swallow, true));
        assert_eq!(space_event(false, true, lalt()), (SpaceAct::Swallow, false));
    }

    #[test]
    fn altgr_and_ctrl_alt_space_pass() {
        // AltGr: Right Alt + (fake) Left Ctrl
        let altgr = SpaceDown { alt_flag: true, ralt: true, ctrl: true, ..Default::default() };
        assert!(!is_alt_space(altgr));
        // AltGr while Left Alt is also physically held
        assert!(!is_alt_space(SpaceDown { ralt: true, ctrl: true, ..lalt() }));
        assert!(!is_alt_space(SpaceDown { ctrl: true, ..lalt() }));
        assert!(!is_alt_space(SpaceDown { win: true, ..lalt() }));
    }

    #[test]
    fn stuck_tracked_alt_never_triggers() {
        // our flag stuck after a missed Alt key-up; Windows says no Alt is down
        let stuck = SpaceDown { tracked_lalt: true, ..Default::default() };
        assert!(!is_alt_space(stuck));
        // flag says Alt, but the real key state disagrees
        assert!(!is_alt_space(SpaceDown { lalt: false, ..lalt() }));
        assert!(!is_alt_space(SpaceDown { alt_flag: false, ..lalt() }));
    }

    #[test]
    fn missed_space_up_doesnt_swallow_the_next_space() {
        // we took a Space, its up was missed, now a plain Space comes
        assert_eq!(space_event(true, true, SpaceDown::default()), (SpaceAct::Pass, false));
    }

    #[test]
    fn injected_and_games_pass() {
        assert!(!is_alt_space(SpaceDown { injected: true, ..lalt() }));
        assert!(!is_alt_space(SpaceDown { game: true, ..lalt() }));
        assert_eq!(space_event(false, true, SpaceDown { injected: true, ..Default::default() }), (SpaceAct::Pass, true));
    }
}
