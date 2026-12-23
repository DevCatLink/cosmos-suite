//! Protocol messages from the laptop, commands from the UI/Java, and the outgoing-file pump.
//! Child module of `core` (uses Core's private fields).

use super::*;
use galaxy_link_proto::pair::{ct_eq, proof, PairInfo, TrustedPeer};
use galaxy_link_proto::transfer::resume_key;
use galaxy_link_proto::{Event, Msg};

impl Core {
    // ============================================================== handshake / pairing

    pub(super) fn on_handshake(&mut self) {
        let my_fp = self.my_fp.clone();
        let paired_fp = self.paired().map(|p| p.fp.clone());
        let trusted = |fp: &str| self.trust.by_fp(fp).is_some();
        let Some(l) = self.link.as_mut() else { return };
        let Some(peer_fp) = l.peer_fp() else { return };
        let is_server = matches!(l.tls, rustls::Connection::Server(_));
        if is_server {
            // Laptop connected to our hotspot listener: only the paired laptop may talk to us.
            if !trusted(&peer_fp) {
                l.send(&Msg::PairFail { reason: "This laptop isn't paired with this phone".into() }, &[]);
                let _ = l.flush();
                if let Some(mut l) = self.link.take() { l.close(); }
                return;
            }
            l.phase = Phase::AwaitHello;
        } else if let Some((code, laptop_id)) = l.pair.clone() {
            let p = proof(&code, &peer_fp, &my_fp, "phone");
            l.send(&Msg::PairReq { id: self.my_id.clone(), name: self.settings.device_name.clone(), model: self.model.clone(), proof: p }, &[]);
            l.phase = Phase::PairSent { code, laptop_id };
            self.trace(&format!("pairing request sent (laptop key {})", galaxy_link_proto::pair::short_fp(&peer_fp)));
            self.pair_progress("Waiting for the laptop to confirm…");
            self.pair_deadline = Some(Instant::now() + PAIR_ANSWER);
            return;
        } else {
            // The verifier already pinned the certificate; double-check against the trust store.
            if paired_fp.as_deref().map(|f| f.eq_ignore_ascii_case(&peer_fp)) != Some(true) {
                if let Some(mut l) = self.link.take() { l.close(); }
                return;
            }
            l.phase = Phase::AwaitHello;
        }
        self.send_hello();
    }

    fn send_hello(&mut self) {
        let (battery, charging) = match self.battery { Some((p, c)) if self.settings.battery => (Some(p), Some(c)), _ => (None, None) };
        let hello = Msg::Hello { name: self.settings.device_name.clone(), model: self.model.clone(), battery, charging, app_v: self.app_v.clone() };
        if let Some(l) = self.link.as_mut() { l.send(&hello, &[]); }
    }

    fn on_pair_ok(&mut self, id: String, name: String, laptop_proof: String) {
        let Some(l) = self.link.as_mut() else { return };
        let Phase::PairSent { code, .. } = l.phase.clone() else { return };
        let Some(laptop_fp) = l.peer_fp() else { return };
        if !ct_eq(&proof(&code, &laptop_fp, &self.my_fp, "laptop"), &laptop_proof) {
            if let Some(mut l) = self.link.take() { l.close(); }
            self.pair_req = None;
            self.pair_fail("The laptop's answer didn't match the code. Try again with the code on screen now.");
            return self.status();
        }
        l.phase = Phase::AwaitHello;
        self.link_deadline = Some(Instant::now() + LINK_SETUP);
        let addr = l.addr.to_string();
        self.pair_status = None;
        self.pair_deadline = None;
        self.trace(&format!("paired with {name}"));
        // One laptop at a time: pairing a new one replaces the old trust.
        self.trust.peers.clear();
        self.trust.trust(TrustedPeer { id: id.clone(), name: name.clone(), model: String::new(), fp: laptop_fp, paired_ms: now_ms() });
        self.store.save_trust(&self.trust);
        self.extra = PeerExtra { last_addr: addr, model: String::new() };
        self.store.save_peer_extra(&self.extra);
        self.cal_sent.clear();
        self.store.save_cal_sent(&self.cal_sent);
        self.peer = Some(Peer { id, name: name.clone(), ..Default::default() });
        self.pair_req = None;
        self.found.clear();
        self.msg(&format!("Paired with {name}"));
        self.push_settings_to_java();
        self.send_hello();
        self.status();
    }

    // ============================================================== laptop -> phone

