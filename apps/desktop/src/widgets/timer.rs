//! Focus timer. The end is an absolute unix-ms time saved in the widget's options,
//! so a running timer survives a restart and sleep; App::tick advances it and beeps when a phase ends.

use egui::{Align2, Rect, Ui, vec2};
use serde::{Deserialize, Serialize};

use crate::config::WidgetCfg;
use crate::theme::{self, ic, pal};
use crate::widgets::Action;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Phase { Focus, Break }

/// (label, focus minutes, break minutes): break 0 = a plain timer.
pub const PRESETS: [(&str, u32, u32); 4] = [("5 min", 5, 0), ("15 min", 15, 0), ("25 / 5", 25, 5), ("50 / 10", 50, 10)];
/// Focus blocks in one round.
pub const BLOCKS: u8 = 4;

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct TimerState {
    pub preset: u8,
    pub phase: Phase,
    pub block: u8,
    pub end_ms: i64,
    pub paused_left_ms: Option<i64>,
    pub done: bool,
    /// A phase ended and nobody has looked yet: the card pulses until clicked.
    #[serde(default)] pub alert: bool,
    /// When the alert began (unix ms).
    #[serde(default)] pub alert_at: i64,
}

impl TimerState {
    pub fn start(preset: u8, now: i64) -> Self {
        let preset = preset.min(PRESETS.len() as u8 - 1);
        Self { preset, phase: Phase::Focus, block: 1, end_ms: now + PRESETS[preset as usize].1 as i64 * 60_000, paused_left_ms: None, done: false, alert: false, alert_at: 0 }
    }
    pub fn left_ms(&self, now: i64) -> i64 {
        if self.done { 0 } else if let Some(l) = self.paused_left_ms { l } else { (self.end_ms - now).max(0) }
    }
    pub fn running(&self) -> bool { !self.done && self.paused_left_ms.is_none() }
    pub fn pause(&mut self, now: i64) { if self.running() { self.paused_left_ms = Some(self.left_ms(now)); } }
    pub fn resume(&mut self, now: i64) { if let Some(l) = self.paused_left_ms.take() { self.end_ms = now + l; } }
    /// Length of the current phase in ms.
    pub fn phase_ms(&self) -> i64 {
        let (_, f, b) = PRESETS[self.preset.min(PRESETS.len() as u8 - 1) as usize];
        (if self.phase == Phase::Focus { f } else { b }) as i64 * 60_000
    }
    /// Moves on when the phase is over (the next one starts now: after sleep nobody was there for it).
    /// True = a phase ended now.
    pub fn advance(&mut self, now: i64) -> bool {
        if !self.running() || now < self.end_ms { return false; }
        let (_, focus, brk) = PRESETS[self.preset.min(PRESETS.len() as u8 - 1) as usize];
        (self.alert, self.alert_at) = (true, now);
        match self.phase {
            Phase::Focus if brk == 0 || self.block >= BLOCKS => self.done = true,
            Phase::Focus => { self.phase = Phase::Break; self.end_ms = now + brk as i64 * 60_000; }
            Phase::Break => { self.phase = Phase::Focus; self.block += 1; self.end_ms = now + focus as i64 * 60_000; }
        }
        true
    }
}

/// "mm:ss" (or "h:mm:ss").
pub fn clock(ms: i64) -> String {
    let s = (ms + 999) / 1000;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{:02}:{:02}", s / 60, s % 60) }
}

/// While a fresh alert pulses: the next frame in ms (4 a second for a minute), then None (the ring stays still).
pub fn alert_frame_ms(t: &TimerState, now: i64) -> Option<u64> {
    (t.alert && now - t.alert_at < 60_000).then_some(250)
}

fn status(t: &TimerState) -> String {
    let plain = PRESETS[t.preset.min(PRESETS.len() as u8 - 1) as usize].2 == 0;
    if t.done { return if plain { "Time is up".into() } else { "Round done, well worked".into() }; }
    let what = match (t.phase, plain) { (Phase::Break, _) => "Break".to_string(), (_, true) => "Timer".into(), _ => format!("Focus · block {} of {}", t.block, BLOCKS) };
    if t.paused_left_ms.is_some() { format!("{what} · paused") } else { what }
}

