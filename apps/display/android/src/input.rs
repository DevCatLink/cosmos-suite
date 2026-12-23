//! Tablet touch / S Pen -> protocol messages.
//! - S Pen (stylus or eraser tool): every historical sample is forwarded for smooth strokes,
//!   with pressure, tilt (converted to Windows' tiltX/tiltY), hover, barrel button and eraser.
//! - Fingers: the whole set of contacts per event (Windows wants complete touch frames).
//! - Palm rejection: fingers are ignored while the pen hovers or touches, and 300 ms after.
//! - Touchpad mode: one finger moves the laptop's mouse, tap = click, two-finger tap = right
//!   click, two-finger drag = scroll.

use std::time::{Duration, Instant};

use android_activity::input::{Axis, MotionAction, MotionEvent, ToolType};
use galaxy_display_proto::{Msg, TouchPt};

/// Where the video is drawn on the tablet (pixels): input is normalized against it.
#[derive(Clone, Copy, Debug, Default)]
pub struct VideoRect { pub x: f32, pub y: f32, pub w: f32, pub h: f32 }

impl VideoRect {
    fn norm(&self, px: f32, py: f32) -> (f32, f32) {
        (((px - self.x) / self.w.max(1.0)).clamp(0.0, 1.0), ((py - self.y) / self.h.max(1.0)).clamp(0.0, 1.0))
    }
}

#[derive(Default)]
pub struct Input {
    pub touchpad: bool,
    pen_in_range: bool,
    pen_last: Option<Instant>,
    /// Fingers we reported down (Android pointer ids).
    fingers: Vec<u32>,
    /// Fingers that touched while the pen was in use (a resting palm): ignored until they lift.
    palm: Vec<u32>,
    // touchpad gesture state
    pad_last: Option<(f32, f32)>,
    pad_down_at: Option<Instant>,
    pad_moved: f32,
    pad_two: bool,
    pad_two_last_y: Option<(f32, f32)>,
}

const PALM_GRACE: Duration = Duration::from_millis(300);

/// Android tilt (angle from perpendicular) + orientation (direction) -> Windows tiltX/tiltY (degrees).
fn tilt_xy(tilt: f32, orient: f32) -> (f32, f32) {
    let t = tilt.tan();
    ((orient.sin() * t).atan().to_degrees(), (-orient.cos() * t).atan().to_degrees())
}

impl Input {
    /// Pen near the glass? (the UI also uses it to hide the floating bar's hit area)
    pub fn pen_active(&self) -> bool { self.pen_in_range || self.pen_last.is_some_and(|t| t.elapsed() < PALM_GRACE) }

    /// Translate one MotionEvent. Returns the messages to send, in order.
    pub fn motion(&mut self, e: &MotionEvent, rect: VideoRect) -> Vec<Msg> {
        let mut out = vec![];
        let action = e.action();
        let idx = e.pointer_index();
        let stylus = (0..e.pointer_count()).find(|&i| matches!(e.pointer_at_index(i).tool_type(), ToolType::Stylus | ToolType::Eraser));
        if let Some(pen) = stylus {
            let p = e.pointer_at_index(pen);
            let eraser = p.tool_type() == ToolType::Eraser;
            let barrel = e.button_state().stylus_primary();
            let (contact, range) = match action {
                // another pointer of the same gesture (a finger) came or went: the pen itself stays down
                MotionAction::PointerUp if idx != pen => (true, true),
                MotionAction::Down | MotionAction::Move | MotionAction::PointerDown | MotionAction::ButtonPress | MotionAction::ButtonRelease => (true, true),
                MotionAction::HoverEnter | MotionAction::HoverMove => (false, true),
                MotionAction::Up | MotionAction::PointerUp => (false, true), // lifted, still hovering
                _ => (false, false),                                       // hover exit, cancel
            };
            // batched samples since the last event, then the current one
            for h in p.history() {
                let (x, y) = rect.norm(h.axis_value(Axis::X), h.axis_value(Axis::Y));
                let (tx, ty) = tilt_xy(h.axis_value(Axis::Tilt), h.axis_value(Axis::Orientation));
                out.push(Msg::Pen { x, y, p: h.axis_value(Axis::Pressure), tx, ty, rot: 0.0, contact, range, barrel, eraser });
            }
            let (x, y) = rect.norm(p.x(), p.y());
            let (tx, ty) = tilt_xy(p.axis_value(Axis::Tilt), p.axis_value(Axis::Orientation));
            out.push(Msg::Pen { x, y, p: p.pressure(), tx, ty, rot: 0.0, contact, range, barrel, eraser });
            self.pen_in_range = range;
            self.pen_last = Some(Instant::now());
            // the pen takes over: lift any fingers (palm)
            if !self.fingers.is_empty() { out.insert(0, self.lift_all()); }
            return out;
        }
        if action == MotionAction::Down { self.palm.clear(); } // a new gesture: nothing touched before it
        if self.pen_active() {
            for p in e.pointers() { let id = p.pointer_id() as u32; if !self.palm.contains(&id) { self.palm.push(id); } }
            if action == MotionAction::PointerUp { let up = e.pointer_at_index(idx).pointer_id() as u32; self.palm.retain(|f| *f != up); }
            self.pad_last = None; // the touchpad goes on from where the finger is then
            self.pad_down_at = None;
            if !self.fingers.is_empty() { out.push(self.lift_all()); }
            return out;
        }
        if self.touchpad { return self.pad(e, action, idx); }
        // ---- fingers as a touch screen
        let mut pts = Vec::with_capacity(e.pointer_count());
        for (i, p) in e.pointers().enumerate() {
            let id = p.pointer_id() as u32;
            let lifted = match action {
                MotionAction::Up | MotionAction::Cancel => true,
                MotionAction::PointerUp => i == idx,
                MotionAction::HoverMove | MotionAction::HoverEnter | MotionAction::HoverExit => continue,
                _ => false,
            };
            if self.palm.contains(&id) { if lifted { self.palm.retain(|f| *f != id); } continue; }
            let (x, y) = rect.norm(p.x(), p.y());
            pts.push(TouchPt { id, x, y, down: !lifted });
            if lifted { self.fingers.retain(|f| *f != id); } else if !self.fingers.contains(&id) { self.fingers.push(id); }
        }
        if !pts.is_empty() { out.push(Msg::Touch { pts }); }
        out
    }