    pub(super) fn on_frame(&mut self, msg: Msg, payload: Vec<u8>) {
        let phase = self.link.as_ref().map(|l| l.phase.clone());
        match (phase, msg) {
            (Some(Phase::PairSent { .. }), Msg::PairOk { id, name, proof }) => self.on_pair_ok(id, name, proof),
            (Some(Phase::PairSent { .. }), Msg::PairFail { reason }) | (_, Msg::PairFail { reason }) => {
                if let Some(mut l) = self.link.take() { l.close(); }
                self.trace(&format!("laptop refused: {reason}"));
                if self.pair_req.take().is_some() {
                    let text = if reason.to_lowercase().contains("code") { "Laptop rejected the code. Check the 6 digits and try again.".to_string() }
                               else { format!("Laptop refused: {reason}") };
                    self.pair_fail(&text);
                } else {
                    self.msg(&format!("Laptop refused the connection: {reason}"));
                }
                self.status();
            }
            (Some(Phase::PairSent { .. }), _) => {} // nothing else is valid before pair_ok
            (_, Msg::Hello { name, model, battery, charging, .. }) => self.on_hello(name, model, battery, charging),
            (_, m) => self.on_message(m, payload),
        }
    }

    fn on_hello(&mut self, name: String, model: String, battery: Option<u8>, charging: Option<bool>) {
        let Some(l) = self.link.as_mut() else { return };
        l.phase = Phase::Ready;
        self.link_deadline = None;
        self.got_hello = true;
        let wifi = l.transport == Transport::Wifi;
        let addr = l.addr.to_string();
        if let Some(p) = self.trust.peers.last_mut() {
            if p.name != name || p.model != model {
                p.name = name.clone();
                p.model = model.clone();
                self.store.save_trust(&self.trust);
            }
        }
        if wifi && self.extra.last_addr != addr {
            self.extra.last_addr = addr;
            self.store.save_peer_extra(&self.extra);
        }
        let id = self.paired().map(|p| p.id.clone()).unwrap_or_default();
        self.trace(&format!("connected to {name}"));
        self.peer = Some(Peer { id, name, model, battery, charging });
        self.fails = 0;
        self.retry_at = None;
        self.discover_until = None;
        self.notifs.reset();
        log_info!("link ready");
        // Resume transfers that were interrupted and send the current media state.
        self.update_wakelock();
        if let (Some(m), true) = (self.media.clone(), self.settings.media && !self.power_save) {
            let (msg, art) = m.msg(true);
            if let Some(l) = self.ready_link() { l.send(&msg, &art); }
        }
        self.status();
    }

