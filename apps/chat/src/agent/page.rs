//! The chat page of the local AI: our own HTML, shown over the content area like Settings. All texts from the model,
//! from files and from windows are put in as plain text, never as HTML, and the page can't load anything.

pub const HTML: &str = r##"<!doctype html>
<html><head><meta charset="utf-8"><meta name="color-scheme" content="dark">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; script-src 'unsafe-inline'; img-src data:">
<style>
:root{--bg:#000;--card:#171717;--item:#1F1F1F;--hover:#2A2A2A;--line:#2E2E2E;--accent:#3E91FF;--accentText:#81B7FF;--accentBg:#1E2D41;--onAccent:#fff;--text:#FAFAFA;--muted:#A6A6AB;--danger:#FF5A52}
*{box-sizing:border-box}
html,body{margin:0;height:100%;background:var(--bg);color:var(--text);font:15px/1.5 "Segoe UI Variable Text","Segoe UI",sans-serif}
body{display:flex;flex-direction:column}
.wrap{width:100%;max-width:760px;margin:0 auto;padding:0 24px}
header .wrap{padding-top:16px;padding-bottom:8px;display:flex;align-items:center;gap:8px}
h1{font:600 28px/1.2 "Segoe UI Variable Display","Segoe UI",sans-serif;margin:0}
header .t{flex:1;min-width:0}
#state{color:var(--muted);font-size:13px;margin-top:2px;min-height:20px}
#state.bad{color:var(--danger)}
button{font:inherit;font-size:14px;border:0;border-radius:999px;min-height:40px;padding:0 18px;background:var(--item);color:var(--text);cursor:pointer;white-space:nowrap}
button:hover{background:var(--hover)}
button:disabled{opacity:.45;cursor:default}
button:focus-visible{outline:2px solid var(--accent);outline-offset:2px}
button.primary{background:var(--accent);color:var(--onAccent);font-weight:600}
button.primary:hover{filter:brightness(1.08)}
#log{flex:1;overflow-y:auto;scrollbar-color:var(--hover) transparent}
#log .wrap{padding-top:16px;padding-bottom:24px;display:flex;flex-direction:column;gap:12px;min-height:100%}
.user{align-self:flex-end;max-width:80%;background:var(--accentBg);border-radius:22px;padding:10px 16px;white-space:pre-wrap;overflow-wrap:anywhere}
.ai{overflow-wrap:anywhere}
.ai p,.ai ul,.ai ol,.ai pre,.ai h3{margin:0 0 8px}.ai>:last-child{margin-bottom:0}
.ai h3{font-size:16px;font-weight:600}
.ai ul,.ai ol{padding-left:22px}
.ai pre{background:var(--card);border-radius:16px;padding:12px 16px;overflow-x:auto}
code{font:13px/1.5 Consolas,monospace}
.note{color:var(--muted);font-size:13px}
.error{color:var(--danger)}
.steps{background:var(--card);border-radius:26px;padding:4px 0}
.step{display:flex;gap:12px;align-items:flex-start;padding:10px 20px;width:100%;background:none;border-radius:0;min-height:0;text-align:left;white-space:normal;font-size:14px;line-height:1.4}
.step+.step,.more+.step{border-top:1px solid var(--line)}
button.step:hover{background:var(--item)}
.ic{font-family:"Segoe Fluent Icons","Segoe MDL2 Assets";width:18px;flex:none;text-align:center;color:var(--accentText);line-height:20px}
.step .x{flex:1;min-width:0;overflow-wrap:anywhere}
.step .s{color:var(--muted);flex:none;font-size:13px}
.step.error .s,.step.error .ic{color:var(--danger)}.step.denied{opacity:.6}
.more{margin:0;padding:0 20px 12px 50px;color:var(--muted);font:12.5px/1.45 Consolas,monospace;white-space:pre-wrap;overflow-wrap:anywhere;max-height:260px;overflow-y:auto}
#ask{background:var(--card);border:1px solid var(--accent);border-radius:26px;padding:20px}
#ask b{font-size:16px;font-weight:600;overflow-wrap:anywhere}
#ask .d{color:var(--muted);white-space:pre-wrap;overflow-wrap:anywhere;margin:6px 0 16px;max-height:40vh;overflow-y:auto;font-size:14px}
#ask .b{display:flex;gap:8px;flex-wrap:wrap}
#hello{margin:auto 0;padding:24px 0;text-align:center}
#hello h2{font:600 28px/1.25 "Segoe UI Variable Display","Segoe UI",sans-serif;margin:0 0 8px}
#hello p{color:var(--muted);margin:0 auto 24px;max-width:520px}
#tips{display:flex;flex-wrap:wrap;gap:8px;justify-content:center}
#get{background:var(--card);border-radius:26px;padding:20px;text-align:left;max-width:560px;margin:0 auto}
#get .bar{height:6px;border-radius:3px;background:var(--hover);overflow:hidden;margin:14px 0}
#get .bar i{display:block;height:100%;background:var(--accent);width:0}
#models{background:var(--card);border-radius:26px;padding:6px 20px;margin:8px 0}
.m{display:flex;gap:16px;align-items:center;padding:12px 0}.m+.m{border-top:1px solid var(--line)}
.m div{flex:1;min-width:0}.m b{font-weight:600}.m span{display:block;color:var(--muted);font-size:13px}
footer .wrap{padding-bottom:16px}
#box{display:flex;align-items:flex-end;gap:8px;background:var(--card);border-radius:26px;padding:6px 6px 6px 20px;border:1px solid transparent}
#box:focus-within{border-color:var(--accent)}
textarea{flex:1;background:none;border:0;outline:none;color:var(--text);font:inherit;resize:none;padding:8px 0;max-height:180px;min-height:39px}
textarea::placeholder{color:var(--muted)}
#go{width:40px;padding:0;flex:none;font-family:"Segoe Fluent Icons","Segoe MDL2 Assets";font-size:15px}
#add{width:40px;padding:0;flex:none;background:none;color:var(--muted);font-family:"Segoe Fluent Icons","Segoe MDL2 Assets";font-size:16px;margin-left:-14px}
#add:hover{background:var(--item);color:var(--text)}
#pics{display:flex;flex-wrap:wrap;gap:8px;align-items:center}#pics:not(:empty){margin-bottom:8px}
.pic{position:relative;width:72px;height:72px;border-radius:18px;background:var(--card);display:flex;align-items:center;justify-content:center;font-family:"Segoe Fluent Icons","Segoe MDL2 Assets";color:var(--accentText);font-size:22px}
.pic img{width:100%;height:100%;object-fit:cover;border-radius:18px}
.pic button{position:absolute;top:-6px;right:-6px;width:26px;min-height:26px;padding:0;font-size:10px;background:var(--hover)}
#need{flex:1;min-width:240px;display:flex;gap:12px;align-items:center;justify-content:space-between;font-size:13px;color:var(--muted)}
#need.bad{color:var(--danger)}
.shown{display:flex;flex-wrap:wrap;gap:8px}.shown.mine{justify-content:flex-end}
.shown .p{padding:0;background:none;border-radius:20px;min-height:0;line-height:0}
.shown img{display:block;max-width:220px;max-height:220px;border-radius:20px;background:var(--card)}
.shown .big img{max-width:min(100%,560px);max-height:560px;border-radius:26px}
.shown .cap2{flex-basis:100%;display:flex;gap:12px;align-items:center;color:var(--muted);font-size:13px;line-height:1.5}
.shown .cap2 button{min-height:32px;padding:0 14px;font-size:13px}
.getit{background:var(--card);border-radius:26px;padding:16px 20px;display:flex;gap:16px;align-items:center;justify-content:space-between;font-size:14px}
pre{position:relative}pre .copy{position:absolute;top:8px;right:8px;opacity:0}pre:hover .copy,pre .copy:focus-visible{opacity:1}
.copy,.acts button{min-height:30px;padding:0 12px;font:13px "Segoe UI Variable Text","Segoe UI",sans-serif;background:var(--hover);color:var(--text)}
.acts{display:flex;gap:8px;margin-top:-8px}.acts button{background:none;color:var(--muted)}.acts button:hover{background:var(--item);color:var(--text)}
body.drop #box{border-color:var(--accent);background:var(--accentBg)}
#small{color:var(--muted);font-size:12px;text-align:center;margin-top:8px}
@keyframes b{50%{opacity:.35}}.run .ic,#dots{animation:b 1.4s infinite}
@media (prefers-reduced-motion:reduce){.run .ic,#dots{animation:none}}
</style></head><body>
<header><div class="wrap"><div class="t"><h1>Local AI</h1><div id="state"></div></div><button id="model" aria-expanded="false">Model</button><button id="new">New chat</button><button id="close">Done</button></div></header>
<div class="wrap"><div id="models" hidden></div></div>
<div id="log"><div class="wrap" id="list"></div></div>
<footer><div class="wrap"><div id="pics"></div><div id="box"><button id="add" title="Add a picture" aria-label="Add a picture">&#xE8B9;</button><input id="file" type="file" accept="image/*,.heic,.heif,.avif,.dng,.arw,.srw" multiple hidden><textarea id="q" rows="1" placeholder="Ask something, or say what to do on this PC" maxlength="20000" spellcheck="false"></textarea><button id="go" class="primary" title="Send" aria-label="Send">&#xE724;</button></div>
<div id="small">It can be wrong, so check what matters. <span id="net"></span></div></div></footer>
<script>
const send=m=>window.chrome.webview.postMessage(JSON.stringify(m)), $=id=>document.getElementById(id);
const el=(t,c,x)=>{const e=document.createElement(t); if(c) e.className=c; if(x!=null) e.textContent=x; return e;};
const ICON={app:'\uE71D',look:'\uE7B3',click:'\uE962',type:'\uE765',file:'\uE7C3',folder:'\uE8B7',find:'\uE721',web:'\uE774',delete:'\uE74D',close:'\uE711',sum:'\uE8EF',get:'\uE896',note:'\uE7BA',picture:'\uE8B9',build:'\uE90F',chart:'\uE9D2'};
const TIPS=['How full is my battery?','What is the weather in Berlin tomorrow?','Find my newest PDF in Downloads','Make the screen a bit darker','Write a shopping list to my desktop','Draw a red fox in the snow'];
let pics=[], picNo='';
let items=[], st={model:'ready',engine:'off'}, ask=null, busy=false, reading=null, doing='', open=new Set(), choose=false, web=true;

// a little Markdown, built from text nodes only
function spans(p,s){ for(const m of s.matchAll(/\*\*(.+?)\*\*|`([^`]+)`|([^*`]+|[*`])/g)){ if(m[1]!=null) p.append(el('strong','',m[1])); else if(m[2]!=null) p.append(el('code','',m[2])); else p.append(m[3]); } }
function md(box,s){
  box.textContent=''; let list=null, para=null, code=null;
  for(const l of s.split('\n')){
    if(/^\s*```/.test(l)){ if(code) code=null; else { const p=el('pre'), c=el('code'); code=c; p.append(copyBtn(()=>c.textContent),c); box.append(p); } list=para=null; continue; }
    if(code){ code.append(l+'\n'); continue; }
    let m;
    if(!l.trim()){ list=para=null; }
    else if(m=l.match(/^#{1,6}\s+(.*)/)){ const h=el('h3'); spans(h,m[1]); box.append(h); list=para=null; }
    else if(m=l.match(/^\s*(?:([-*•])|(\d+)[.)])\s+(.*)/)){ const t=m[1]?'UL':'OL'; if(!list||list.tagName!==t){ list=el(t); if(m[2]) list.start=+m[2]; box.append(list); } const i=el('li'); spans(i,m[3]); list.append(i); para=null; }
    else { if(para) para.append(el('br')); else { para=el('p'); box.append(para); } list=null; spans(para,l); }
  }
}
const copyBtn=f=>{ const b=el('button','copy','Copy'); b.onclick=()=>{ send({t:'copy',text:f()}); }; return b; };
const atEnd=()=>{const l=$('log'); return l.scrollHeight-l.scrollTop-l.clientHeight<60;};
const toEnd=()=>{const l=$('log'); l.scrollTop=l.scrollHeight;};

function draw(){
  const list=$('list'), end=atEnd(); list.textContent='';
  if(!items.length) list.append(hello());
  let steps=null;
  items.forEach((it,i)=>{
    if(it.k==='step'){
      if(!steps){ steps=el('div','steps'); list.append(steps); }
      const run=it.state==='running'||it.state==='asking', s=el('button','step '+it.state+(run?' run':''));
      s.append(el('span','ic',ICON[it.icon]||ICON.app), el('span','x',it.text), el('span','s',{running:'…',asking:'Waiting for you',denied:'Not done',error:'Didn’t work',done:'Done'}[it.state]||''));
      steps.append(s);
      if(it.pics&&it.pics.length){ steps=null; list.append(shown(it)); }
      else if(it.detail){ s.setAttribute('aria-expanded',open.has(i)); s.onclick=()=>{ open.has(i)?open.delete(i):open.add(i); draw(); }; if(open.has(i)) steps.append(el('div','more',it.detail)); }
    } else if(it.k==='get'){ steps=null; const d=el('div','getit'); d.append(el('span','',it.text)); const b=getPart(it.what); if(b) d.append(b); list.append(d); }
    else { steps=null; if(it.pics) list.append(shown(it)); if(it.k==='user'&&!it.text) return; const d=el('div',it.k); if(it.k==='ai') md(d,it.text); else d.textContent=it.text; list.append(d); it.el=d;
      if(it.k==='ai'&&it.text&&!(busy&&i===items.length-1)){ const r=el('div','acts'); r.append(copyBtn(()=>it.text)); if(i===items.length-1&&canAgain()){ const b=el('button','','Try again'); b.title='Another answer to the same question'; b.onclick=again; r.append(b); } list.append(r); } }
  });
  if(ask) list.append(card());
  else if(busy && !(items.length && items[items.length-1].k==='ai')){ const d=el('div','note'); d.id='dots'; d.textContent=waiting(); list.append(d); }
  if(end) toEnd();
}
const canAgain=()=>!busy&&!ask&&st.model==='ready'&&typeof sd!=='undefined'&&(sd.cur||{}).again===true;
function again(){ if(!canAgain()) return; busy=true; reading=null; doing=''; send({t:'again'}); all(); }
// pictures of a message or a step; kept, because drawing them anew each time would flicker
function shown(it){
  if(it.shown&&it.shownOf===it.pics) return it.shown;
  const d=el('div','shown'+(it.k==='user'?' mine':''));
  for(const p of it.pics){
    const b=el('button','p'+(p.large?' big':'')), i=el('img'); i.src=p.thumb; i.alt=it.k==='user'?'Your picture':it.text||'Picture'; b.title='Open'; b.onclick=()=>send({t:'picture',path:p.path}); b.append(i); d.append(b);
    if(p.large){ const c=el('div','cap2',p.path.split('\\').slice(-3).join(' \u203A ')), f=el('button','','Show in folder'); f.onclick=()=>send({t:'picture',path:p.path,do:'folder'}); c.append(f); d.append(c); }
    i.onload=()=>{ if(typeof spot!=='undefined'&&spotOn()) toSpot(); else if(near) toEnd(); }; // it has its height only now
  }
  const near=atEnd(); it.shown=d; it.shownOf=it.pics; return d;
}
// The button that gets the part that sees or the one that draws. Nothing if it is here.
function getPart(what){
  const eyes=what==='eyes'; if(eyes?st.sees:st.draws) return el('span','note','It is here now. Ask again.');
  const on=st.getting===what, size=eyes?st.eyesSize:st.drawSize, b=el('button',on?'':'primary',on?(st.progress==null?'Checking…':'Stop, '+Math.floor((st.progress||0)*100)+' % of '+size):(eyes?st.begunEyes:st.begunDraw)?'Continue download':'Download '+size);
  b.disabled=!on&&!!st.getting; b.onclick=()=>send(on?{t:'download'}:{t:'download',m:what}); return b;
}
function drawPics(){
  const c=$('pics'); c.textContent='';
  pics.forEach((p,i)=>{ const d=el('div','pic',p.thumb?null:ICON.picture); if(p.thumb){ const m=el('img'); m.src=p.thumb; m.alt=p.name; d.append(m); } d.title=p.name; const x=el('button','',ICON.close); x.title='Remove'; x.setAttribute('aria-label','Remove '+p.name); x.onclick=()=>{ pics.splice(i,1); picNo=''; drawPics(); bar(); }; d.append(x); c.append(d); });
  if(picNo){ const n=el('div','bad',picNo); n.id='need'; c.append(n); }
  else if(pics.length&&st.model==='ready'&&!st.sees){ const n=el('div'); n.id='need'; n.append(el('span','',st.getting==='eyes'?'It can see your picture when the download is finished.':'To see pictures, the model needs one more file. It is downloaded once and stays on this PC.'),getPart('eyes')); c.append(n); }
}
const data=f=>new Promise((ok,no)=>{ const r=new FileReader(); r.onload=()=>ok(r.result); r.onerror=no; r.readAsDataURL(f); });
async function addPics(files){
  picNo='';
  for(const f of files){
    if(!/^image\//.test(f.type)&&!/\.(heic|heif|avif|dng|arw|srw|tiff?)$/i.test(f.name||'')){ picNo='Only pictures can be added here. For other files, connect their folder.'; continue; }
    if(pics.length>=6){ picNo='Six pictures are the most for one message.'; break; }
    const p={name:f.name||'Picture'};
    try{ // smaller, so that it is with the model at once
      const b=await createImageBitmap(f), s=Math.min(1,1600/Math.max(b.width,b.height)), c=el('canvas'); c.width=Math.max(1,Math.round(b.width*s)); c.height=Math.max(1,Math.round(b.height*s));
      const x=c.getContext('2d'); x.fillStyle='#fff'; x.fillRect(0,0,c.width,c.height); x.imageSmoothingQuality='high'; x.drawImage(b,0,0,c.width,c.height); b.close(); p.data=c.toDataURL('image/jpeg',.92); p.thumb=p.data;
    }catch(e){ if(f.size>4e7){ picNo='This picture is too large.'; continue; } try{ p.data=await data(f); }catch(e){ picNo='This picture can’t be read.'; continue; } } // Windows may know the format
    pics.push(p);
  }
  drawPics(); bar(); $('q').focus();
}
function ready(){ return 'Getting ready, only this first time: '+Math.floor((st.read||0)*100)+' %'; }
function waiting(){ return st.engine==='loading'?'Loading the model…':st.engine==='preparing'?'Preparing Large, only once: '+Math.floor((st.read||0)*100)+' %':st.engine==='reading'?ready():reading!=null?'Reading… '+Math.round(reading*100)+' %':doing||'Thinking…'; }
function hello(){
  const h=el('div'); h.id='hello';
  if(st.model==='ready'){
    h.append(el('h2','','What can I do for you?'), el('p','','I run on this PC. I can answer questions, look at pictures and draw new ones, search the internet, find and tidy up files, open and install apps, read what is in a window, click and type. I ask once per chat before I use the PC, and again before every important step.'));
    const t=el('div'); t.id='tips'; for(const s of TIPS){ const b=el('button','',s); b.onclick=()=>{ $('q').value=s; grow(); $('q').focus(); }; t.append(b); } h.append(t); return h;
  }
  h.append(el('h2','','The model isn’t here yet'));
  const g=el('div'); g.id='get';
  if(st.model==='elsewhere') g.append('The writing helper is downloading it right now. Come back when it is finished.');
  else if(st.model==='checking') g.append('Checking the downloaded file…');
  else {
    const on=st.model==='loading';
    g.append(on?'Downloading Gemma 4 E4B: '+Math.floor((st.progress||0)*100)+' % of 4.2 GB':'Gemma 4 E4B by Google runs only on this PC. It is downloaded once: 4.2 GB, so better not over a phone’s hotspot. While it is in use it needs about 5 GB of memory.');
    if(on){ const b=el('div','bar'), i=el('i'); i.style.width=(st.progress||0)*100+'%'; b.append(i); g.append(b); }
    const b=el('button',on?'':'primary',on?'Stop':st.begun?'Continue download':'Download 4.2 GB'); if(!on) b.style.marginTop='16px'; b.onclick=()=>send({t:'download'}); g.append(el('div'),b);
  }
  h.append(g); return h;
}
function card(){
  const c=el('div'); c.id='ask'; c.append(el('b','',ask.title), el('div','d',ask.detail));
  const b=el('div','b'), at=Date.now();
  const add=(t,v,k)=>{ const x=el('button',k,t); x.onclick=()=>{ if(Date.now()-(ask.at||at)<500) return; send({t:'answer',id:ask.id,c:v}); }; b.append(x); };
  add('Allow','allow','primary'); add('Don’t allow','no','');
  c.append(b); return c;
}
function bar(){
  const s=$('state'); s.className=st.note?'bad':'';
  s.textContent=st.note||(st.model!=='ready'?'':(st.coder?'Qwen4 35B':st.large?'Gemma 4 26B':st.small&&!st.free?'Gemma 4 E2B':'Gemma 4 E4B')+(st.free?', uncensored':'')+(st.mode!=='fast'&&!st.large&&!st.coder?', thinks first':'')+(st.npu?', on the NPU':st.card?', on the graphics card':'')+(st.hint?' ('+st.hint+')':'')+' · '+{off:'not loaded',loading:'loading…',preparing:'preparing, only once: '+Math.floor((st.read||0)*100)+' %',reading:'getting ready, '+Math.floor((st.read||0)*100)+' %',ready:'ready'}[st.engine]);
  const g=$('go'); g.textContent=busy?'\uE71A':'\uE724'; g.title=busy?'Stop':'Send'; g.setAttribute('aria-label',g.title); g.disabled=!busy&&(st.model!=='ready'||!$('q').value.trim()&&!pics.length||pics.length>0&&!st.sees); $('add').disabled=st.model!=='ready';
  $('q').disabled=st.model!=='ready'; $('new').disabled=!items.length;
}
function models(){
  const p=$('models'); p.hidden=!choose; $('model').setAttribute('aria-expanded',choose); if(!choose) return; p.textContent='';
  const row=(name,text,on,label,act,off)=>{ const r=el('div','m'), d=el('div'); d.append(el('b','',name),el('span','',text)); const b=el('button',on?'':'primary',label); b.disabled=off; b.onclick=act; r.append(d,b); p.append(r); };
  row('Internet','Searches with Parallel, which gets only the search words, and reads web pages. Once the AI has seen your files or windows in a chat, it shows you search words that are not your own before it searches.',web,web?'Switch off':'Switch on',()=>send({t:'web',on:!web}),false);
  const pct=Math.floor((st.progress||0)*100);
  const pick=(m,name,text)=>row(name,text,st.mode===m,st.mode===m?'In use':'Use',()=>send({t:'mode',m}),busy||st.mode===m);
  const load=(what,name,text,size,begun,act)=>{ const get=st.getting===what; row(name,text+(get?(st.progress==null?' Checking the downloaded file…':' Downloading: '+pct+' % of '+size):' Download once: '+size+'.'),get,get?'Stop':begun?'Continue download':'Download',()=>send(get?{t:'download'}:act),!get&&(busy||!!st.getting)); };
  row('Uncensored','Versions of the same models that others changed so that they don’t refuse. They take their own space on the SSD, and what they say can be wrong or harmful. What the app itself asks or never does stays the same.',st.uncensored,st.uncensored?'Switch off':'Switch on',()=>send({t:'uncensored',on:!st.uncensored}),busy);
  if(st.uncensored&&!st.hasSmall) load('small','Fast and Thinks first','Gemma 4 E4B, uncensored. Until it is here, the usual one answers.','4.3 GB',st.begunSmall,{t:'download',m:'small'});
  pick('fast','Fast','Gemma 4 E4B acts at once. Good for questions and short tasks. About 5 GB of memory.');
  pick('think','Thinks first','The same model, but it plans before every step. Better with tasks of several steps, and slower. About 5 GB of memory.');
  const part=(what,name,text,here,size,begun)=>here?row(name,text,true,'Here',()=>{},true):load(what,name,text,size,begun,{t:'download',m:what});
  part('eyes','Pictures: see them','Describes photos, reads text in screenshots and answers questions about them. One more file for the model that is in use.',st.sees,st.eyesSize,st.begunEyes);
  if(st.canDraw) part('draw','Pictures: draw them','FLUX.2 klein 4B draws what you describe, on this PC. '+(st.hasCard?'It uses the graphics card. ':'A picture takes a few minutes, and the PC is busy meanwhile. ')+'It is loaded only while it draws.',st.draws,st.drawSize,st.begunDraw);
  const large=st.hasCard?'Gemma 4 26B, a much larger model. It runs on the graphics card; what doesn’t fit there stays in the PC’s memory. Better at writing programs. Made for a card with 16 GB.':'Gemma 4 26B, a much larger model that mostly stays on the SSD. Better at writing programs, but slow: one to three words a second. Needs 5 GB of free memory; when there is less, E4B answers.';
  const code='Qwen4 35B, the best one for writing programs. It runs on the graphics card and in the PC’s memory: made for a card with 16 GB and a PC with 32 GB. It thinks briefly before it answers.';
  if(st.canCode||st.hasCode){ if(st.hasCode) pick('code','Coding',code); else load('code','Coding',code,'35.2 GB',st.begunCode,{t:'mode',m:'code'}); }
  if(st.hasLarge) pick('large','Large',large); else load('large','Large',large,'14.2 GB',st.begunLarge,{t:'mode',m:'large'});
}
const all=()=>{ draw(); bar(); models(); if(pics.length||picNo) drawPics(); };
function grow(){ const q=$('q'); q.style.height='auto'; q.style.height=Math.min(q.scrollHeight,180)+'px'; bar(); }
function go(){ if(busy) return send({t:'stop'}); const t=$('q').value.trim(); if(!t&&!pics.length||st.model!=='ready') return; if(pics.length&&!st.sees) return drawPics(); if(!folderThere(t)) return; busy=true; reading=null; doing=''; send({t:'ask',text:t,pics:pics.map(p=>p.data)}); pics=[]; picNo=''; drawPics(); $('q').value=''; grow(); toEnd(); }
$('go').onclick=go; $('q').oninput=grow;
$('q').onkeydown=e=>{ if(e.key==='Enter'&&!e.shiftKey&&!e.isComposing){ e.preventDefault(); if(!busy) go(); } };
$('add').onclick=()=>$('file').click(); $('file').onchange=e=>{ addPics([...e.target.files]); e.target.value=''; };
document.addEventListener('paste',e=>{ const f=[...(e.clipboardData||{}).files||[]]; if(f.length&&!/^(INPUT|SELECT)$/.test(e.target.tagName)&&!e.clipboardData.getData('text/plain')){ e.preventDefault(); addPics(f); } });
{ let over=0; const files=e=>[...(e.dataTransfer||{}).types||[]].includes('Files');
  addEventListener('dragenter',e=>{ if(files(e)){ over++; document.body.classList.add('drop'); } }); addEventListener('dragleave',e=>{ if(files(e)&&--over<=0){ over=0; document.body.classList.remove('drop'); } });
  addEventListener('dragover',e=>{ if(files(e)){ e.preventDefault(); e.dataTransfer.dropEffect='copy'; } }); addEventListener('drop',e=>{ over=0; document.body.classList.remove('drop'); if(files(e)){ e.preventDefault(); if(st.model==='ready') addPics([...e.dataTransfer.files]); } }); }
$('model').onclick=()=>{ choose=!choose; models(); }; $('new').onclick=()=>send({t:'new'}); $('close').onclick=()=>send({t:'close'});
document.addEventListener('keydown',e=>{ if(e.key==='Escape'&&busy) send({t:'stop'}); });
let due=false; const soon=()=>{ if(!due){ due=true; requestAnimationFrame(()=>{ due=false; all(); }); } };
window.chrome.webview.addEventListener('message',e=>{
  const m=e.data; if(!m) return;
  switch(m.t){
    case 'all': items=m.items; st=m.status; ask=m.ask; busy=m.busy; web=m.web; $('net').textContent=web?'It runs on this PC and searches the web.':'It runs on this PC, internet is off.'; for(const [k,v] of Object.entries(m.pal)) document.documentElement.style.setProperty('--'+k,v); all(); toEnd(); if(!busy) $('q').focus(); return;
    case 'add': items.push(m.item); reading=null; doing=''; { const end=m.item.k==='user'||atEnd(); all(); if(end) toEnd(); } return;
    case 'set': items[m.i]=m.item; soon(); return;
    case 'more': { const it=items[m.i]; if(!it) return; it.text+=m.text; if(it.el&&it.k==='ai'){ const end=atEnd(); md(it.el,it.text); if(end) toEnd(); } return; }
    case 'clear': items=[]; open.clear(); all(); return;
    case 'status': st=m; soon(); return;
    case 'doing': doing=m.text; reading=null; if($('dots')) $('dots').textContent=waiting(); return;
    case 'reading': reading=m.p; if($('dots')) $('dots').textContent=waiting(); return;
    case 'busy': busy=m.on; if(!busy){ ask=null; } all(); if(!busy) $('q').focus(); return;
    case 'ask': ask=m; ask.at=Date.now(); all(); toEnd(); return;
    case 'asked': ask=null; all(); return;
  }
});
bar(); send({t:'ready'});
</script></body></html>"##;
