//! The list of chats and projects beside the chat page, and its cards for a project, for the notes and for the user's
//! other PCs. The page's own part is added to `page.rs`; like there, all texts are put in as plain text.
use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

use serde_json::{Value, json};

use super::{find, folders};
use super::run::In;
use crate::app::{App, Page};
use crate::events::{Far, post_far};
use crate::helper;
use crate::local::store::{Here, Rec, Store};
use crate::local::sync::{self, Ask};

/// The whole page.
pub fn html() -> &'static str {
    static H: OnceLock<String> = OnceLock::new();
    H.get_or_init(|| super::page::HTML.replacen("</style>", &format!("{CSS}</style>"), 1).replacen("</body>", &format!("{BODY}<script>{JS}</script></body>"), 1))
}

/// Folders of a project or chat, as the page shows them.
fn folder_list(here: &Here) -> Value {
    here.folders.iter().map(|(k, l)| (k.clone(), l.iter().map(|p| json!({ "name": p.file_name().map(|n| n.to_string_lossy().into_owned()), "path": p.to_string_lossy(), "ok": p.is_dir() })).collect::<Vec<_>>().into())).collect::<serde_json::Map<_, _>>().into()
}

/// Writes a chat into the user's documents.
fn chat_file(r: &Rec) -> Result<PathBuf, String> {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{FOLDERID_Documents, KF_FLAG_DEFAULT, SHGetKnownFolderPath};
    let docs = unsafe { SHGetKnownFolderPath(&FOLDERID_Documents, KF_FLAG_DEFAULT, None).and_then(|p| { let s = p.to_string(); CoTaskMemFree(Some(p.0 as _)); Ok(PathBuf::from(s?)) }) }.map_err(|_| "Windows doesn’t say where your documents are")?;
    let d = docs.join("Cosmos AI");
    let name = match super::draw::name(r.text("title"), "Chat") { n if n == "Picture" => "Chat".into(), n => n };
    std::fs::create_dir_all(&d).map_err(|e| format!("The folder can’t be created: {e}"))?;
    let to = std::iter::once(d.join(format!("{name}.md"))).chain((2..).map(|i| d.join(format!("{name} {i}.md")))).find(|p| !p.exists()).unwrap_or_default();
    std::fs::write(&to, super::run::as_text(r.text("title"), r.body["items"].as_array().map_or(&[][..], |a| a))).map_err(|e| format!("The chat couldn’t be saved: {e}"))?;
    Ok(to)
}

impl App {
    /// Everything beside the chat.
    pub fn push_side(&self) {
        let (Some(w), Some(a)) = (&self.page_web, &self.agent) else { return };
        if self.page != Page::Agent { return; }
        let mut s = Store::open();
        let here = Here::load(&s);
        let chats: Vec<Value> = s.living("chat").iter().take(500).map(|h| json!({ "id": h.id, "title": h.title, "project": h.project, "changed": h.changed })).collect();
        let notes: Vec<Value> = s.living("note").iter().map(|h| json!({ "id": h.id, "text": h.title, "project": h.project })).collect();
        let mut projects: Vec<Value> = s.living("project").iter().map(|h| json!({ "id": h.id, "name": h.title, "instructions": s.alive("project", &h.id).map(|r| r.text("instructions").to_string()) })).collect();
        projects.sort_by_key(|p| p["name"].as_str().unwrap_or("").to_lowercase());
        let sync = sync::view(s.dir());
        crate::web::post_json(w, &json!({ "t": "side", "chats": chats, "notes": notes, "projects": projects, "cur": a.chat, "folders": folder_list(&here), "memory": here.memory, "keep": here.keep_chats,
            "sync": sync, "helper": helper::window().is_some(), "helperThere": helper::installed() }).to_string());
    }

    /// What another thread has for the page.
    pub fn side_page(&self, json: &str) { if let (Some(w), Page::Agent) = (&self.page_web, self.page) { crate::web::post_json(w, json); } }

    /// The writing helper has news from another PC.
    pub fn side_synced(&mut self) {
        if let Some(a) = &self.agent { a.tell(In::Side(json!({ "t": "synced" }))); }
        self.push_side();
    }

    /// A folder was picked in Windows' dialog.
    pub fn side_folder(&mut self, key: &str, picked: Result<PathBuf, String>) {
        match picked.and_then(|p| folders::check(&p)) {
            Err(e) => self.side_tell(&e),
            Ok(p) => {
                let s = Store::open();
                let mut h = Here::load(&s);
                let l = h.folders.entry(key.into()).or_default();
                if l.len() >= 8 { return self.side_tell("Eight folders are the most for one chat or project."); }
                if !l.contains(&p) { l.push(p); h.save(&s); }
                if Here::load(&s) != h { return self.side_tell("The folder couldn’t be saved. Is the disk full?"); }
                self.side_changed(false);
            }
        }
    }