    fn on_message(&mut self, m: Msg, payload: Vec<u8>) {
        match m {
            Msg::Ping => self.reply(Msg::Pong),
            Msg::Pong | Msg::Unknown | Msg::Hello { .. } | Msg::PairReq { .. } | Msg::PairOk { .. } | Msg::PairFail { .. } => {}
            Msg::Error { msg } => self.msg(&format!("Laptop: {msg}")),
            Msg::Unpair => {
                if let Some(mut l) = self.take_link() { l.close(); }
                self.forget_laptop();
                self.msg("The laptop removed this phone. Pair again to reconnect.");
            }
            Msg::Battery { percent, charging } => {
                if let Some(p) = &mut self.peer { p.battery = Some(percent); p.charging = Some(charging); }
            }
            Msg::Clip { text } => {
                // Clipboard updates pause in power saving.
                if self.settings.clip_sync && !self.power_save { jvm::tell("clip_set", json!({ "text": text })); }
            }
            Msg::ClipImg { .. } => {}
            Msg::Url { href } => {
                if href.starts_with("http://") || href.starts_with("https://") { jvm::tell("open_url", json!({ "href": href })); }
            }
            Msg::FindPhone { stop } => { self.ringing = !stop; jvm::tell("ring", json!({ "on": !stop })); }
            Msg::Media { title, artist, playing, .. } => {
                self.laptop_media = (!title.is_empty() || playing).then_some(NowPlaying { title, artist, playing });
            }
            Msg::MediaCmd { cmd } => {
                if self.settings.media {
                    let c = serde_json::to_value(cmd).unwrap_or_default();
                    jvm::tell("media_cmd", json!({ "cmd": c }));
                }
            }
            // 1.4: the player's own buttons, seeking, and app icons the laptop lacks
            Msg::MediaAction { action } => if self.settings.media { jvm::tell("media_custom", json!({ "action": action })) },
            Msg::MediaSeek { pos_ms } => if self.settings.media { jvm::tell("media_seek", json!({ "pos_ms": pos_ms })) },
            Msg::AppIconReq { keys } => {
                let icons = self.notifs.icons_for(&keys);
                if let Some(l) = self.ready_link() { for (m, png) in icons { l.send(&m, &png); } }
            }
            Msg::AppIcon { .. } => {}
            Msg::NotifAction { key, action, reply_text } => jvm::tell("notif_action", json!({ "key": key, "action": action, "reply_text": reply_text })),
            Msg::NotifDismiss { key } => jvm::tell("notif_dismiss", json!({ "key": key })),
            Msg::Notif { .. } => {} // laptop -> phone notifications are not a feature
            Msg::Listing { path, entries } => {
                let entries = entries.into_iter().map(|e| DirEntry { name: e.name, dir: e.dir, size: e.size, mtime_ms: e.mtime_ms }).collect();
                self.listing = Some(Listing { path, entries, loading: false });
            }
            Msg::Browse { .. } | Msg::Get { .. } => self.reply(Msg::Error { msg: "The phone doesn't share folders".into() }),
            Msg::FileOffer { id, name, size, mime } => self.on_offer(id, name, size, mime),
            Msg::FileData { id, offset, .. } => self.on_data(&id, offset, &payload),
            Msg::FileDone { id, sha256 } => self.on_done(&id, &sha256),
            Msg::FileAccept { id, offset } => self.on_accept(&id, offset),
            Msg::FileOk { id } => self.finish_out(&id, TState::Done, None),
            Msg::FileReject { id, reason } => {
                if self.ins.iter().any(|i| i.xfer.id == id) { self.end_in(&id, TState::Failed, reason); }
                else if let Some(o) = self.outs.iter_mut().find(|o| o.xfer.id == id && !o.retried
                        && reason.as_deref().is_some_and(|r| r.contains("checksum"))) {
                    o.restart(); // protocol rule: a checksum rejection restarts the file once
                } else { self.finish_out(&id, TState::Failed, Some(reason.unwrap_or_else(|| "Declined by the laptop".into()))); }
            }
            Msg::FileCancel { id } => {
                if self.ins.iter().any(|i| i.xfer.id == id) { self.end_in(&id, TState::Cancelled, None); }
                else { self.finish_out(&id, TState::Cancelled, None); }
            }
            Msg::CalSync { since_ms } => self.cal_sync(since_ms.is_none()),
            Msg::CalCreate { req, event } => self.cal_write(req, "create", Some(event), None),
            Msg::CalUpdate { req, event } => self.cal_write(req, "update", Some(event), None),
            Msg::CalDelete { req, id } => self.cal_write(req, "delete", None, Some(id)),
            Msg::CalData { .. } | Msg::CalChanged | Msg::CalAck { .. } => {}
            // ---- Cosmos Relay (relay server)
            Msg::RelayOffer { laptop_id, laptop_pk, laptop_name, url, lan, lan_fp } => {
                if let Some(keys) = self.relay.on_offer(laptop_id, laptop_pk, laptop_name, url, lan, lan_fp, &self.settings) { self.reply(keys); }
                self.ui_dirty = true;
            }
            Msg::RelayReady { ok, error } => {
                self.trace(&format!("relay server: {}", if ok { "ready".to_string() } else { error.clone().unwrap_or_default() }));
                self.relay.on_ready(ok, error, &self.settings);
                self.ui_dirty = true;
            }
            Msg::RelayOff => { self.relay.on_off(&self.settings); self.ui_dirty = true; }
            Msg::RelayKeys { .. } => {} // laptop -> phone only
        }
    }

    // ============================================================== Cosmos Relay (relay server)

    pub(super) fn on_relay(&mut self, e: crate::relay::RelayEv) {
        if let Some(t) = self.relay.on_event(e, &self.settings) { self.progress(&t, true); }
        self.ui_dirty = true;
    }