pub fn draw(ui: &mut Ui, r: Rect, w: &mut WidgetCfg, out: &mut Vec<Action>) {
    let p = pal();
    let painter = ui.painter().clone();
    let now = crate::util::now_ms();
    let before = w.opts.timer.clone();
    let card = r.expand(16.0);
    if let Some(t) = &w.opts.timer && t.alert {
        // pulse for a minute (4 frames a second), then a still ring until looked at
        let frame = alert_frame_ms(t, now);
        let a = if frame.is_some() { ((now % 1400) as f32 / 1400.0 * std::f32::consts::TAU).sin() * 0.5 + 0.5 } else { 1.0 };
        painter.rect_stroke(card, theme::CARD_RADIUS, egui::Stroke::new(2.0 + a * 2.0, theme::ATTN.gamma_multiply(0.45 + a * 0.55)), egui::StrokeKind::Inside);
        if let Some(ms) = frame { ui.ctx().request_repaint_after(std::time::Duration::from_millis(ms)); }
        if ui.interact(card, ui.scope_id().with(("timer-ack", w.id)), egui::Sense::click()).clicked() { w.opts.timer.as_mut().unwrap().alert = false; }
    }
    let left = w.opts.timer.as_ref().map(|t| t.left_ms(now)).unwrap_or(PRESETS[2].1 as i64 * 60_000);
    let frac = w.opts.timer.as_ref().map(|t| if t.done { 1.0 } else { 1.0 - left as f32 / t.phase_ms().max(1) as f32 }).unwrap_or(0.0);
    let is_break = w.opts.timer.as_ref().is_some_and(|t| t.phase == Phase::Break && !t.done);
    let col = if is_break { theme::GOOD } else { p.accent };
    let running = w.opts.timer.as_ref().is_some_and(|t| t.running());
    if w.w < 3 || w.h < 2 {
        // ring
        let c = r.center();
        let rad = r.width().min(r.height()) * 0.5 - 6.0;
        painter.circle_stroke(c, rad, egui::Stroke::new(8.0, egui::Color32::from_white_alpha(28)));
        if frac > 0.0 {
            let n = (64.0 * frac).ceil().max(1.0) as usize;
            let pts: Vec<egui::Pos2> = (0..=n).map(|i| { let a = -std::f32::consts::FRAC_PI_2 + i as f32 / n as f32 * frac * std::f32::consts::TAU; c + vec2(a.cos(), a.sin()) * rad }).collect();
            painter.add(egui::Shape::line(pts, egui::Stroke::new(8.0, col)));
        }
        painter.text(c - vec2(0.0, 6.0), Align2::CENTER_CENTER, clock(left), theme::font_light(28.0), p.text);
        let sub = match &w.opts.timer { None => "Tap to focus".to_string(), Some(t) if t.done => "Done".into(), Some(t) if !t.running() => "Paused".into(), Some(t) if t.phase == Phase::Break => "Break".into(), Some(t) => format!("{} of {}", t.block, BLOCKS) };
        painter.text(c + vec2(0.0, 18.0), Align2::CENTER_CENTER, sub, theme::font(11.0), p.muted);
        let alert = w.opts.timer.as_ref().is_some_and(|t| t.alert);
        if !alert && ui.interact(Rect::from_center_size(c, vec2(rad * 2.0, rad * 2.0)), ui.scope_id().with(("timer-ring", w.id)), egui::Sense::click()).clicked() {
            match &mut w.opts.timer {
                Some(t) if t.done => w.opts.timer = Some(TimerState::start(t.preset, now)),
                Some(t) if t.running() => t.pause(now),
                Some(t) => t.resume(now),
                None => w.opts.timer = Some(TimerState::start(2, now)),
            }
        }
    } else {
        painter.text(r.left_top(), Align2::LEFT_TOP, "FOCUS", theme::font_bold(11.0), p.accent_text);
        painter.text(r.left_top() + vec2(-2.0, 12.0), Align2::LEFT_TOP, clock(left), theme::font_light(54.0), if w.opts.timer.is_some() { p.text } else { p.muted });
        let st = w.opts.timer.as_ref().map(status).unwrap_or_else(|| "Pick a length to start".into());
        painter.text(r.left_top() + vec2(0.0, 80.0), Align2::LEFT_TOP, st, theme::font(12.0), if is_break { theme::GOOD } else { p.muted });
        // progress
        let bar = Rect::from_min_size(r.left_top() + vec2(0.0, 100.0), vec2(r.width() * 0.55, 4.0));
        painter.rect_filled(bar, 2.0, egui::Color32::from_white_alpha(28));
        if frac > 0.0 { painter.rect_filled(Rect::from_min_size(bar.min, vec2(bar.width() * frac.min(1.0), 4.0)), 2.0, col); }
        // controls
        let cy = r.top() + 40.0;
        let play = super::round_button(ui, egui::pos2(r.right() - 66.0, cy), 20.0, if running { ic::PAUSE } else { ic::PLAY }, true);
        let reset = super::round_button(ui, egui::pos2(r.right() - 18.0, cy), 18.0, "\u{E72C}", false);
        if play.clicked() {
            match &mut w.opts.timer {
                Some(t) if t.done => w.opts.timer = Some(TimerState::start(t.preset, now)),
                Some(t) if t.running() => t.pause(now),
                Some(t) => t.resume(now),
                None => w.opts.timer = Some(TimerState::start(2, now)),
            }
        }
        if reset.clicked() { w.opts.timer = None; }
        // presets
        let mut x = r.left();
        let y = r.bottom() - 26.0;
        let cur = w.opts.timer.as_ref().map(|t| t.preset);
        for (i, (label, ..)) in PRESETS.iter().enumerate() {
            let wdt = 14.0 + label.len() as f32 * 7.0;
            if x + wdt > r.right() + 1.0 { break; }
            let pr = Rect::from_min_size(egui::pos2(x, y), vec2(wdt, 26.0));
            let resp = ui.interact(pr, ui.scope_id().with(("timer-preset", w.id, i)), egui::Sense::click());
            let on = cur == Some(i as u8);
            painter.rect_filled(pr, 13.0, if on { p.accent_bg } else if resp.hovered() { egui::Color32::from_white_alpha(30) } else { egui::Color32::from_white_alpha(14) });
            painter.text(pr.center(), Align2::CENTER_CENTER, *label, theme::font(12.0), if on { p.accent_text } else { p.text });
            if resp.clicked() { w.opts.timer = Some(TimerState::start(i as u8, now)); }
            x += wdt + 6.0;
        }
    }
    if w.opts.timer.as_ref().is_some_and(|t| t.running()) {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis((1000 - now.rem_euclid(1000)) as u64 + 5));
    }
    if w.opts.timer != before { out.push(Action::Dirty); }
}

