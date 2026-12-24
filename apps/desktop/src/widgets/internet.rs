//! Internet: is the connection good? Pings the router and 1.1.1.1 every 5 s while
//! the widget can be seen, so "is it me or the internet?" has an answer at a glance.

use egui::{Align2, Color32, Rect, Ui, pos2, vec2};

use crate::config::WidgetCfg;
use crate::theme::{self, pal};
use crate::widgets::{Action, Data};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Lage { Good, Slow, Offline }

/// Samples judged at once (30 s at one every 5 s).
pub const WINDOW: usize = 6;
/// Samples kept for the graph (2 min).
pub const KEEP: usize = 24;

fn last(v: &[Option<u32>]) -> &[Option<u32>] { &v[v.len().saturating_sub(WINDOW)..] }

/// Judged on the internet samples only: many routers don't answer pings at all, and that must not
/// read as trouble. (`router` is used for the line that says where a problem is: `reason`.)
pub fn judge(_router: &[Option<u32>], net: &[Option<u32>]) -> Lage {
    let w = last(net);
    if w.len() >= 2 && w[w.len() - 2..].iter().all(Option::is_none) { return Lage::Offline; }
    if w.iter().any(Option::is_none) { return Lage::Slow; }
    let mut ms: Vec<u32> = w.iter().flatten().copied().collect();
    if ms.is_empty() { return Lage::Good; }
    ms.sort_unstable();
    if ms[ms.len() / 2] > 150 { Lage::Slow } else { Lage::Good }
}

/// Share of failed samples, in percent.
pub fn loss(v: &[Option<u32>]) -> u32 {
    if v.is_empty() { return 0; }
    (v.iter().filter(|x| x.is_none()).count() * 100 / v.len()) as u32
}

/// Where the trouble is, in words.
/// `router` empty = no default route (no network at all). A router that never answered in the kept samples
/// ignores pings: it is not blamed.
pub fn reason(router: &[Option<u32>], net: &[Option<u32>]) -> &'static str {
    let router_ok = router.last().is_some_and(Option::is_some);
    let answers_pings = router.iter().any(Option::is_some);
    match judge(router, net) {
        Lage::Good => "All good",
        Lage::Slow if router_ok || !answers_pings => "The internet is slow right now",
        Lage::Slow => "Your Wi-Fi or router is struggling",
        Lage::Offline if router_ok => "Your network is fine, the internet doesn't answer",
        Lage::Offline if router.is_empty() => "No connection",
        Lage::Offline if !answers_pings => "The internet doesn't answer",
        Lage::Offline => "Your router doesn't answer",
    }
}

#[derive(Default, Debug, Clone)]
pub struct Ping {
    pub router: std::collections::VecDeque<Option<u32>>,
    pub net: std::collections::VecDeque<Option<u32>>,
}

impl Ping {
    pub fn push(&mut self, router: Option<Option<u32>>, net: Option<u32>) {
        // no default route: the network is gone, and the old router answers no longer say anything
        match router { Some(r) => self.router.push_back(r), None => self.router.clear() }
        self.net.push_back(net);
        while self.router.len() > KEEP { self.router.pop_front(); }
        while self.net.len() > KEEP { self.net.pop_front(); }
    }
}

/// One round: (router: None = no default route known, Some(None) = no answer; internet). Blocks up to ~2 s.
pub fn ping_once() -> (Option<Option<u32>>, Option<u32>) {
    use windows::Win32::NetworkManagement::IpHelper::{GetBestRoute, ICMP_ECHO_REPLY, IcmpCloseHandle, IcmpCreateFile, IcmpSendEcho, MIB_IPFORWARDROW};
    const NET: u32 = u32::from_le_bytes([1, 1, 1, 1]);
    unsafe {
        let Ok(h) = IcmpCreateFile() else { return (None, None) };
        let echo = |addr: u32| -> Option<u32> {
            let data = *b"cosmos-ping";
            let mut buf = vec![0u8; std::mem::size_of::<ICMP_ECHO_REPLY>() + data.len() + 8];
            let n = IcmpSendEcho(h, addr, data.as_ptr() as _, data.len() as u16, None, buf.as_mut_ptr() as _, buf.len() as u32, 1000);
            if n == 0 { return None; }
            let r = &*(buf.as_ptr() as *const ICMP_ECHO_REPLY);
            (r.Status == 0).then_some(r.RoundTripTime.max(1))
        };
        let mut row = MIB_IPFORWARDROW::default();
        let gw = (GetBestRoute(NET, None, &mut row) == 0 && row.dwForwardNextHop != 0).then_some(row.dwForwardNextHop);
        let router = gw.map(echo);
        let net = echo(NET);
        let _ = IcmpCloseHandle(h);
        (router, net)
    }
}