    /// The laptop didn't connect within RELAY_FALLBACK: send waiting files via the relay server.
    pub(super) fn relay_fallback(&mut self) {
        if self.connected() || !self.relay.usable(&self.settings) { return; }
        let (wait, keep): (Vec<Out>, Vec<Out>) = std::mem::take(&mut self.outs).into_iter().partition(|o| o.state == TState::Waiting && !o.offered);
        self.outs = keep;
        if wait.is_empty() { return; }
        let n = wait.len();
        for o in wait {
            let Out { file, xfer, .. } = o;
            self.relay.queue(file, xfer.id.clone(), xfer.name.clone(), xfer.size, xfer.mime.clone(), &self.settings);
        }
        self.trace(&format!("laptop not reachable: {n} file(s) go via the relay server"));
        self.msg(&format!("Laptop not nearby · sending {n} file{} via your relay server", if n == 1 { "" } else { "s" }));
        self.update_wakelock();
    }

    fn reply(&mut self, m: Msg) { if let Some(l) = self.link.as_mut() { l.send(&m, &[]); } }

    fn forget_laptop(&mut self) {
        self.trust.peers.clear();
        self.store.save_trust(&self.trust);
        self.extra = PeerExtra::default();
        self.store.save_peer_extra(&self.extra);
        self.cal_sent.clear();
        self.store.save_cal_sent(&self.cal_sent);
        self.peer = None;
        self.retry_at = None;
        self.fails = 0;
        for o in &mut self.outs { o.state = TState::Cancelled; }
        let outs: Vec<Transfer> = self.outs.drain(..).map(|o| o.view()).collect();
        for t in outs { self.remember(t); }
        self.push_settings_to_java();
        self.update_wakelock();
        self.status();
    }

    // ============================================================== incoming files

    fn on_offer(&mut self, id: String, name: String, size: u64, mime: String) {
        let Some(fp) = self.link.as_ref().and_then(|l| l.peer_fp()) else { return };
        // Strip any path the sender put into the name.
        let name = name.rsplit(['/', '\\']).next().unwrap_or("file").trim().to_string();
        let name = if name.is_empty() || name == "." || name == ".." { "file".to_string() } else { name };
        let mut key = resume_key(&fp, &name, size);
        // two files with the same name and size at once must not share one item
        if self.ins.iter().any(|i| i.key == key) { key = format!("{key}-{id}"); }
        let partial = self.partials.get(&key).map(|p| p.uri.clone());
        let r = jvm::call("incoming_open", &json!({ "name": name, "mime": mime, "uri": partial }));
        let (Some(fd), Some(uri)) = (r["fd"].as_i64(), r["uri"].as_str()) else {
            self.reply(Msg::FileReject { id, reason: Some("Phone storage unavailable".into()) });
            return;
        };
        let have = r["len"].as_u64();
        match In::new(&id, &name, size, fd as i32, have.unwrap_or(0), uri.to_string(), key.clone(), &mime) {
            Ok(inc) => {
                self.partials.insert(key, Partial { uri: uri.to_string(), name: name.clone() });
                self.store.save_partials(&self.partials);
                let accept = inc.xfer.accept_msg();
                self.ins.push(inc);
                self.reply(accept);
                self.update_wakelock();
            }
            Err(e) => self.reply(Msg::FileReject { id, reason: Some(e) }),
        }
    }

    fn on_data(&mut self, id: &str, offset: u64, data: &[u8]) {
        let Some(i) = self.ins.iter_mut().find(|i| i.xfer.id == id) else { return };
        if let Err(e) = i.data(offset, data) {
            self.reply(Msg::FileCancel { id: id.to_string() });
            return self.end_in(id, TState::Failed, Some(e));
        }
        let v = i.view();
        self.progress(&v, false);
    }

    fn on_done(&mut self, id: &str, sha: &str) {
        let Some(i) = self.ins.iter_mut().find(|i| i.xfer.id == id) else { return };
        match i.finish(sha) {
            Ok(()) => {
                self.reply(Msg::FileOk { id: id.to_string() });
                self.end_in(id, TState::Done, None);
            }
            Err(e) => {
                self.reply(Msg::FileReject { id: id.to_string(), reason: Some(e.clone()) });
                self.end_in(id, TState::Failed, Some(e));
            }
        }
    }

    /// Close an incoming transfer. Done -> publish the MediaStore item; failed/cancelled -> delete it.
    fn end_in(&mut self, id: &str, st: TState, err: Option<String>) {
        let Some(pos) = self.ins.iter().position(|i| i.xfer.id == id) else { return };
        let mut i = self.ins.remove(pos);
        i.state = st;
        i.error = err;
        self.partials.remove(&i.key);
        self.store.save_partials(&self.partials);
        let v = i.view();
        let uri = i.uri.clone();
        drop(i); // close the fd before MediaStore publishes or deletes the item
        jvm::tell("incoming_finish", json!({ "uri": uri, "ok": st == TState::Done }));
        self.remember(v);
        self.update_wakelock();
    }