/// Ends due phases of every timer (App::tick, visible or not). Returns true if one ended (beep, save).
pub fn tick_all(widgets: &mut [WidgetCfg], now: i64) -> bool {
    let mut any = false;
    for w in widgets.iter_mut().filter(|w| w.kind == crate::config::Kind::Timer) {
        if let Some(t) = &mut w.opts.timer { while t.advance(now) { any = true; } }
    }
    any
}

/// The next phase end of any running timer, unix ms.
pub fn next_end(widgets: &[WidgetCfg]) -> Option<i64> {
    widgets.iter().filter(|w| w.kind == crate::config::Kind::Timer).filter_map(|w| w.opts.timer.as_ref()).filter(|t| t.running()).map(|t| t.end_ms).min()
}

pub fn beep() {
    use windows::Win32::System::Diagnostics::Debug::MessageBeep;
    use windows::Win32::UI::WindowsAndMessaging::MB_ICONASTERISK;
    unsafe { let _ = MessageBeep(MB_ICONASTERISK); }
}

#[cfg(test)]
mod tests {
    use super::*;
    const MIN: i64 = 60_000;

    #[test]
    fn counts_down_from_the_preset() {
        let t = TimerState::start(2, 0);
        assert_eq!((t.phase, t.block, t.done), (Phase::Focus, 1, false));
        assert_eq!(t.left_ms(MIN), 24 * MIN);
        assert_eq!(t.left_ms(99 * MIN), 0, "never negative");
    }

    #[test]
    fn pause_keeps_the_time_left() {
        let mut t = TimerState::start(2, 0);
        t.pause(MIN);
        assert_eq!(t.left_ms(10 * MIN), 24 * MIN);
        assert!(!t.advance(99 * MIN), "a paused timer never ends");
        t.resume(10 * MIN);
        assert_eq!(t.left_ms(10 * MIN), 24 * MIN);
        assert_eq!(t.end_ms, 34 * MIN);
    }

