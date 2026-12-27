//! Settings: an internal page (our own HTML, never claude.ai) shown over the content area.
//! It talks to the app with JSON web messages; colours come from the suite palette in each state message.
use serde_json::{Value, json};

use crate::app::App;
use crate::config;
use crate::helper;
use crate::theme::{self, ACCOUNT_COLORS, Backdrop, PALETTE_NAMES, hex};
use crate::util;

impl App {
    pub fn push_settings_state(&self) {
        let Some(w) = &self.page_web else { return };
        if self.page != crate::app::Page::Settings { return; }
        let p = self.theme.pal();
        let accounts: Vec<Value> = self.st.accounts.iter().map(|a| json!({
            "id": a.id, "name": a.name, "color": hex(a.color),
            "tabs": self.tabs.iter().filter(|t| t.account == a.id).count(),
        })).collect();
        let s = &self.st.prefs;
        let state = json!({
            "t": "state",
            "version": env!("CARGO_PKG_VERSION"),
            "accounts": accounts,
            "colors": ACCOUNT_COLORS.iter().map(|c| hex(*c)).collect::<Vec<_>>(),
            "prefs": { "zoom": s.zoom_pct, "scheme": s.page_scheme, "restore": s.restore_tabs, "sleep": s.sleep_secs, "memory": s.memory_mode, "discard": s.discard_secs, "domains": s.extra_domains.join("\n") },
            "autostart": config::autostart_enabled(),
            "helper": helper_state(),
            "engineRestart": self.engine_restart_needed(),
            "theme": { "backdrop": self.theme.backdrop.name(), "palette": self.theme.palette },
            "palettes": PALETTE_NAMES,
            "pal": palette(p),
            "dataDir": util::data_dir().to_string_lossy(),
            "batterySaver": util::battery_saver_on(),
            "update": self.upd.state_json(),
        });
        crate::web::post_json(w, &state.to_string());
    }

    pub fn settings_msg(&mut self, v: &Value) {
        let t = v.get("t").and_then(|x| x.as_str()).unwrap_or("");
        let id = v.get("id").and_then(|x| x.as_u64()).unwrap_or(0);
        let s = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
        match t {
            "ready" => {}
            "addAccount" => { self.add_account(&s("name")); return; } // opens a tab for it; settings closes
            "rename" => {
                let name: String = s("name").trim().chars().take(32).collect();
                if let (false, Some(a)) = (name.is_empty(), self.st.accounts.iter_mut().find(|a| a.id == id)) { a.name = name; }
                self.save_soon();
                self.invalidate();
            }
            "color" => {
                let c = u32::from_str_radix(s("color").trim_start_matches('#'), 16).unwrap_or(ACCOUNT_COLORS[0]);
                if let Some(a) = self.st.accounts.iter_mut().find(|a| a.id == id) { a.color = c; }
                self.save_soon();
                self.invalidate();
            }
            "remove" => self.remove_account(id), // the page asked "are you sure" first
            "openTab" => { self.new_tab(id, config::HOME_URL, true); return; }
            "openData" => util::open_folder(&util::data_dir()),
            "helper" => {
                let mut c = helper::load().unwrap_or_default();
                match s("cmd").as_str() {
                    "on" => { c.enabled = v["value"] == true; helper::apply(&c); }
                    "copilot" => { let to = s("value"); c.copilot_key = to != "off"; c.copilot_asks = to != "write"; helper::apply(&c); }
                    "hotkey" => { c.hotkey = s("value"); helper::apply(&c); }
                    "npu" => { c.npu = v["value"] == true; c.npu_restarted = false; helper::apply(&c); }
                    "open" => if !helper::tell(helper::WM_SHOW) { helper::start("--show"); },
                    "forget" => { helper::tell(helper::WM_FORGET_MODEL); }
                    _ => {} // "look": just the current state
                }
            }
            "restartEngine" => { self.restart_engine(); return; }
            "close" => { self.run_cmd(crate::events::Cmd::Settings); return; }
            "upd" => if self.upd.handle(v) {
                unsafe { let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(Some(self.hwnd), windows::Win32::UI::WindowsAndMessaging::WM_CLOSE, windows::Win32::Foundation::WPARAM(0), windows::Win32::Foundation::LPARAM(0)); }
            },
            "set" => {
                let key = s("key");
                let val = v.get("value").cloned().unwrap_or(Value::Null);
                match key.as_str() {
                    "zoom" => { self.st.prefs.zoom_pct = val.as_u64().unwrap_or(100).clamp(50, 250) as u32; self.apply_prefs_to_tabs(); }
                    "scheme" => { self.st.prefs.page_scheme = val.as_str().unwrap_or("dark").into(); self.apply_prefs_to_tabs(); }
                    "restore" => self.st.prefs.restore_tabs = val.as_bool().unwrap_or(true),
                    "sleep" => { self.st.prefs.sleep_secs = val.as_u64().unwrap_or(30) as u32; self.arm_sleep_timer(); }
                    "memory" => {
                        self.st.prefs.memory_mode = crate::memory::Mode::parse(val.as_str().unwrap_or("lean")).name().into();
                        self.apply_layout(); // runtime part applies at once; flags need an engine restart
                    }
                    "discard" => { self.st.prefs.discard_secs = val.as_u64().unwrap_or(600) as u32; self.arm_sleep_timer(); }
                    "autostart" => config::set_autostart(val.as_bool().unwrap_or(false)),
                    "domains" => {
                        self.st.prefs.extra_domains = val.as_str().unwrap_or("").lines()
                            .map(|l| l.trim().trim_start_matches("https://").trim_end_matches('/').to_ascii_lowercase())
                            .filter(|l| !l.is_empty() && l.contains('.') && !l.contains(['/', ' ']))
                            .collect();
                        crate::policy::set_extra(&self.st.prefs.extra_domains);
                    }
                    "backdrop" | "palette" => {
                        let mut th = self.theme;
                        if key == "backdrop" { th.backdrop = Backdrop::parse(val.as_str().unwrap_or("Solid")); }
                        else { th.palette = (val.as_u64().unwrap_or(2) as usize).min(2); }
                        theme::save_suite(th); // every Cosmos app follows on its next focus
                        self.theme = th;
                        crate::apply_window_theme(self.hwnd, th);
                        self.invalidate();
                    }
                    _ => {}
                }
                self.save_soon();
            }
            _ => return,
        }
        self.push_settings_state();
    }
}