    // ============================================================== outgoing files

    fn on_accept(&mut self, id: &str, offset: u64) {
        let Some(o) = self.outs.iter_mut().find(|o| o.xfer.id == id) else { return };
        if let Err(e) = o.accept(offset) {
            self.reply(Msg::FileCancel { id: id.to_string() });
            return self.finish_out(id, TState::Failed, Some(e));
        }
        self.update_wakelock();
    }

    fn finish_out(&mut self, id: &str, st: TState, err: Option<String>) {
        let Some(pos) = self.outs.iter().position(|o| o.xfer.id == id) else { return };
        let mut o = self.outs.remove(pos);
        o.state = st;
        o.error = err;
        let v = o.view();
        self.remember(v);
        self.update_wakelock();
    }

    /// Offer the next queued file and queue chunks up to the high-water mark (one file at a time).
    /// Returns true if anything was queued (the loop then flushes and pumps again).
    pub(super) fn pump_outgoing(&mut self) -> bool {
        if !self.connected() { return false; }
        if !self.outs.iter().any(|o| o.offered) {
            if let Some(o) = self.outs.iter_mut().find(|o| o.state == TState::Waiting) {
                o.offered = true;
                let offer = o.xfer.offer();
                self.reply(offer);
                return true;
            }
            return false;
        }
        let mut queued = false;
        loop {
            let Some(l) = self.link.as_ref() else { return queued };
            if l.queued() >= OUT_HIGH_WATER { return queued; }
            let Some(o) = self.outs.iter_mut().find(|o| o.accepted && o.state == TState::Active) else { return queued };
            match o.next_chunk() {
                Ok(Some((m, data))) => {
                    let v = o.view();
                    if let Some(l) = self.link.as_mut() { l.send(&m, &data); }
                    self.progress(&v, false);
                    self.ui_dirty = true;
                    queued = true;
                }
                Ok(None) => {
                    let done = o.xfer.done_msg();
                    o.accepted = false; // wait for file_ok
                    self.reply(done);
                    return true;
                }
                Err(e) => {
                    let id = o.xfer.id.clone();
                    self.reply(Msg::FileCancel { id: id.clone() });
                    self.finish_out(&id, TState::Failed, Some(e));
                    return true;
                }
            }
        }
    }

    // ============================================================== calendar

    fn cal_sync(&mut self, full: bool) {
        if !self.settings.cal_sync {
            // nothing any more: whatever the laptop still has is deleted there
            let data = crate::cal::diff(vec![], vec![], &mut self.cal_sent, full, now_ms());
            self.store.save_cal_sent(&self.cal_sent);
            return self.reply(data);
        }
        let r = jvm::call("cal_query", &json!({ "ids": self.settings.cal_ids }));
        let all: Vec<galaxy_link_proto::Calendar> = serde_json::from_value(r["calendars"].clone()).unwrap_or_default();
        let events: Vec<Event> = serde_json::from_value(r["events"].clone()).unwrap_or_default();
        self.set_calendars(&all);
        let synced: Vec<_> = all.into_iter().filter(|c| self.settings.cal_ids.contains(&c.id)).collect();
        let events = events.into_iter().filter(|e| self.settings.cal_ids.contains(&e.cal_id)).collect();
        let data = crate::cal::diff(synced, events, &mut self.cal_sent, full, now_ms());
        self.store.save_cal_sent(&self.cal_sent);
        self.reply(data);
    }

    fn set_calendars(&mut self, all: &[galaxy_link_proto::Calendar]) {
        self.calendars = all.iter().map(|c| CalEntry {
            id: c.id.clone(), name: c.name.clone(), account: c.account.clone(), account_type: c.account_type.clone(),
            color: c.color, writable: c.writable, synced: false,
        }).collect();
        self.ui_dirty = true;
    }