    /// Says why a folder wasn't connected, where the button is.
    fn side_tell(&self, text: &str) {
        if let Some(w) = &self.page_web { crate::web::post_json(w, &json!({ "t": "folderNo", "text": text }).to_string()); }
    }

    /// Something beside the chat was changed here. `share`: the other PCs should know.
    fn side_changed(&mut self, share: bool) {
        if share { helper::tell(helper::WM_SYNC); }
        if let Some(a) = &self.agent { a.tell(In::Side(json!({ "t": "changed" }))); }
        self.push_side();
    }

    pub fn side_msg(&mut self, v: &Value) {
        let text = |k: &str, max: usize| v[k].as_str().unwrap_or("").trim().chars().take(max).collect::<String>();
        let kind = v["t"].as_str().unwrap_or("");
        let busy = self.agent.as_ref().is_some_and(|a| a.busy);
        match kind {
            // the ones the agent's thread carries out
            "chatNew" | "chatOpen" | "chatName" | "chatMove" | "chatDelete" | "compact" | "again" => {
                let Some(a) = &mut self.agent else { return };
                if busy { return; }
                if kind == "compact" || kind == "again" { a.busy = true; }
                a.tell(In::Side(v.clone()));
            }
            // what the model works with doesn't change in the middle of an answer
            "projectSave" | "projectDelete" | "noteSave" | "noteDelete" | "memory" | "folderAdd" | "folderRemove" if busy => self.show_toast("Please wait until the answer is finished"),
            "projectSave" => {
                let (id, name, rules) = (text("id", 32), text("name", 80), text("instructions", 3000));
                if name.is_empty() { return; }
                let s = Store::open();
                let r = if id.is_empty() {
                    let mut r = Rec::new("project", json!({ "name": name, "instructions": rules }));
                    s.put(&mut r).map(|_| if let Some(w) = &self.page_web { crate::web::post_json(w, &json!({ "t": "projectNew", "id": r.id }).to_string()); })
                } else { s.change("project", &id, |r| r.body = json!({ "name": name, "instructions": rules })) };
                if r.is_err() { self.show_toast("The project couldn’t be saved"); }
                self.side_changed(true);
            }
            "chatSave" => match Store::open().alive("chat", &text("id", 32)).ok_or("This chat isn’t there any more".to_string()).and_then(|r| chat_file(&r)) {
                Ok(p) => { crate::util::reveal(&p.to_string_lossy()); self.show_toast("Saved in Documents, Cosmos AI"); }
                Err(e) => self.show_toast(&e),
            },
            "chatFind" => {
                static NEWEST: AtomicU32 = AtomicU32::new(0);
                let (q, project, owner) = (text("text", 200), text("project", 32), self.hwnd.0 as isize);
                let n = NEWEST.fetch_add(1, Relaxed) + 1;
                std::thread::spawn(move || if let Some(l) = find::everywhere(&q, &project, || NEWEST.load(Relaxed) != n) {
                    post_far(owner, Far::Page(json!({ "t": "found", "text": q, "project": project, "chats": l }).to_string()));
                });
            }
            "projectDelete" => {
                let (id, mut s) = (text("id", 32), Store::open());
                if s.delete_project(&id).is_err() { self.show_toast("The project couldn’t be deleted"); }
                let mut h = Here::load(&s);
                if h.folders.remove(&id).is_some() { h.save(&s); }
                self.side_changed(true);
            }
            "noteSave" => {
                let (id, t, s) = (text("id", 32), text("text", 300), Store::open());
                if t.is_empty() { return; }
                let r = if id.is_empty() { s.put(&mut Rec::new("note", json!({ "text": t, "project": text("project", 32) }))) } else { s.change("note", &id, |r| r.body["text"] = t.into()) };
                if r.is_err() { self.show_toast("The note couldn’t be saved"); }
                self.side_changed(true);
            }
            "noteDelete" => { let _ = Store::open().delete("note", &text("id", 32)); self.side_changed(true); }
            "memory" | "keep" => {
                let s = Store::open();
                let mut h = Here::load(&s);
                if kind == "memory" { h.memory = v["on"] == true; } else { h.keep_chats = v["on"] == true; }
                h.save(&s);
                if kind == "memory" { self.side_changed(false); } else { self.push_side(); }
            }
            "folderAdd" => {
                let (key, owner) = (text("key", 32), self.hwnd.0 as isize);
                if key.is_empty() { return; }
                std::thread::spawn(move || if let Some(p) = folders::pick(owner).transpose() { post_far(owner, Far::Folder(key, p)); });
            }
            "folderRemove" => {
                let s = Store::open();
                let mut h = Here::load(&s);
                if let Some(l) = h.folders.get_mut(&text("key", 32)) { l.retain(|p| p.to_string_lossy() != v["path"].as_str().unwrap_or("")); }
                h.folders.retain(|_, l| !l.is_empty());
                h.save(&s);
                self.side_changed(false);
            }
            "sync" => {
                let a = match v["do"].as_str().unwrap_or("") {
                    "on" => Ask::On(true), "off" => Ask::On(false), "code" => Ask::ShowCode, "cancel" => Ask::Cancel, "leave" => Ask::Leave,
                    "join" => Ask::Join { code: text("code", 60), address: text("address", 40) },
                    _ => return,
                };
                sync::ask(Store::open().dir(), &a);
                if !helper::tell(helper::WM_SYNC) { self.show_toast("The writing helper isn’t running"); }
            }
            "helperOn" => { let mut c = helper::load().unwrap_or_default(); c.enabled = true; helper::apply(&c); let h = self.hwnd.0 as isize; std::thread::spawn(move || { std::thread::sleep(std::time::Duration::from_millis(1500)); post_far(h, Far::Synced); }); }
            _ => {}
        }
    }
}