/// What Settings shows about the writing helper (null: it isn't installed).
fn helper_state() -> Value {
    if !helper::installed() { return Value::Null; }
    let (c, st) = (helper::load().unwrap_or_default(), helper::status());
    json!({
        "on": c.enabled, "copilot": if !c.copilot_key { "off" } else if c.copilot_asks { "ask" } else { "write" }, "npu": crate::assist::engine::Place::Npu.files().map(|_| c.npu), "npuRestarted": c.npu_restarted, "hotkey": helper::HOTKEYS[c.hotkey_index()].0, "hotkeys": helper::HOTKEYS.iter().map(|h| h.0).collect::<Vec<_>>(),
        "running": st != 0, "hotkeyOk": st & helper::STATUS_HOTKEY != 0, "model": st & helper::STATUS_MODEL != 0, "loading": st & helper::STATUS_LOADING != 0, "copilotOk": st & helper::STATUS_COPILOT != 0, "copilotSeen": st & helper::STATUS_COPILOT_SEEN != 0, "small": st & helper::STATUS_SMALL != 0,
    })
}

/// The suite's colours for our pages.
pub fn palette(p: &theme::Palette) -> Value {
    json!({ "bg": hex(p.bg), "card": hex(p.card), "item": hex(p.item), "hover": hex(p.hover), "line": hex(p.line),
        "accent": hex(p.accent), "accentText": hex(p.accent_text), "accentBg": hex(p.accent_bg), "onAccent": hex(p.on_accent),
        "text": hex(p.text), "muted": hex(p.muted), "danger": hex(theme::DANGER) })
}