    fn cal_write(&mut self, req: String, op: &str, event: Option<Event>, id: Option<String>) {
        let ack = |ok: bool, id: String, error: Option<String>| Msg::CalAck { req: req.clone(), id, ok, error };
        if !self.settings.cal_sync { return self.reply(ack(false, String::new(), Some("Calendar sync is off on the phone".into()))); }
        let cal_id = event.as_ref().map(|e| e.cal_id.clone());
        if let Some(c) = &cal_id {
            if !self.settings.cal_ids.contains(c) { return self.reply(ack(false, String::new(), Some("That calendar doesn't sync".into()))); }
        }
        let r = jvm::call("cal_write", &json!({ "op": op, "event": event, "id": id }));
        let ok = r["ok"].as_bool().unwrap_or(false);
        let id = r["id"].as_str().unwrap_or_default().to_string();
        let err = r["error"].as_str().map(str::to_owned).or_else(|| (!ok).then(|| "Calendar write failed".to_string()));
        self.reply(ack(ok, id, err));
    }

    // ============================================================== commands (UI + Java)

    pub(super) fn on_cmd(&mut self, c: Cmd) {
        match c {
            Cmd::PairQr { url } => match PairInfo::parse(url.trim()) {
                Some(p) => self.begin_pair(p.host, p.code, p.id, Some(p.fp)),
                None => self.pair_fail("That QR code isn't a Cosmos Link pairing code"),
            },
            Cmd::PairCode { host, id, code } => {
                if code.len() == 6 && code.bytes().all(|b| b.is_ascii_digit()) { self.begin_pair(host, code, id, None); }
                else { self.msg("The code has 6 digits"); }
            }
            Cmd::PairDismiss => { self.pair_status = None; self.ui_dirty = true; }
            Cmd::Discover => { self.found.clear(); self.trace("searching for laptops (mDNS)"); self.start_discovery(); }
            Cmd::Unpair => {
                if let Some(mut l) = self.take_link() { l.send(&Msg::Unpair, &[]); let _ = l.flush(); l.close(); }
                self.forget_laptop();
                self.msg("Unpaired");
            }
            Cmd::SetSettings { settings } => self.set_settings(settings),
            Cmd::SendClip { text } => {
                if text.is_empty() { return self.msg("The clipboard is empty"); }
                match self.ready_link() {
                    Some(l) => { l.send(&Msg::Clip { text }, &[]); self.msg("Clipboard sent"); }
                    None => self.msg("Not connected to the laptop"),
                }
            }
            Cmd::FindLaptop => match self.ready_link() {
                // `find_phone` means "ring the device that receives it" in both directions.
                Some(l) => { l.send(&Msg::FindPhone { stop: false }, &[]); self.msg("Your laptop is ringing"); }
                None => self.msg("Not connected to the laptop"),
            },
            Cmd::Browse { path } => {
                self.listing = Some(Listing { path: path.clone(), entries: vec![], loading: true });
                self.reply(Msg::Browse { path });
            }
            Cmd::Get { path } => { self.reply(Msg::Get { path }); self.msg("Downloading…"); }
            Cmd::Cancel { id } => {
                if self.ins.iter().any(|i| i.xfer.id == id) {
                    self.reply(Msg::FileCancel { id: id.clone() });
                    self.end_in(&id, TState::Cancelled, None);
                } else if self.outs.iter().any(|o| o.xfer.id == id) {
                    self.reply(Msg::FileCancel { id: id.clone() });
                    self.finish_out(&id, TState::Cancelled, None);
                } else {
                    self.relay.cancel(&id, &self.settings);
                }
            }
            Cmd::ClearTransfers => { self.history.clear(); self.relay.clear_finished(); self.ui_dirty = true; }
            Cmd::MediaCmd { cmd } => {
                let cmd = match cmd.as_str() { "play" => galaxy_link_proto::MediaCmd::Play, "pause" => galaxy_link_proto::MediaCmd::Pause,
                                               "next" => galaxy_link_proto::MediaCmd::Next, _ => galaxy_link_proto::MediaCmd::Prev };
                if let Some(l) = self.ready_link() { l.send(&Msg::MediaCmd { cmd }, &[]); }
            }
            Cmd::RingStop => { self.ringing = false; jvm::tell("ring", json!({ "on": false })); self.ui_dirty = true; }
            Cmd::Net { wifi, hotspot_ip } => self.on_net(wifi, hotspot_ip),
            Cmd::Found { host, port, id, name } => self.on_found(host, port, id, name),
            Cmd::DiscoveryDone => self.discovery_done(),
            Cmd::SendFiles { files } => {
                let n = files.len();
                for f in files {
                    let id = galaxy_link_proto::pair::gen_uuid();
                    self.outs.push(Out::new(&id, f.fd, &f.name, f.size, &f.mime));
                }
                let name = self.peer.as_ref().map(|p| p.name.clone()).unwrap_or_else(|| "laptop".into());
                self.msg(&if self.connected() { format!("Sending {n} file(s) to {name}") } else { format!("{n} file(s) will be sent when {name} connects") });
                // Not connected: give the direct link ~5 s, then use the relay server (if set up).
                if !self.connected() && self.relay.usable(&self.settings) { self.relay_fallback_at = Some(Instant::now() + RELAY_FALLBACK); }
                self.wake_up_link();
                self.update_wakelock();
            }
            Cmd::SendUrl { href } => match self.ready_link() {
                Some(l) => { l.send(&Msg::Url { href }, &[]); self.msg("Opened on your laptop"); }
                None => self.msg("Not connected to the laptop"),
            },
            Cmd::Battery { percent, charging } => {
                let changed = self.battery != Some((percent, charging));
                self.battery = Some((percent, charging));
                if changed && self.settings.battery && !self.power_save {
                    if let Some(l) = self.ready_link() { l.send(&Msg::Battery { percent, charging }, &[]); }
                }
            }
            Cmd::PowerSave { on } => { self.power_save = on; self.ui_dirty = true; }
            Cmd::Media { title, artist, playing, app, album, pos_ms, dur_ms, actions, label, icon_key, art_b64, art_id } => {
                let prev = self.media.clone();
                // the cover is decoded only when its id changed
                let art = match (&prev, &art_id) {
                    (Some(p), Some(id)) if p.art_id.as_ref() == Some(id) => p.art.clone(),
                    _ => art_b64.as_deref().and_then(crate::engine::b64_decode).filter(|b| b.len() <= 512 * 1024).map(std::sync::Arc::new),
                };
                let m = crate::engine::MediaNow {
                    title, artist, playing, app, album, pos_ms, dur_ms, at: pos_ms.map(|_| Instant::now()),
                    actions: actions.into_iter().map(|a| (a.id, a.title)).collect(), label, icon_key, art_id: art.as_ref().and(art_id), art,
                };
                // only on change (the running position doesn't count): keeps the radio quiet
                if prev.as_ref().is_some_and(|p| p.same_as(&m)) { return; }
                let new_art = prev.as_ref().map(|p| p.art_id.clone()) != Some(m.art_id.clone());
                self.media = Some(m.clone());
                if self.settings.media && !self.power_save {
                    let (msg, art) = m.msg(new_art);
                    if let Some(l) = self.ready_link() { l.send(&msg, &art); }
                }
            }
            Cmd::AppIcon { key, pkg, label, b64 } => {
                if let Some(png) = crate::engine::b64_decode(&b64).filter(|b| b.len() <= 256 * 1024) { self.notifs.keep_icon(&key, &pkg, &label, png); }
            }
            Cmd::NotifRemoved { key } => if self.connected() && self.settings.notif_fwd { self.notifs.removed(&key) },
            Cmd::CalDirty => if self.settings.cal_sync { self.cal_due = Some(Instant::now() + crate::cal::DEBOUNCE) },
            Cmd::Calendars { calendars } => { self.calendars = calendars; self.ui_dirty = true; }
            Cmd::Apps { apps } => { self.apps = apps; self.store.save_apps(&self.apps); self.ui_dirty = true; }
            Cmd::RelaySync { job } => { self.relay.kick(job, &self.settings); self.ui_dirty = true; }
            Cmd::RelayStop => self.relay.stop(),
            Cmd::Shutdown => { self.quit = true; QUITTING.store(true, Ordering::Release); }
        }
    }