pub fn draw(ui: &mut Ui, r: Rect, w: &WidgetCfg, d: &Data, _out: &mut Vec<Action>) {
    let p = pal();
    let painter = ui.painter().clone();
    let router: Vec<Option<u32>> = d.ping.router.iter().copied().collect();
    let net: Vec<Option<u32>> = d.ping.net.iter().copied().collect();
    let lage = judge(&router, &net);
    let col = match lage { Lage::Good => theme::GOOD, Lage::Slow => theme::ATTN, Lage::Offline => theme::DANGER };
    let word = match lage { Lage::Good => "Good", Lage::Slow => "Shaky", Lage::Offline => "Offline" };
    painter.text(r.left_top(), Align2::LEFT_TOP, "INTERNET", theme::font_bold(11.0), p.accent_text);
    if net.is_empty() { painter.text(r.left_top() + vec2(0.0, 24.0), Align2::LEFT_TOP, "Checking…", theme::font(13.0), p.muted); return; }
    let last_ms = net.iter().rev().flatten().next().copied();
    if w.w < 3 || w.h < 2 {
        // traffic light
        let c = pos2(r.center().x, r.top() + 58.0);
        painter.circle_filled(c, 30.0, col.gamma_multiply(0.22));
        painter.circle_filled(c, 18.0, col);
        painter.text(pos2(r.center().x, r.bottom() - 18.0), Align2::CENTER_BOTTOM, word, theme::font_semibold(15.0), p.text);
        let sub = if lage == Lage::Offline { "no answer".to_string() } else { last_ms.map(|m| format!("{m} ms")).unwrap_or_default() };
        painter.text(pos2(r.center().x, r.bottom()), Align2::CENTER_BOTTOM, sub, theme::font(11.0), p.muted);
        return;
    }
    // left: state and numbers
    painter.circle_filled(r.left_top() + vec2(6.0, 30.0), 6.0, col);
    painter.text(r.left_top() + vec2(18.0, 30.0), Align2::LEFT_CENTER, word, theme::font_semibold(15.0), p.text);
    let left_w = r.width() * 0.45 - 12.0;
    if lage == Lage::Offline {
        let g = painter.layout(reason(&router, &net).to_string(), theme::font(13.0), col, left_w);
        painter.galley(r.left_top() + vec2(0.0, 48.0), g, col);
    } else {
        let big = last_ms.map(|m| m.to_string()).unwrap_or_else(|| "—".into());
        let g = painter.layout_no_wrap(big, theme::font_light(40.0), p.text);
        let bw = g.size().x;
        painter.galley(r.left_top() + vec2(-1.0, 40.0), g, p.text);
        painter.text(r.left_top() + vec2(bw + 4.0, 76.0), Align2::LEFT_BOTTOM, "ms", theme::font(13.0), p.muted);
        if lage == Lage::Slow {
            let g = painter.layout(reason(&router, &net).to_string(), theme::font(11.0), col, left_w);
            painter.galley(r.left_top() + vec2(0.0, 92.0), g, col);
        }
    }
    let router_txt = match router.last() { None => "Router: not found".to_string(), Some(None) => "Router: no answer".into(), Some(Some(m)) => format!("Router: {m} ms") };
    painter.text(r.left_bottom(), Align2::LEFT_BOTTOM, format!("{} · loss {} %", router_txt, loss(&net)), theme::font(11.0), p.muted);
    // right: graph of the internet samples (gaps where none came back)
    let gr = Rect::from_min_max(pos2(r.left() + r.width() * 0.45, r.top() + 22.0), pos2(r.right(), r.bottom() - 20.0));
    painter.rect_filled(gr, 8.0, Color32::from_white_alpha(10));
    let max = net.iter().flatten().copied().max().unwrap_or(1).max(50) as f32;
    let n = KEEP as f32;
    let bw = gr.width() / n;
    let off = KEEP.saturating_sub(net.len());
    for (i, v) in net.iter().enumerate() {
        let x = gr.left() + (off + i) as f32 * bw;
        match v {
            Some(ms) => {
                let h = (*ms as f32 / max).clamp(0.04, 1.0) * (gr.height() - 8.0);
                let c = if *ms > 150 { theme::ATTN } else { p.accent };
                painter.rect_filled(Rect::from_min_max(pos2(x + 1.0, gr.bottom() - 4.0 - h), pos2(x + bw - 1.0, gr.bottom() - 4.0)), 1.5, c);
            }
            None => { painter.rect_filled(Rect::from_min_max(pos2(x + 1.0, gr.bottom() - 6.0), pos2(x + bw - 1.0, gr.bottom() - 4.0)), 1.0, theme::DANGER); }
        }
    }
    painter.text(pos2(gr.left(), gr.bottom() + 4.0), Align2::LEFT_TOP, "Last 2 minutes", theme::font(11.0), p.muted);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn judging() {
        let good = [Some(14); 8];
        assert_eq!(judge(&good, &good), Lage::Good);
        let one_lost = [Some(14), Some(15), None, Some(13), Some(14), Some(16)];
        assert_eq!(judge(&good, &one_lost), Lage::Slow);
        let down = [Some(14), Some(15), Some(13), Some(14), None, None];
        assert_eq!(judge(&good, &down), Lage::Offline);
        let slow = [Some(200), Some(210), Some(30), Some(190), Some(220), Some(205)];
        assert_eq!(judge(&good, &slow), Lage::Slow);
        let old_loss = [None, None, Some(14), Some(14), Some(14), Some(14), Some(14), Some(14)];
        assert_eq!(judge(&good, &old_loss), Lage::Good, "only the last six count");
        assert_eq!(judge(&[], &[]), Lage::Good, "nothing yet: no alarm");
        assert_eq!(judge(&good, &[None]), Lage::Slow, "one failure alone is not offline");
    }

    #[test]
    fn reasons_say_where() {
        let ok = [Some(2); 6];
        let down = [Some(14), Some(14), None, None];
        assert_eq!(reason(&ok, &down), "Your network is fine, the internet doesn't answer");
        assert_eq!(reason(&[Some(2), None], &down), "Your router doesn't answer");
        assert_eq!(reason(&[], &down), "No connection");
    }

    #[test]
    fn keeps_two_minutes() {
        let mut p = Ping::default();
        for i in 0..30 { p.push(Some(Some(2)), Some(i)); }
        assert_eq!((p.net.len(), p.net.back().copied()), (KEEP, Some(Some(29))));
        assert_eq!(p.router.len(), KEEP);
    }

    #[test]
    fn losing_the_route_is_no_connection() {
        // Wi-Fi off or cable out: no default route any more. The old router answers must not say "network is fine".
        let mut p = Ping::default();
        for _ in 0..5 { p.push(Some(Some(2)), Some(14)); }
        for _ in 0..2 { p.push(None, None); }
        let (r, n): (Vec<_>, Vec<_>) = (p.router.iter().copied().collect(), p.net.iter().copied().collect());
        assert_eq!(reason(&r, &n), "No connection");
    }

    #[test]
    fn a_router_that_never_answers_is_not_blamed() {
        // many routers ignore pings: only blame the router if it answered at some point
        let silent = [None; 6];
        assert_eq!(reason(&silent, &[Some(14), Some(14), Some(14), Some(14), None, None]), "The internet doesn't answer");
        assert_eq!(reason(&silent, &[Some(14), None, Some(14), Some(14), Some(14), Some(14)]), "The internet is slow right now");
    }

    #[test]
    fn snapshots() {
        let mut data = crate::widgets::Data::default();
        for (i, ms) in [14, 15, 13, 18, 14, 22, 16, 15, 14, 13, 41, 15, 14, 16, 15, 14].iter().enumerate() {
            data.ping.push(Some(Some(2)), if i == 9 { None } else { Some(*ms) });
        }
        for _ in 0..6 { data.ping.push(Some(Some(2)), Some(15)); }
        for (w, h, name) in [(4, 2, "internet-4x2"), (2, 2, "internet-2x2")] {
            let mut c = crate::snapshot::cfg(crate::config::Kind::Internet, w, h);
            let (iw, ih, img) = crate::snapshot::widget(&mut c, &mut data);
            crate::snapshot::save(name, iw, ih, &img);
        }
        data.ping.push(Some(Some(2)), None);
        data.ping.push(Some(Some(2)), None);
        let mut c = crate::snapshot::cfg(crate::config::Kind::Internet, 4, 2);
        let (iw, ih, img) = crate::snapshot::widget(&mut c, &mut data);
        crate::snapshot::save("internet-offline-4x2", iw, ih, &img);
    }

    #[test]
    fn loss_in_percent() {
        assert_eq!(loss(&[Some(1), None, Some(1), None]), 50);
        assert_eq!(loss(&[None, None, None]), 100);
        assert_eq!(loss(&[]), 0);
        assert_eq!(loss(&[Some(1), Some(2), None]), 33);
    }
}