pub const HTML: &str = r##"<!doctype html>
<html><head><meta charset="utf-8"><meta name="color-scheme" content="dark">
<style>
/* One UI 9 dark tokens; the app sends the live palette in every state message (render()). */
:root{--bg:#000;--card:#171717;--item:#1F1F1F;--hover:#2A2A2A;--line:#2E2E2E;--accent:#3E91FF;--accentText:#81B7FF;--accentBg:#1E2D41;--onAccent:#fff;--text:#FAFAFA;--muted:#A6A6AB;--danger:#FF5A52}
*{box-sizing:border-box}
html,body{margin:0;background:var(--bg);color:var(--text);font:15px/1.35 "Segoe UI Variable Text","Segoe UI",sans-serif;-webkit-user-select:none;user-select:none}
header{position:sticky;top:0;z-index:2;background:var(--bg)}
header .bar{max-width:760px;margin:0 auto;padding:16px 24px 8px;display:flex;align-items:center;gap:16px}
h1{font:600 28px "Segoe UI Variable Display","Segoe UI",sans-serif;margin:0;flex:1}
main{max-width:760px;margin:0 auto;padding:0 24px 48px}
h2{font-size:13px;font-weight:600;color:var(--muted);margin:24px 20px 8px}
.card{background:var(--card);border-radius:26px;padding:4px 0;overflow:hidden}
.card+.card{margin-top:12px}
.row{display:flex;align-items:center;gap:16px;min-height:56px;padding:12px 20px}
.row+.row{border-top:1px solid var(--line)}
.grow{flex:1;min-width:0}
.sub{color:var(--muted);font-size:13px;margin-top:2px}
.dot{width:14px;height:14px;border-radius:50%;flex:none}
input[type=text],textarea{background:var(--item);color:var(--text);border:1px solid transparent;border-radius:12px;padding:9px 12px;font:inherit;width:100%;outline:none}
input[type=text]:focus,textarea:focus{border-color:var(--accent)}
textarea{min-height:76px;resize:vertical;font-family:Consolas,monospace;font-size:13px}
button{font:inherit;font-size:14px;border:0;border-radius:999px;min-height:40px;padding:0 18px;background:var(--item);color:var(--text);cursor:pointer;white-space:nowrap}
button:hover{background:var(--hover)}
button:disabled{opacity:.45;cursor:default}
button:focus-visible,.toggle:focus-visible,.sw:focus-visible{outline:2px solid var(--accent);outline-offset:2px}
button.primary{background:var(--accent);color:var(--onAccent);font-weight:600}
button.primary:hover{filter:brightness(1.08)}
button.danger{color:var(--danger)}
button.danger.sure{background:var(--danger);color:#fff}
.seg{display:inline-flex;background:var(--item);border-radius:999px;padding:4px;gap:4px;flex-wrap:wrap;flex:none}
.seg button{background:transparent;min-height:32px;padding:0 14px;font-size:13.5px}
.seg button:hover{background:var(--hover)}
.seg button.on{background:var(--accent);color:var(--onAccent);font-weight:600}
.swatches{display:flex;gap:8px;flex-wrap:wrap;margin-top:8px}
.sw{width:24px;height:24px;border-radius:50%;border:2px solid transparent;cursor:pointer}
.sw.on{border-color:var(--text)}
.toggle{width:48px;height:28px;border-radius:14px;background:var(--hover);position:relative;flex:none;cursor:pointer;transition:background .15s}
.toggle::after{content:"";position:absolute;top:4px;left:4px;width:20px;height:20px;border-radius:50%;background:#fff;transition:left .15s}
.toggle.on{background:var(--accent)}.toggle.on::after{left:24px}
input[type=range]{width:200px;accent-color:var(--accent)}
.acct .name{max-width:260px}
.acct .btns{display:flex;gap:8px;flex:none}
kbd{background:var(--item);border-radius:8px;padding:3px 8px;font:12.5px "Segoe UI",sans-serif;color:var(--accentText);white-space:nowrap}
.keys{display:grid;grid-template-columns:auto 1fr;gap:12px 16px;padding:16px 20px;align-items:center}
details>summary{list-style:none;cursor:pointer;display:flex;align-items:center;gap:16px;min-height:56px;padding:12px 20px}
details>summary::-webkit-details-marker{display:none}
details>summary .chev{color:var(--muted);transition:transform .15s;font-family:"Segoe Fluent Icons"}
details[open]>summary .chev{transform:rotate(180deg)}
details[open]>summary{border-bottom:1px solid var(--line)}
a{color:var(--accentText)}
@media (max-width:620px){ .row{flex-wrap:wrap} .acct .btns{width:100%;justify-content:flex-end} }
</style></head>
<body>
<header><div class="bar"><h1>Settings</h1><button onclick="send({t:'close'})">Done</button></div></header>
<main>

<h2>Accounts</h2>
<div class="card" id="accounts"></div>
<div class="card"><div class="row">
  <div class="grow"><input type="text" id="newName" placeholder="New account name, e.g. Work" maxlength="32"></div>
  <button class="primary" onclick="addAccount()">Add account</button></div>
  <div class="row sub" style="min-height:0;padding-top:0;border-top:0">Each account keeps its own sign-in. After adding, a tab opens where you sign in on claude.ai.</div>
</div>

<div id="ai"><h2>Writing helper</h2>
<div class="card">
  <div class="row"><div class="grow">Open with a hotkey<div class="sub">Writes texts, corrects spelling and grammar, makes bullet points and more, over any program. The AI model runs on this PC; your texts never leave it.</div></div><div class="toggle" id="aiOn" tabindex="0"></div></div>
  <div class="row"><div class="grow">Copilot key<div class="sub" id="aiCopilotSub"></div></div><div class="seg" id="aiCopilot"></div></div>
  <div class="row"><div class="grow">Hotkey<div class="sub" id="aiKeySub"></div></div><div class="seg" id="aiKey"></div></div>
  <div class="row" id="aiNpuRow"><div class="grow">Use the NPU<div class="sub" id="aiNpuSub"></div></div><div class="toggle" id="aiNpu" tabindex="0"></div></div>
  <div class="row"><div class="grow">AI model<div class="sub" id="aiModel"></div></div><button class="danger" id="aiForget">Delete</button><button id="aiOpen" onclick="send({t:'helper',cmd:'open'})">Open helper</button></div>
</div></div>

<h2>Appearance</h2>
<div class="card">
  <div class="row"><div class="grow">Pages<div class="sub">Colour scheme claude.ai is asked to use</div></div><div class="seg" id="scheme"></div></div>
  <div class="row"><div class="grow">Zoom<div class="sub">All tabs · <span id="zoomVal"></span> · Ctrl + mouse wheel changes one tab</div></div><input type="range" id="zoom" min="50" max="200" step="10"></div>
  <div class="row"><div class="grow">Window backdrop<div class="sub">Shared by every Cosmos Suite app</div></div><div class="seg" id="backdrop"></div></div>
  <div class="row"><div class="grow">Colours<div class="sub">Shared by every Cosmos Suite app</div></div><div class="seg" id="palette"></div></div>
</div>

<h2>Tabs</h2>
<div class="card">
  <div class="row"><div class="grow">Reopen tabs on start<div class="sub">Restores your tabs, accounts and split view</div></div><div class="toggle" id="restore" tabindex="0"></div></div>
  <div class="row"><div class="grow">Put hidden tabs to sleep<div class="sub" id="sleepSub"></div></div><div class="seg" id="sleep"></div></div>
  <div class="row"><div class="grow">Start with Windows<div class="sub">Starts minimised; tabs load when you open the window</div></div><div class="toggle" id="autostart" tabindex="0"></div></div>
</div>

<div class="card" style="margin-top:12px"><details id="adv">
  <summary><div class="grow">Advanced<div class="sub">Memory saver, closing sleeping tabs, work sign-in pages</div></div><span class="chev">&#xE70D;</span></summary>
  <div class="row"><div class="grow">Memory saver<div class="sub" id="memSub"></div></div><div class="seg" id="memory"></div></div>
  <div class="row" id="engineRow" style="display:none"><div class="grow">Restart the browser engine to apply<div class="sub">Open tabs reload; you stay signed in.</div></div><button class="primary" onclick="send({t:'restartEngine'})">Restart now</button></div>
  <div class="row"><div class="grow">Close sleeping tabs completely<div class="sub">Frees all of a tab's memory. It keeps its place and reloads when you open it; tabs still updating are left alone.</div></div><div class="seg" id="discard"></div></div>
  <div class="row"><div class="grow">Sign-in pages<div class="sub">claude.ai, Anthropic, Google, Apple and Microsoft sign-in open inside the tab; other links open in your browser. Add your work single sign-on domain here, one per line (e.g. okta.com).</div></div></div>
  <div class="row" style="border-top:0;padding-top:0"><textarea id="domains" spellcheck="false" placeholder="okta.com"></textarea></div>
</details></div>

<h2>Shortcuts</h2>
<div class="card"><div class="keys">
<kbd>Ctrl + T</kbd><span>New tab (same account)</span>
<kbd>Ctrl + Shift + T</kbd><span>New tab, choose the account</span>
<kbd>Ctrl + W</kbd><span>Close tab</span>
<kbd>Ctrl + Tab</kbd><span>Next tab (Ctrl + Shift + Tab: previous)</span>
<kbd>Ctrl + 1 … 8</kbd><span>Go to tab 1 … 8 (Ctrl + 9: last tab)</span>
<kbd>Ctrl + R</kbd><span>Reload</span>
<kbd>Ctrl + L</kbd><span>Copy the page link</span>
<kbd>Ctrl + Shift + S</kbd><span>Split view on / off</span>
<kbd>Ctrl + Shift + A</kbd><span>Local AI on / off</span>
<kbd>Ctrl + ,</kbd><span>Settings</span>
<kbd>Middle click</kbd><span>Close a tab · drag tabs to reorder · right-click a tab for more</span>
</div></div>

<h2>Updates</h2>
<div class="card" id="upd"></div>

<h2>About</h2>
<div class="card">
  <div class="row"><div class="grow">Cosmos AI <span id="ver"></span><div class="sub">Unofficial client for claude.ai. Not made by or affiliated with Anthropic.</div></div></div>
  <div class="row"><div class="grow">Privacy<div class="sub">You sign in on the claude.ai page itself. Cosmos AI never reads, stores or fills in passwords or codes, never reads your chats, and adds no scripts to claude.ai. The local AI runs on this PC; only its web searches leave it (Local AI > Model > Internet switches them off), and it never looks into these tabs or your other chats.</div></div></div>
  <div class="row"><div class="grow">Data folder<div class="sub" id="dataDir"></div></div><button onclick="send({t:'openData'})">Open</button></div>
</div>
</main>
<script>
const send = m => window.chrome.webview.postMessage(JSON.stringify(m));
const set = (key, value) => send({t:'set', key, value});
const $ = id => document.getElementById(id);
let S = null, sure = 0;
function seg(el, items, cur, onpick){
  el.innerHTML='';
  for (const [v,label] of items){ const b=document.createElement('button'); b.textContent=label; if (v===cur) b.className='on'; b.onclick=()=>onpick(v); el.appendChild(b); }
}
function toggle(el, on, key){ el.className='toggle'+(on?' on':''); el.setAttribute('role','switch'); el.setAttribute('aria-checked', on); el.onclick=()=>set(key, !on); el.onkeydown=e=>{ if(e.key===' '||e.key==='Enter'){ e.preventDefault(); set(key, !on); } }; }
function addAccount(){ const n=$('newName').value.trim(); if(n){ send({t:'addAccount', name:n}); $('newName').value=''; } }
$('newName').addEventListener('keydown', e=>{ if(e.key==='Enter') addAccount(); });
$('zoom').addEventListener('input', e=>{ $('zoomVal').textContent=e.target.value+' %'; });
$('zoom').addEventListener('change', e=>set('zoom', +e.target.value));
$('domains').addEventListener('change', e=>set('domains', e.target.value));
function renderUpd(){
  const u=S.update, el=$('upd'); el.innerHTML=''; if(!u) return;
  const row=html=>{ const d=document.createElement('div'); d.className='row'; d.innerHTML=html; el.appendChild(d); return d; };
  const head=row('<div class="grow"><span class="t"></span><div class="sub"></div></div>');
  head.querySelector('.t').textContent='Cosmos AI '+u.version+' · '+u.checked;
  const st=head.querySelector('.sub'); st.textContent=u.status||''; if(!u.ok) st.style.color='var(--danger)';
  const b=document.createElement('button'); b.className='primary';
  if(u.ready){ b.textContent='Restart to update'; b.onclick=()=>send({t:'upd',cmd:'restart'}); }
  else { b.textContent=u.busy||'Check now'; b.disabled=!!u.busy; b.onclick=()=>send({t:'upd',cmd:'check'}); }
  head.appendChild(b);
  const a=row('<div class="grow">Update automatically<div class="sub">Once a day, while plugged in and not on phone data.</div></div><div class="toggle" tabindex="0"></div>');
  const t=a.querySelector('.toggle'); t.className='toggle'+(u.auto?' on':''); t.onclick=()=>send({t:'upd',cmd:'auto',value:!u.auto});
  const c=row('<div class="grow">Channel</div><div class="seg"></div>');
  seg(c.querySelector('.seg'), [['stable','Stable'],['beta','Beta']], u.channel, v=>send({t:'upd',cmd:'channel',value:v}));
  if(u.canRollBack){ const r=row('<div class="grow">Roll back to previous<div class="sub">Closes Cosmos AI, puts the version before this update back and reopens it</div></div><button>Roll back</button>'); r.querySelector('button').onclick=()=>send({t:'upd',cmd:'rollback'}); }
  if(!u.helper) row('<div class="grow sub">GalaxyUpdate is not installed next to Cosmos AI, so updates can not be installed yet.</div>');
}
let sureModel=false;
function renderHelper(){
  const h=S.helper; $('ai').style.display=h?'':'none'; if(!h) return;
  const say=(cmd,value)=>{ send({t:'helper',cmd,value}); setTimeout(()=>send({t:'helper',cmd:'look'}), 1200); };
  const sw=(id,on,cmd)=>{ const t=$(id); toggle(t, on, ''); t.onclick=()=>say(cmd,!on); t.onkeydown=e=>{ if(e.key===' '||e.key==='Enter'){ e.preventDefault(); say(cmd,!on); } }; };
  sw('aiOn',h.on,'on'); seg($('aiCopilot'), [['ask','Local AI'],['write','Writing helper'],['off','Windows']], h.copilot, v=>say('copilot',v)); sw('aiNpu',h.npu===true,'npu');
  const ck=h.copilot!=='off'; $('aiCopilotSub').textContent=!h.on?'What it opens while the writing helper is on':ck&&h.running&&!h.copilotOk?'Windows refused to let the helper listen for the key':!ck?'Windows decides what it opens':(h.copilot==='ask'?'Opens a small window to ask the local AI, with the model you chose last':'Opens the writing helper')+(h.copilotSeen?'. The key arrived since the last start.':'. It was not pressed since the last start.'); $('aiNpuRow').style.display=h.npu==null?'none':'';
  $('aiNpuSub').textContent=h.npuRestarted?'Switched off, because the PC restarted by itself while the NPU was working. The processor does it now.':'The writing helper and the local AI run on the AI chip, so the processor stays free. Large shares the work between the AI chip and the processor. Long texts in the helper use the processor.'; $('aiNpuSub').style.color=h.npuRestarted?'var(--danger)':'';
  seg($('aiKey'), h.hotkeys.map(k=>[k,k.replaceAll('+',' + ')]), h.hotkey, v=>say('hotkey',v));
  const bad=h.on&&h.running&&!h.hotkeyOk; $('aiKeySub').textContent=bad?'Another program already uses this hotkey. Pick another one.':'Select a text first and it is taken along'; $('aiKeySub').style.color=bad?'var(--danger)':'';
  const gb=h.small?'2.6 GB':'4.2 GB';
  $('aiModel').textContent=(h.small?'Gemma 4 E2B by Google · ':'Gemma 4 E4B by Google · ')+(!h.on?'the helper is off':h.small?gb+' on this PC. A better one (E4B, 4.2 GB) is offered after you delete this one.':h.model?gb+' on this PC':h.loading?'downloading':'not downloaded yet ('+gb+'): open the helper to start');
  const f=$('aiForget'); f.style.display=h.model&&h.on?'':'none'; f.className='danger'+(sureModel?' sure':''); f.textContent=sureModel?'Delete all models?':'Delete';
  f.onclick=()=>{ if(sureModel){ sureModel=false; say('forget'); } else { sureModel=true; renderHelper(); } };
  $('aiOpen').disabled=!h.on;
}
let accountsLate=false;
function renderAccounts(){
  const box=$('accounts'); box.innerHTML='';
  for (const a of S.accounts){
    const row=document.createElement('div'); row.className='row acct';
    const dot=document.createElement('div'); dot.className='dot'; dot.style.background=a.color; row.appendChild(dot);
    const g=document.createElement('div'); g.className='grow';
    const name=document.createElement('input'); name.type='text'; name.className='name'; name.value=a.name; name.maxLength=32;
    name.onchange=()=>send({t:'rename', id:a.id, name:name.value});
    name.onblur=()=>setTimeout(()=>{ if (accountsLate) render(); }, 300);
    name.onkeydown=e=>{ if(e.key==='Enter') name.blur(); };
    g.appendChild(name);
    const sub=document.createElement('div'); sub.className='sub'; sub.textContent=a.tabs+(a.tabs===1?' open tab':' open tabs'); g.appendChild(sub);
    const sw=document.createElement('div'); sw.className='swatches';
    for (const c of S.colors){ const s=document.createElement('div'); s.className='sw'+(c===a.color?' on':''); s.tabIndex=0; s.title='Account colour'; s.style.background=c; s.onclick=()=>send({t:'color', id:a.id, color:c}); s.onkeydown=e=>{ if(e.key===' '||e.key==='Enter') s.onclick(); }; sw.appendChild(s); }
    g.appendChild(sw);
    row.appendChild(g);
    const btns=document.createElement('div'); btns.className='btns'; row.appendChild(btns);
    const open=document.createElement('button'); open.textContent='New tab'; open.onclick=()=>send({t:'openTab', id:a.id}); btns.appendChild(open);
    const rm=document.createElement('button'); rm.className='danger'+(sure===a.id?' sure':'');
    rm.textContent = sure===a.id ? 'Remove and sign out?' : 'Remove';
    rm.disabled = S.accounts.length<=1; rm.title = rm.disabled ? 'You need at least one account' : 'Closes its tabs and deletes its sign-in and site data from this PC';
    rm.onclick=()=>{ if (sure===a.id){ sure=0; send({t:'remove', id:a.id}); } else { sure=a.id; render(); } };
    btns.appendChild(rm);
    box.appendChild(row);
  }
}
function render(){
  const r=document.documentElement.style; for (const [k,v] of Object.entries(S.pal)) r.setProperty('--'+k, v);
  // a name being typed must survive a state message (e.g. update progress): rebuild the list afterwards
  const typing=document.activeElement; accountsLate=!!typing && typing.className==='name';
  if (!accountsLate) renderAccounts();
  seg($('scheme'), [['dark','Dark'],['light','Light'],['auto','Like Windows']], S.prefs.scheme, v=>set('scheme', v));
  $('zoom').value=S.prefs.zoom; $('zoomVal').textContent=S.prefs.zoom+' %';
  seg($('backdrop'), [['Solid','Solid'],['Mica','Mica'],['Acrylic','Acrylic']], S.theme.backdrop, v=>set('backdrop', v));
  // short labels; suite.json keeps the full palette names
  const short=['Orange','Black & blue','One UI'];
  seg($('palette'), S.palettes.map((n,i)=>[i, short[i]||n]), S.theme.palette, v=>set('palette', v));
  toggle($('restore'), S.prefs.restore, 'restore');
  toggle($('autostart'), S.autostart, 'autostart');
  seg($('sleep'), [[10,'10 s'],[30,'30 s'],[120,'2 min'],[600,'10 min'],[0,'Never']], S.prefs.sleep, v=>set('sleep', v));
  seg($('memory'), [['normal','Normal'],['lean','Lean'],['max','Max']], S.prefs.memory, v=>set('memory', v));
  $('memSub').textContent = {normal:'Standard browser settings. Fastest page scripts, most memory.',
    lean:'Smaller page memory and fewer background services; the visible tab trims memory while the window is in the background or minimised.',
    max:'Lean plus low-end-device mode, a smaller script heap and GPU budget, and sleeping tabs closed after 2 minutes. Pages can feel slightly slower.'}[S.prefs.memory];
  $('engineRow').style.display = S.engineRestart ? '' : 'none';
  if (S.engineRestart) $('adv').open = true;
  seg($('discard'), [[120,'2 min'],[600,'10 min'],[1800,'30 min'],[0,'Never']], S.prefs.discard, v=>set('discard', v));
  $('sleepSub').textContent = 'Sleeping tabs use almost no CPU and less memory; they wake when you open them.' + (S.batterySaver ? ' Energy saver is on: tabs sleep after 5 s.' : '');
  if (document.activeElement!==$('domains')) $('domains').value=S.prefs.domains;
  $('ver').textContent=S.version; $('dataDir').textContent=S.dataDir;
  renderUpd(); renderHelper();
}
window.chrome.webview.addEventListener('message', e=>{ const m=e.data; if (m && m.t==='state'){ S=m; render(); } });
document.addEventListener('keydown', e=>{ if(e.key==='Escape') send({t:'close'}); });
send({t:'ready'});
</script></body></html>"##;