const CSS: &str = r##"
#side{position:fixed;left:0;top:0;bottom:0;width:272px;background:var(--bg);border-right:1px solid var(--line);padding:16px 12px 12px;display:flex;flex-direction:column;gap:4px;transform:translateX(-100%);visibility:hidden;transition:transform .22s cubic-bezier(.2,0,0,1),visibility .22s;z-index:5}
body{transition:padding-left .22s cubic-bezier(.2,0,0,1)}
body.side #side{transform:none;visibility:visible}
@media (min-width:900px){body.side{padding-left:272px}body.side #new{display:none}}
@media (max-width:899px){body.side #shade{display:block}}
#shade{display:none;position:fixed;inset:0;background:rgba(0,0,0,.6);z-index:4}
#lists{flex:1;overflow-y:auto;min-height:0;margin:4px -6px 0;padding:0 6px;scrollbar-color:var(--hover) transparent}
#side .new{width:100%;font-weight:600}
.cap{display:flex;align-items:center;justify-content:space-between;color:var(--muted);font-size:13px;padding:12px 4px 4px 12px;min-height:44px}
.row{display:flex;align-items:center;border-radius:18px;min-height:40px}
.row:hover,.row:focus-within{background:var(--card)}
.row.on{background:var(--accentBg)}
.row .go{flex:1;min-width:0;background:none;text-align:left;padding:0 4px 0 12px;border-radius:18px;display:flex;align-items:center;gap:10px}
.row .go span:last-child{overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.ib{width:36px;min-height:36px;padding:0;flex:none;background:none;font-family:"Segoe Fluent Icons","Segoe MDL2 Assets";font-size:14px;color:var(--muted)}
.row .ib{opacity:0}.row:hover .ib,.row:focus-within .ib,.row.on .ib{opacity:1}
.g{font-family:"Segoe Fluent Icons","Segoe MDL2 Assets";font-size:15px;color:var(--accentText);flex:none}
.row .go .two{display:flex;flex-direction:column;padding:6px 0;min-width:0}.row .go .two>span{overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.row .go .two>small{font-size:12px;line-height:1.35;color:var(--muted);display:-webkit-box;-webkit-line-clamp:2;-webkit-box-orient:vertical;overflow:hidden;overflow-wrap:anywhere;white-space:normal}
.two b{font-weight:600;color:var(--accentText)}
#find{width:100%;margin-top:12px;min-height:40px;background:var(--card);border:1px solid transparent;border-radius:18px;padding:0 14px;color:var(--text);font:inherit;font-size:14px;outline:none;color-scheme:dark}#find:focus{border-color:var(--accent)}
.none{color:var(--muted);font-size:13px;padding:4px 12px}
#side .foot{border-top:1px solid var(--line);padding-top:8px;margin-top:4px}
@keyframes spot{from{outline-color:var(--accent)}to{outline-color:transparent}}.spot{outline:2px solid transparent;outline-offset:6px;border-radius:14px;animation:spot 2.4s ease-in}
#chips{display:flex;flex-wrap:wrap;gap:6px;margin-bottom:8px}
.chip{display:inline-flex;align-items:center;gap:8px;min-height:32px;padding:0 12px;border-radius:999px;background:var(--card);font-size:13px;color:var(--text);max-width:260px}
button.chip:hover{background:var(--item)}
.chip b{font-weight:400;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.chip .ib{width:26px;min-height:26px;font-size:10px;margin-right:-8px}
.chip.bad b{color:var(--danger)}
#chips .warn{flex-basis:100%;font-size:13px;color:var(--danger)}
#sheet{position:fixed;inset:0;background:rgba(0,0,0,.66);display:flex;align-items:center;justify-content:center;padding:24px;z-index:9}
#sheet[hidden]{display:none}
#card{background:var(--card);border-radius:28px;padding:24px;width:100%;max-width:560px;max-height:100%;overflow-y:auto;scrollbar-color:var(--hover) transparent;animation:up .18s cubic-bezier(.2,0,0,1)}
@keyframes up{from{opacity:0;transform:translateY(12px)}}
#card h2{font:600 20px/1.3 "Segoe UI Variable Display","Segoe UI",sans-serif;margin:0 0 4px}
#card h3{font-size:14px;font-weight:600;margin:20px 0 4px}
#card p{color:var(--muted);font-size:13px;margin:0 0 10px}
#card input,#card textarea,#card select{width:100%;max-height:none;background:var(--item);border:1px solid transparent;border-radius:18px;padding:9px 14px;color:var(--text);font:inherit;font-size:14px;outline:none}
#card input:focus,#card textarea:focus,#card select:focus{border-color:var(--accent)}
#card textarea{resize:vertical;min-height:96px}
#card .l{display:flex;align-items:center;gap:8px;padding:6px 0;font-size:14px}
#card .l+.l{border-top:1px solid var(--line)}
#card .l div{flex:1;min-width:0;overflow-wrap:anywhere}#card .l small{display:block;color:var(--muted);font-size:12px}
#card .b{display:flex;gap:8px;flex-wrap:wrap;margin-top:20px}
#card .b .danger{margin-left:auto}#card .b+p{margin-top:12px}
.danger{color:var(--danger)}
.code{font:600 24px/1.4 Consolas,monospace;letter-spacing:1px;text-align:center;background:var(--item);border-radius:18px;padding:14px;margin:8px 0;user-select:text}
.err{color:var(--danger)!important}
@media (prefers-reduced-motion:reduce){#side,body,#card{transition:none;animation:none}}
"##;

const BODY: &str = r##"<nav id="side" aria-label="Chats and projects"></nav><div id="shade"></div><div id="sheet" hidden><div id="card" role="dialog" aria-modal="true"></div></div>"##;

const JS: &str = r##"
ICON.keep='\uE70B';
let sd={chats:[],projects:[],notes:[],folders:{},cur:{},sync:{}}, sel='', sheet=null, find='', idle=false;
const glyph=(x)=>el('span','g',x), icb=(x,name,f)=>{ const b=el('button','ib',x); b.title=name; b.setAttribute('aria-label',name); b.onclick=e=>{ e.stopPropagation(); f(e); }; return b; };
const btn=(t,c,f)=>{ const b=el('button',c,t); b.onclick=f; return b; };
const cur=()=>sd.cur||{}, proj=id=>sd.projects.find(p=>p.id===id);
const wide=()=>innerWidth>=900;
function side(on){ document.body.classList.toggle('side',on); $('chats').setAttribute('aria-expanded',on); }
{ const b=icb('\uE700','Chats and projects',()=>side(!document.body.classList.contains('side'))); b.id='chats'; b.style.color='var(--text)'; $('state').closest('.wrap').prepend(b); side(wide()); $('shade').onclick=()=>side(false); }
{ const c=el('div'); c.id='chips'; $('box').before(c); }
const pick=()=>{ if(!wide()) side(false); };

function when(ms){ const d=new Date(ms), n=new Date(), day=864e5, days=Math.floor((new Date(n.getFullYear(),n.getMonth(),n.getDate())-new Date(d.getFullYear(),d.getMonth(),d.getDate()))/day); return days<=0?'Today':days===1?'Yesterday':days<7?'This week':days<31?'This month':'Older'; }
function drawSide(){
  const s=$('side'), old=$('find'), had=old&&document.activeElement===old?[old.selectionStart,old.selectionEnd]:null, top=$('lists')?$('lists').scrollTop:0; s.textContent='';
  if(sel&&!proj(sel)) sel='';
  const p=proj(sel);
  const n=btn(p?'New chat in '+p.name:'New chat','primary new',()=>{ send({t:'chatNew',project:sel}); pick(); }); n.style.overflow='hidden'; n.style.textOverflow='ellipsis'; n.disabled=busy; s.append(n);
  const l=el('div'); l.id='lists'; s.append(l);
  const row=(icon,text,on,f,more)=>{ const r=el('div','row'+(on?' on':'')), g=el('button','go'); if(icon) g.append(glyph(icon)); g.append(el('span','',text)); g.title=text; g.onclick=f; r.append(g); if(more) r.append(more); return r; };
  if(p){
    l.append(row('\uE72B','All chats',false,()=>{ sel=''; look(); drawSide(); }));
    l.append(row('\uE8B7',p.name,false,()=>show({k:'project',id:p.id}),icb('\uE713','Project settings',()=>show({k:'project',id:p.id}))));
  } else {
    const c=el('div','cap','Projects'); c.append(icb('\uE710','New project',()=>show({k:'project',id:''}))); l.append(c);
    if(!sd.projects.length) l.append(el('div','none','A project keeps chats, folders, instructions and notes for one thing together.'));
    for(const x of sd.projects) l.append(row('\uE8B7',x.name,false,()=>{ sel=x.id; look(); drawSide(); },icb('\uE713','Project settings',()=>show({k:'project',id:x.id}))));
  }
  let list=sd.chats.filter(c=>!sel||c.project===sel);
  if(list.length>3||find){ const i=el('input'); i.id='find'; i.type='search'; i.maxLength=200; i.placeholder='Search in chats'; i.setAttribute('aria-label','Search in chats'); i.spellcheck=false; i.value=find; i.oninput=()=>{ find=i.value; look(); drawSide(); };
    i.onkeydown=e=>{ if(e.key==='Escape'&&find){ e.stopPropagation(); e.preventDefault(); find=''; look(); drawSide(); } if(e.key==='Enter'){ const b=$('lists').querySelector('.chat .go:not(:disabled)'); if(b) b.click(); } };
    l.append(i); if(had){ i.focus(); i.setSelectionRange(had[0],had[1]); } }
  const q=find.trim(), done=found.text===q&&found.project===sel;
  if(q){
    // those with it in the name at once, the others when they are found
    const hits=new Map(done?found.chats.map(h=>[h.id,h]):[]), all=sd.chats.length<500;
    list=list.filter(c=>hits.has(c.id)||c.title.toLowerCase().includes(q.toLowerCase())).map(c=>({...hits.get(c.id),...c}));
    if(!all) for(const h of hits.values()) if(!list.some(c=>c.id===h.id)) list.push(h);
    list.sort((a,b)=>b.changed-a.changed);
  }
  let last=''; for(const c of list){ const w=when(c.changed); if(w!==last){ l.append(el('div','cap',w)); last=w; } const r=row('',c.title,c.id===cur().id,()=>{ const here=c.id===cur().id, at=c.place?c.i:-1; if(busy&&!here) return; if(at>=0) spot={i:at,at:Date.now()}; if(!here) send({t:'chatOpen',id:c.id}); else if(at>=0) toSpot(); pick(); },icb('\uE712','More',()=>show({k:'chat',id:c.id}))); r.classList.add('chat'); const g=r.querySelector('.go'); if(c.place){ const t=el('span','two'), m=el('small'); m.append(c.place[0],el('b','',c.place[1]),c.place[2]); t.append(g.lastChild,m); g.append(t); } g.disabled=busy&&c.id!==cur().id; l.append(r); }
  if(!list.length) l.append(el('div','cap','Chats'),el('div','none',q?(done?'Nothing found.':'Searching…'):sd.keep===false?'Chats aren’t kept at the moment.':'Chats appear here by themselves.'));
  const f=el('div','foot'); f.append(row('\uE70B','Memory',false,()=>show({k:'memory'})), row('\uE975','Your PCs',false,()=>show({k:'pcs'}))); s.append(f);
  l.scrollTop=top;
}
// Searching inside the chats: the files are read by the app, a moment after the last letter.
let found={text:'',project:'',chats:[]}, waitFind=0, spot=null;
function look(){ clearTimeout(waitFind); const q=find.trim(); if(q) waitFind=setTimeout(()=>send({t:'chatFind',text:q,project:sel}),200); }
// Shows the message that was found. Pictures above it get their height late, so for a moment it is done again.
const spotOn=()=>spot&&Date.now()-spot.at<3000;
function toSpot(){ const it=items[spot.i]; if(!it||!it.el||!it.el.isConnected) return; it.el.classList.add('spot'); it.el.scrollIntoView({block:it.el.offsetHeight<$('log').clientHeight?'center':'start'}); }
let noFolder='', why='';
// A message about a connected folder is of no use without one: says so once, before the model tries for minutes.
function folderThere(t){
  const none=![cur().project,cur().id].some(k=>((sd.folders||{})[k]||[]).some(f=>f.ok));
  if(!none||noFolder===t||!/connected folder|verbundene[nr]? ordner/i.test(t)){ noFolder=''; return true; }
  noFolder=t; chips(); return false;
}
function chips(){
  const c=$('chips'); c.textContent=''; const p=proj(cur().project);
  if(p){ const b=el('button','chip'); b.append(glyph('\uE821'),el('b','','Project: '+p.name)); b.title='Project settings'; b.onclick=()=>show({k:'project',id:p.id}); c.append(b); }
  for(const key of new Set([cur().project,cur().id])) for(const f of (sd.folders||{})[key]||[]){ const x=el('span','chip'+(f.ok?'':' bad')); x.append(glyph('\uE8D5'),el('b','',f.name)); x.title=f.path+(f.ok?'':' (not there now)'); const r=icb('\uE711','Disconnect '+f.name,()=>send({t:'folderRemove',key,path:f.path})); r.disabled=busy; x.append(r); c.append(x); }
  const a=el('button','chip'); a.append(glyph('\uE710'),el('b','','Connect folder')); a.title=p?'The AI can use it in all chats of this project':'The AI can use it in this chat'; a.disabled=busy; a.onclick=()=>{ why=''; chips(); send({t:'folderAdd',key:cur().project||cur().id}); }; c.append(a);
  if(why) c.append(el('div','warn',why));
  if(noFolder){ if([cur().project,cur().id].some(k=>((sd.folders||{})[k]||[]).length)) noFolder=''; else c.append(el('div','warn','Your message is about a connected folder, but none is connected. Press Connect folder first, or send again to go on without one.')); }
  if(cur().can){ const b=el('button','chip'); b.append(el('b','',(cur().used||0)+' % full · Summarise')); b.title='Replaces the earlier messages by a short summary for the model, so it answers faster. It happens by itself at 80 %. You still see everything.'; b.disabled=busy; b.onclick=()=>{ busy=true; send({t:'compact'}); both(); }; c.append(b); }
}
function both(){ drawSide(); chips(); all(); }

// ---------- cards ----------
let made='';
function show(s){ sheet=s; made=''; drawSheet(true); }
function shut(){ sheet=null; $('sheet').hidden=true; $('q').focus(); }
function sure(b,text,f){ b.onclick=()=>{ if(b.dataset.s){ f(); return; } b.dataset.s=1; b.textContent=text; setTimeout(()=>{ if(b.isConnected){ delete b.dataset.s; b.textContent=b.dataset.t; } },4000); }; b.dataset.t=b.textContent; return b; }
function drawSheet(first){
  $('sheet').hidden=!sheet; if(!sheet) return;
  const c=$('card'), a=document.activeElement;
  // never take away what is being typed
  if(!first&&!sheet.fresh&&c.contains(a)&&/^(INPUT|TEXTAREA|SELECT)$/.test(a.tagName)&&a.value) return;
  if(!first&&(sheet.k==='project'&&!sheet.fresh||sheet.k==='chat')) { if(sheet.k==='project') projectLists(); return; }
  c.textContent=''; sheet.fresh=false; CARDS[sheet.k](c);
  if(first){ const i=c.querySelector('input:not([type=checkbox]),textarea'); if(i) i.focus(); else c.querySelector('button').focus(); }
}
const line=(t,small,...b)=>{ const l=el('div','l'), d=el('div','',t); if(small) d.append(el('small','',small)); l.append(d,...b); return l; };
const field=(tag,ph,v,max)=>{ const i=el(tag); i.placeholder=ph; i.value=v||''; i.maxLength=max; i.setAttribute('aria-label',ph); i.spellcheck=false; return i; };
function noteLines(box,project){
  box.textContent=''; const l=sd.notes.filter(n=>n.project===project);
  for(const n of l){ const r=line(n.text,'',icb('\uE70F','Edit',()=>{ const i=field('input','Note',n.text,300); r.replaceChildren(i,btn('Save','',()=>{ send({t:'noteSave',id:n.id,text:i.value}); i.blur(); })); i.focus(); i.onkeydown=e=>{ if(e.key==='Enter') r.lastChild.click(); }; }),icb('\uE74D','Delete',()=>send({t:'noteDelete',id:n.id}))); box.append(r); }
  if(!l.length) box.append(el('p','','No notes yet.'));
  const i=field('input','Add a note','',300), r=el('div','l'), add=()=>{ if(!i.value.trim()) return; send({t:'noteSave',project,text:i.value}); i.value=''; }; i.onkeydown=e=>{ if(e.key==='Enter') add(); }; r.append(i,btn('Add','',add)); box.append(r);
}
function projectLists(){
  const id=sheet.id, f=$('pf'), n=$('pn'); if(!f||!id) return; f.textContent='';
  for(const x of sd.folders[id]||[]) f.append(line(x.name,x.path+(x.ok?'':' (not there now)'),icb('\uE711','Disconnect',()=>send({t:'folderRemove',key:id,path:x.path}))));
  f.append(btn('Connect folder','',()=>{ $('folderNo').textContent=''; send({t:'folderAdd',key:id}); }));
  const no=el('p','err',why); no.id='folderNo'; f.append(no);
  if(!(n.contains(document.activeElement)&&document.activeElement.value)) noteLines(n,id);
}
const CARDS={
  project(c){
    const p=proj(sheet.id)||{id:'',name:'',instructions:''}; c.append(el('h2','',p.id?'Project':'New project'));
    c.append(el('h3','','Name')); const n=field('input','For example Holiday in Norway',p.name,80); c.append(n);
    c.append(el('h3','','Instructions'),el('p','','The AI follows them in every chat of this project.')); const t=field('textarea','For example: Answer briefly. Prices in euros.',p.instructions,3000); c.append(t);
    if(p.id){ c.append(el('h3','','Folders'),el('p','','The AI finds, reads and searches files there. It asks every time before it changes what is in a file or deletes one. Folders are connected on this PC only.')); const f=el('div'); f.id='pf'; c.append(f); c.append(el('h3','','Notes of this project')); const m=el('div'); m.id='pn'; c.append(m); projectLists(); }
    const b=el('div','b'), save=btn(p.id?'Save':'Create','primary',()=>{ if(!n.value.trim()) return n.focus(); send({t:'projectSave',id:p.id,name:n.value,instructions:t.value}); if(p.id) shut(); }); b.append(save,btn('Close','',shut));
    if(p.id) b.append(sure(btn('Delete project','danger'),'Delete it, but keep its chats',()=>{ send({t:'projectDelete',id:p.id}); shut(); })); c.append(b); n.onkeydown=e=>{ if(e.key==='Enter') save.click(); };
  },
  chat(c){
    const x=sd.chats.find(x=>x.id===sheet.id); if(!x) return shut(); c.append(el('h2','','Chat'),el('h3','','Name')); const n=field('input','Name',x.title,60); c.append(n);
    c.append(el('h3','','Project')); const s=el('select'); s.setAttribute('aria-label','Project'); for(const p of [{id:'',name:'None'},...sd.projects]){ const o=el('option','',p.name); o.value=p.id; s.append(o); } s.value=x.project; c.append(s);
    const b=el('div','b'), save=btn('Save','primary',()=>{ if(n.value.trim()&&n.value!==x.title) send({t:'chatName',id:x.id,title:n.value}); if(s.value!==x.project) send({t:'chatMove',id:x.id,project:s.value}); shut(); }); n.onkeydown=e=>{ if(e.key==='Enter') save.click(); };
    b.append(save,btn('Close','',shut),btn('Save as a file','',()=>{ send({t:'chatSave',id:x.id}); shut(); }),sure(btn('Delete chat','danger'),'Delete it for good',()=>{ send({t:'chatDelete',id:x.id}); shut(); })); if(busy) for(const y of [save,b.lastChild]) y.disabled=true; c.append(b);
  },
  memory(c){
    c.append(el('h2','','Memory'),el('p','','Notes that every new chat starts with. The AI writes one when you ask it to remember something or tell it something lasting about you. They stay on your PCs. If a web search would contain words from them, it asks you first.'));
    c.append(line('Use memory','',btn(sd.memory?'Switch off':'Switch on',sd.memory?'':'primary',()=>send({t:'memory',on:!sd.memory}))), line('Keep chats','Off: a new chat is gone when Cosmos AI is closed. Chats that are saved already stay.',btn(sd.keep?'Switch off':'Switch on',sd.keep?'':'primary',()=>send({t:'keep',on:!sd.keep}))));
    c.append(el('h3','','Notes')); const n=el('div'); noteLines(n,''); c.append(n);
    const l=sd.projects.filter(p=>sd.notes.some(x=>x.project===p.id)); if(l.length) c.append(el('p','','Notes of a project are in its settings: '+l.map(p=>p.name).join(', ')+'.'));
    const b=el('div','b'); b.append(btn('Close','',shut)); c.append(b);
  },
  pcs(c){
    const y=sd.sync||{}, on=y.on&&y.connected, b=el('div','b');
    c.append(el('h2','','Your PCs'),el('p','','Shares chats, projects and notes between your own PCs, directly over your home network and encrypted, without a cloud. Both PCs have to be on at the same time, but Cosmos AI doesn’t have to be open. Connected folders and files are not shared.'));
    if(!sd.helper){ c.append(el('p','err','This runs in the writing helper, which is '+(sd.helperThere?'off.':'missing.'))); if(sd.helperThere) b.append(btn('Switch it on','primary',()=>send({t:'helperOn'}))); b.append(btn('Close','',shut)); c.append(b); return; }
    if(y.error) c.append(el('p','err',y.error));
    if(y.code){
      c.append(el('p','','Open Your PCs in Cosmos AI on the other PC, choose “Enter a code” and type:'),el('div','code',y.code),el('p','','Valid for ten minutes and for one PC.'+(y.addresses&&y.addresses.length?' Address of this PC, only if it isn’t found by itself: '+y.addresses.join(' or ')+'.':'')+' If Windows asks whether Cosmos AI may use the network, allow private networks.'));
      b.append(btn('Cancel','',()=>send({t:'sync',do:'cancel'}))); c.append(b); return;
    }
    if(y.joining){ c.append(el('p','','Looking for the other PC… This can take a minute. If Windows asks whether Cosmos AI may use the network, allow private networks.')); b.append(btn('Cancel','',()=>send({t:'sync',do:'cancel'}))); c.append(b); return; }
    if(sheet.enter){
      const i=field('input','Code from the other PC','',40), a=field('input','Its address (only if it wasn’t found)','',20), ok=()=>{ sheet.enter=false; i.blur(); a.blur(); send({t:'sync',do:'join',code:i.value,address:a.value}); }; a.style.marginTop='8px'; i.onkeydown=a.onkeydown=e=>{ if(e.key==='Enter') ok(); };
      c.append(i,a); if(y.connected) c.append(el('p','','This PC then leaves the PCs it is connected to now.')); b.append(btn('Connect','primary',ok),btn('Back','',()=>{ sheet.enter=false; drawSheet(true); })); c.append(b); return;
    }
    if(y.connected){
      c.append(line('This PC: '+(y.me||''),on?'':'Sharing is paused.',btn(y.on?'Pause':'Go on',y.on?'':'primary',()=>send({t:'sync',do:y.on?'off':'on'}))));
      for(const d of y.devices||[]) c.append(line(d.name,'Last seen '+new Date(d.last).toLocaleString([], {dateStyle:'medium',timeStyle:'short'})));
      if(!(y.devices||[]).length) c.append(el('p','','No other PC is connected yet.'));
    }
    b.append(btn(y.connected?'Add a PC':'Show a code','primary',()=>send({t:'sync',do:'code'})),btn('Enter a code','',()=>{ sheet.enter=true; drawSheet(true); }),btn('Close','',shut));
    if(y.connected) b.append(sure(btn('Disconnect','danger'),'Disconnect this PC',()=>send({t:'sync',do:'leave'})));
    c.append(b); if(y.connected) c.append(el('p','','Disconnect: chats that are here stay here. If a PC was lost, disconnect this one and connect your PCs with a new code.'));
  }
};
$('sheet').addEventListener('mousedown',e=>{ if(e.target===$('sheet')) shut(); });
document.addEventListener('keydown',e=>{
  if(!sheet) return;
  if(e.key==='Escape'){ e.stopImmediatePropagation(); e.preventDefault(); shut(); }
  if(e.key==='Tab'){ const l=[...$('card').querySelectorAll('button:not(:disabled),input,textarea,select')], i=l.indexOf(document.activeElement); if(e.shiftKey?i<=0:i===l.length-1){ e.preventDefault(); (e.shiftKey?l[l.length-1]:l[0]).focus(); } }
},true);
window.chrome.webview.addEventListener('message',e=>{
  const m=e.data; if(!m) return;
  switch(m.t){
    case 'folderNo': why=m.text; chips(); if(sheet) { const e=$('folderNo'); if(e) e.textContent=why; } return;
    case 'side': { const was=canAgain(); sd=m; if(canAgain()!==was){ draw(); if(spotOn()) toSpot(); } if(find&&sheet===null&&found.text) look(); } why=''; drawSide(); chips(); drawSheet(false); return;
    case 'found': found=m; if(m.text===find.trim()&&m.project===sel) drawSide(); return;
    case 'cut': items.length=m.n; for(const i of [...open]) if(i>=m.n) open.delete(i); all(); return;
    case 'load': items=m.items; open.clear(); reading=null; all(); toEnd(); $('q').focus(); if(spotOn()){ spot.at=Date.now(); toSpot(); } { const p=(sd.chats.find(c=>c.id===cur().id)||{}).project; if(sel&&p!==sel) sel=''; } return;
    case 'projectNew': sel=m.id; sheet={k:'project',id:m.id,fresh:true}; return;
    case 'busy': case 'clear': drawSide(); chips(); return;
  }
});
"##;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_a_chat() {
        let r = Rec { body: json!({ "title": "Plan: 50 % of what?", "items": [{ "k": "user", "text": "Hi" }, { "k": "ai", "text": "Hello **you**" }] }), kind: "chat".into(), id: "x".into(), counts: Default::default(), changed: 0, by: String::new(), gone: false };
        let (a, b) = (chat_file(&r).unwrap(), chat_file(&r).unwrap());
        println!("{}", a.display());
        assert!(a != b && a.extension().is_some_and(|e| e == "md") && a.file_stem().unwrap().to_string_lossy().starts_with("Plan 50 of what"));
        assert!(std::fs::read_to_string(&a).unwrap().contains("Hello **you**"));
        for p in [a, b] { std::fs::remove_file(p).unwrap(); }
    }
    #[test]
    fn the_page_has_its_side() {
        let h = super::html();
        for x in ["#side{position", "id=\"sheet\"", "function drawSide", "id=\"models\""] { assert_eq!(h.matches(x).count(), 1, "{x}"); }
        assert!(h.ends_with("</body></html>"));
        // for looking at it in a browser
        if let Ok(p) = std::env::var("COSMOS_PAGE_TO") { std::fs::write(p, h).unwrap(); }
    }
}