    #[test]
    fn focus_then_break() {
        let mut t = TimerState::start(2, 0);
        assert!(!t.advance(24 * MIN));
        assert!(t.advance(25 * MIN));
        assert_eq!((t.phase, t.end_ms, t.alert), (Phase::Break, 30 * MIN, true));
        assert!(t.advance(30 * MIN));
        assert_eq!((t.phase, t.block, t.end_ms), (Phase::Focus, 2, 55 * MIN));
    }

    #[test]
    fn four_blocks_make_a_round() {
        let mut t = TimerState::start(2, 0);
        let mut now = 0;
        while !t.done { now = t.end_ms; assert!(t.advance(now)); assert!(now < 1000 * MIN); }
        assert_eq!(t.block, BLOCKS);
        assert_eq!(now, 4 * 25 * MIN + 3 * 5 * MIN);
        assert_eq!(t.left_ms(now + MIN), 0);
        assert!(!t.advance(now + 10 * MIN), "done stays done");
    }

    #[test]
    fn plain_timer_ends_once() {
        let mut t = TimerState::start(0, 0);
        assert!(t.advance(5 * MIN));
        assert!(t.done && t.alert);
    }

    #[test]
    fn after_a_long_sleep_the_next_phase_starts_now() {
        let mut t = TimerState::start(2, 0);
        assert!(t.advance(300 * MIN));
        assert_eq!((t.phase, t.end_ms), (Phase::Break, 305 * MIN));
    }

    #[test]
    fn tick_all_ends_due_timers_only() {
        let mut a = crate::snapshot::cfg(crate::config::Kind::Timer, 4, 2);
        a.opts.timer = Some(TimerState::start(0, 0));
        let mut b = a.clone();
        b.opts.timer.as_mut().unwrap().pause(MIN);
        let mut ws = vec![a, b];
        assert_eq!(next_end(&ws), Some(5 * MIN));
        assert!(!tick_all(&mut ws, 4 * MIN));
        assert!(tick_all(&mut ws, 5 * MIN));
        assert!(ws[0].opts.timer.as_ref().unwrap().done && !ws[1].opts.timer.as_ref().unwrap().done);
        assert_eq!(next_end(&ws), None);
        assert_eq!(clock(24 * MIN + 1), "24:01");
        assert_eq!(clock(0), "00:00");
    }

    #[test]
    fn snapshots() {
        let mut d = crate::widgets::Data::default();
        let now = crate::util::now_ms();
        let mut t = TimerState::start(2, now - 7 * MIN);
        t.block = 2;
        for (w, h, name) in [(4, 2, "timer-4x2"), (2, 2, "timer-2x2")] {
            let mut c = crate::snapshot::cfg(crate::config::Kind::Timer, w, h);
            c.opts.timer = Some(t.clone());
            let (iw, ih, img) = crate::snapshot::widget(&mut c, &mut d);
            crate::snapshot::save(name, iw, ih, &img);
        }
        let mut c = crate::snapshot::cfg(crate::config::Kind::Timer, 4, 2);
        let (iw, ih, img) = crate::snapshot::widget(&mut c, &mut d);
        crate::snapshot::save("timer-idle-4x2", iw, ih, &img);
    }

    #[test]
    fn bad_preset_is_clamped() {
        assert_eq!(TimerState::start(9, 0).preset, 3);
        // a preset out of range in desktop.json (hand-edited, or from a newer build) must not crash the desktop
        let mut t = TimerState::start(0, 0);
        t.preset = 9;
        assert!(!status(&t).is_empty());
        assert!(t.phase_ms() > 0);
    }

    #[test]
    fn alert_pulses_a_minute_then_rests() {
        let mut t = TimerState::start(0, 0);
        let end = t.end_ms;
        t.advance(end);
        assert!(t.alert);
        assert_eq!(alert_frame_ms(&t, end + 10_000), Some(250), "4 frames a second, not 20");
        assert_eq!(alert_frame_ms(&t, end + 61_000), None, "after a minute the ring stays still");
        t.alert = false;
        assert_eq!(alert_frame_ms(&t, end + 1_000), None);
    }
}