    fn lift_all(&mut self) -> Msg {
        for id in &self.fingers { if !self.palm.contains(id) { self.palm.push(*id); } }
        let pts = self.fingers.drain(..).map(|id| TouchPt { id, x: 0.5, y: 0.5, down: false }).collect();
        Msg::Touch { pts }
    }

    fn pad(&mut self, e: &MotionEvent, action: MotionAction, idx: usize) -> Vec<Msg> {
        let mut out = vec![];
        let p0 = e.pointer_at_index(0);
        let (x, y) = (p0.x(), p0.y());
        match action {
            MotionAction::Down => {
                self.pad_last = Some((x, y));
                self.pad_down_at = Some(Instant::now());
                self.pad_moved = 0.0;
                self.pad_two = false;
                self.pad_two_last_y = None;
            }
            MotionAction::PointerDown => {
                self.pad_two = true;
                let p1 = e.pointer_at_index(idx.min(e.pointer_count() - 1));
                self.pad_two_last_y = Some(((p0.x() + p1.x()) / 2.0, (p0.y() + p1.y()) / 2.0));
            }
            MotionAction::Move => {
                if self.pad_two && e.pointer_count() >= 2 {
                    let p1 = e.pointer_at_index(1);
                    let c = ((p0.x() + p1.x()) / 2.0, (p0.y() + p1.y()) / 2.0);
                    if let Some(l) = self.pad_two_last_y {
                        let (dx, dy) = (c.0 - l.0, c.1 - l.1);
                        self.pad_moved += dx.abs() + dy.abs();
                        // ~1 wheel notch per 40 px, natural direction like a laptop touchpad
                        let (wx, wy) = ((-dx * 3.0) as i32, (dy * 3.0) as i32);
                        if wx != 0 || wy != 0 { out.push(Msg::Wheel { dx: wx, dy: wy }); self.pad_two_last_y = Some(c); }
                    } else { self.pad_two_last_y = Some(c); }
                } else if self.pad_last.is_none() {
                    self.pad_last = Some((x, y));
                } else if let Some((lx, ly)) = self.pad_last {
                    let (dx, dy) = (x - lx, y - ly);
                    self.pad_moved += dx.abs() + dy.abs();
                    if dx != 0.0 || dy != 0.0 { out.push(Msg::PadMove { dx, dy }); }
                    self.pad_last = Some((x, y));
                }
            }
            // the finger that is left may be the other one: go on from where it is, without a jump
            MotionAction::PointerUp => { self.pad_last = None; self.pad_two_last_y = None; }
            MotionAction::Up => {
                let tap = self.pad_down_at.is_some_and(|t| t.elapsed() < Duration::from_millis(220)) && self.pad_moved < 12.0;
                if tap {
                    let b = if self.pad_two { 1 } else { 0 };
                    out.push(Msg::PadButton { button: b, down: true });
                    out.push(Msg::PadButton { button: b, down: false });
                }
                self.pad_last = None;
                self.pad_down_at = None;
            }
            MotionAction::Cancel => { self.pad_last = None; self.pad_down_at = None; }
            _ => {}
        }
        out
    }
}