    fn begin_pair(&mut self, host: String, code: String, laptop_id: String, pin: Option<String>) {
        if let Some(mut l) = self.take_link() { l.close(); }
        self.connecting = None;
        self.trace(&format!("pairing with {host} ({})", if pin.is_some() { "QR code" } else { "typed code" }));
        self.pair_req = Some(PairReq { host, code, laptop_id, pin });
        self.stopping = false;
        self.try_connect();
        self.status();
    }

    /// Something to send while the link is down: look for the laptop now.
    fn wake_up_link(&mut self) {
        if self.link.is_none() && self.connecting.is_none() && self.discover_until.is_none() {
            self.retry_at = None;
            self.tried_last = false;
            self.try_connect();
        }
    }

    fn set_settings(&mut self, mut s: Settings) {
        if s.device_name.trim().is_empty() { s.device_name = self.name.clone(); }
        let cal_turned_on = s.cal_sync && !self.settings.cal_sync;
        let relay_turned_on = s.relay && !self.settings.relay;
        let relay_changed = s.relay != self.settings.relay || s.relay_mobile != self.settings.relay_mobile;
        let cal_changed = s.cal_ids != self.settings.cal_ids || s.cal_sync != self.settings.cal_sync;
        self.settings = s;
        self.store.save_settings(&self.settings);
        self.push_settings_to_java();
        if cal_turned_on || (self.settings.cal_sync && self.calendars.is_empty()) {
            let r = jvm::call("cal_query", &json!({ "ids": [] }));
            let all: Vec<galaxy_link_proto::Calendar> = serde_json::from_value(r["calendars"].clone()).unwrap_or_default();
            self.set_calendars(&all);
        }
        if cal_changed && self.connected() { self.cal_due = Some(Instant::now()); }
        if self.settings.keep_doze { self.idle_since = None; }
        if relay_turned_on {
            // Send our keys now if the laptop is connected; otherwise at the next relay_offer.
            if let Some(k) = self.relay.configured().then(|| self.relay.keys_msg()).flatten() { if let Some(l) = self.ready_link() { l.send(&k, &[]); } }
        }
        if relay_changed { self.relay.schedule(&self.settings); self.relay.kick(false, &self.settings); }
        self.ui_dirty = true;
    }

    fn on_net(&mut self, wifi: bool, hotspot_ip: Option<String>) {
        let wifi_changed = wifi != self.wifi;
        self.wifi = wifi;
        let cur = self.hotspot.as_ref().map(|(ip, _)| ip.clone());
        if cur != hotspot_ip {
            self.hotspot = None;
            if let Some(ip) = hotspot_ip.as_deref().and_then(|ip| ip.parse::<std::net::IpAddr>().ok()) {
                // Same port and TLS pinning as the laptop's listener; only this interface.
                match TcpListener::bind(SocketAddr::new(ip, galaxy_link_proto::DEFAULT_PORT)) {
                    Ok(l) => { let _ = l.set_nonblocking(true); log_info!("listening on hotspot {ip}"); self.hotspot = Some((ip.to_string(), l)); }
                    Err(e) => log_warn!("hotspot listen {ip}: {e}"),
                }
            }
        }
        if !self.has_net() {
            // No Wi-Fi and no hotspot: no connection attempts at all.
            self.connecting = None;
            self.retry_at = None;
            self.discover_until = None;
        } else if wifi_changed && wifi {
            // Files waiting for Wi-Fi to go to the relay server.
            if self.relay.pending_uploads() { self.relay.kick(false, &self.settings); }
            // A (new) Wi-Fi network: fresh start of the reconnect schedule.
            self.fails = 0;
            self.retry_at = None;
            self.tried_last = false;
            self.stopping = false;
            self.try_connect();
        }
        self.status();
    }

    fn on_found(&mut self, host: String, port: u16, id: String, name: String) {
        let addr = if host.contains(':') { format!("[{host}]:{port}") } else { format!("{host}:{port}") };
        if !self.found.iter().any(|f| f.id == id) { self.found.push(Found { id: id.clone(), name, host: addr.clone() }); }
        self.ui_dirty = true;
        let ours = self.paired().is_some_and(|p| p.id == id);
        if ours && self.link.is_none() && self.connecting.is_none() && self.pair_req.is_none() {
            if let Ok(a) = addr.parse::<SocketAddr>() {
                self.discover_until = None;
                self.from_mdns = true;
                self.start_connect(a);
            }
        }
    }

    // ============================================================== notifications

    pub(super) fn on_notif(&mut self, n: NotifIn, icon: Option<Vec<u8>>) {
        // Remember the app for the per-app list in Settings (bounded).
        if !self.apps.iter().any(|(p, _)| *p == n.pkg) {
            self.apps.push((n.pkg.clone(), n.app.clone()));
            self.apps.sort_by(|a, b| a.1.to_lowercase().cmp(&b.1.to_lowercase()));
            self.apps.truncate(300);
            self.store.save_apps(&self.apps);
            self.ui_dirty = true;
        }
        if !self.settings.notif_fwd || !self.connected() || !crate::notif::forwarded(&self.settings, &n.pkg) { return; }
        let mut n = n;
        if crate::notif::looks_like_code(&n.title, &n.text) {
            n.text = "Verification code hidden on the phone".into();
            n.actions.clear();
        }
        self.notifs.posted(n, icon);
    }
}
