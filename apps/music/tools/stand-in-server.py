import io, json, sys, time, threading, random, hashlib, colorsys
from http.server import ThreadingHTTPServer, BaseHTTPRequestHandler
from urllib.parse import urlparse, parse_qs, unquote
from PIL import Image, ImageDraw
W="Silver Harbour Midnight Paper Lanterns Northern Lines Slow Water Golden Static Hollow Bells Electric Fields Quiet Thunder Glass Rivers".split()
AR=["Mira Holt","The Paper Foxes","Kolya & Finn","夜の海","Ánima Sur","Low Tide Club","Nordlicht","Juno Vale"]
def rnd(*k): return random.Random("|".join(map(str,k)))
def imgs(k): return [{"url":f"https://i.scdn.co/image/{s}/{k}","width":s,"height":s} for s in (640,300,64)]
def artist(i,full=False):
    a={"id":f"artist{i}","name":AR[i%8],"type":"artist","uri":f"spotify:artist:artist{i}"}
    if full: a["images"]=imgs(f"ar{i}")
    return a
def album(i,wrap=False):
    r=rnd("al",i); a={"type":"album","id":f"album{i}","uri":f"spotify:album:album{i}","name":" ".join(r.sample(W,2)),"release_date":f"{r.randint(1990,2026)}-01-01","artists":[artist(i%8)],"images":imgs(f"al{i}"),"total_tracks":12}
    return {"added_at":"x","album":a} if wrap else a
def track(i,al=None,bare=False):
    r=rnd("t",i); t={"type":"track","id":f"track{i}","uri":f"spotify:track:track{i}","name":" ".join(r.sample(W,r.choice([1,2,2,3]))) + (" (A very long remastered live version from the old town hall, 2019)" if i%11==5 else ""),"duration_ms":r.randint(120,330)*1000,"explicit":i%7==0,"is_playable":i%13!=6,"artists":[artist(i%8)]+([artist((i+3)%8)] if i%4==1 else [])}
    if not bare: t["album"]=album(al if al is not None else i%30)
    return t
def playlist(i):
    n=["Morning coffee","Road trip 2026","Deep focus","Friday night","Rainy days","Running 160 bpm","Vinyl finds","Sing along","Winter","Party at Tom's, all night long with friends","한국 인디","Old favourites"]
    return {"type":"playlist","id":f"playlist{i}","uri":f"spotify:playlist:playlist{i}","name":n[i%12]+("" if i<12 else f" {i}"),"owner":{"id":"me1" if i%3 else "other","display_name":"Test Person" if i%3 else "Someone Else"},"collaborative":False,"images":imgs(f"pl{i}"),"items":{"total":PL.get(i,130)}}
PL={0:3000}
S={"playing":False,"track":track(5),"pos":61000,"t":time.time(),"shuffle":False,"repeat":"off","ctx":"spotify:playlist:playlist2","vol":45}
SAVED=set(["spotify:track:track5"]); LOG=[]
DEV=[{"id":"dev1","name":"Kitchen speaker","type":"Speaker","is_active":True,"volume_percent":45,"supports_volume":True},{"id":"dev2","name":"Phone","type":"Smartphone","is_active":False,"volume_percent":100,"supports_volume":False}]
def page(f,total,q):
    o=int(q.get("offset",["0"])[0]); l=int(q.get("limit",["20"])[0])
    return {"items":[f(i) for i in range(o,min(total,o+l))],"total":total,"offset":o,"limit":l,"next":"x" if o+l<total else None}
class H(BaseHTTPRequestHandler):
    protocol_version="HTTP/1.1"
    def log_message(s,*a): pass
    def out(s,v,code=200,ct="application/json",h={}):
        b=v if isinstance(v,bytes) else (b"" if v is None else json.dumps(v).encode())
        s.send_response(code); s.send_header("Content-Type",ct); s.send_header("Content-Length",str(len(b)))
        for k,x in h.items(): s.send_header(k,x)
        s.end_headers(); s.wfile.write(b)
    def handle_one(s,m):
        u=urlparse(s.path); q=parse_qs(u.query); p=u.path
        n=int(s.headers.get("Content-Length") or 0); raw=s.rfile.read(n) if n else b''; body=None
        if p=='/api/token': LOG.append('TOKEN '+raw.decode()); time.sleep(S.get('slowtoken',0)); return s.out({'access_token':'a1','refresh_token':'r1','expires_in':S.get('expires',3600)})
        body=json.loads(raw) if n else None
        if p.startswith("/image/"):
            _,_,size,k=p.split("/"); size=int(size); r=rnd(k); h=r.random()
            c=lambda d,v: tuple(int(x*255) for x in colorsys.hsv_to_rgb((h+d)%1,.65,v))
            im=Image.new("RGB",(size,size),c(0,.75)); d=ImageDraw.Draw(im)
            for j in range(4):
                x,y,z=r.random()*size,r.random()*size,size*(.2+r.random()*.4); d.ellipse((x-z,y-z,x+z,y+z),fill=c(.08*j,.4+.15*j))
            b=io.BytesIO(); im.save(b,"JPEG",quality=85); return s.out(b.getvalue(),ct="image/jpeg")
        if p=="/log": x=list(LOG); LOG.clear(); return s.out(x)
        if p=="/set":
            for k,v in q.items(): S[k]=json.loads(v[0])
            S["t"]=time.time(); return s.out(S)
        LOG.append(f"{m} {s.path}"+(f" {json.dumps(body)}" if body else ""))
        if not s.headers.get("Authorization","").startswith("Bearer "): return s.out({"error":{"message":"No token"}},401)
        time.sleep(S.get('slow',.05))
        if S.get('down'): return s.out({'error':{'message':'down'}},503)
        p=p[3:]; a=p.strip("/").split("/")
        if S.get("limit429"): S["limit429"]=False; return s.out({"error":{"message":"rate"}},429,h={"Retry-After":"3"})
        if p=="/me": return s.out({"id":"me1","display_name":"Test Person"})
        if p=="/me/albums": return s.out(page(lambda i:album(i,True),64,q))
        if p=="/me/playlists" and m=="GET": return s.out(page(playlist,30,q))
        if p=="/me/playlists": return s.out({"id":"playlist29"},201)
        if p=="/me/top/artists": return s.out({"items":[artist(i,True) for i in range(8)]})
        if p=="/me/following": return s.out({"artists":{"items":[artist(i,True) for i in range(8)],"cursors":{"after":None}}})
        if p=="/me/player/recently-played": return s.out({"items":[{"track":track(i)} for i in (3,3,40,11,8,22,17,5,9,31,2)]})
        if p=="/me/tracks": return s.out(page(lambda i:{"track":track(i*3)},842,q))
        if p=="/me/library/contains": return s.out([x in SAVED for x in q["uris"][0].split(",")])
        if p=="/me/library":
            for x in q["uris"][0].split(","): (SAVED.add if m=="PUT" else SAVED.discard)(x)
            return s.out(None)
        if a[0]=="playlists" and len(a)==2:
            i=int(a[1][8:]); return s.out(playlist(i)) if i!=9 else s.out({"error":{"message":"Not found."}},404)
        if a[0]=="playlists" and a[2]=="items":
            i=int(a[1][8:])
            if m!="GET": return s.out({"snapshot_id":"x"},201)
            return s.out(page(lambda j:{"item":None if j==3 else track(i*50+j)},PL.get(i,130),q))
        if a[0]=="albums" and len(a)==2: return s.out(album(int(a[1][5:])))
        if a[0]=="albums": n=int(a[1][5:]); return s.out(page(lambda j:track(n*12+j,bare=True),12,q))
        if a[0]=="artists" and len(a)==2: return s.out(artist(int(a[1][6:]),True))
        if a[0]=="artists": n=int(a[1][6:]); return s.out(page(lambda j:album(n+8*j),24,q))
        if p=="/search":
            t=q["type"][0]; x=q["q"][0]; r={}
            if x=="fail": return s.out({"error":{"message":"boom"}},500)
            none=x=="zzz"
            if x.startswith("artist:"): n=AR.index(x[8:-1]); r["tracks"]=page(lambda j:track(n+8*j),50,q)
            else:
                sd=int(hashlib.md5(x.encode()).hexdigest()[:4],16)
                if "track" in t: r["tracks"]=page(lambda j:track(sd%50+j),0 if none else 60,q)
                if "album" in t: r["albums"]=page(lambda j:album(sd%20+j),0 if none else 10,q)
                if "artist" in t: r["artists"]=page(lambda j:artist(j,True),0 if none else 8,q)
                if "playlist" in t: pg=page(playlist,0 if none else 10,q); pg["items"][1:2]=[None] if pg["items"] else []; r["playlists"]=pg
            return s.out(r)
        if p=="/me/player" and m=="GET":
            if S.get("nothing"): return s.out(None,204)
            pos=S["pos"]+(int((time.time()-S["t"])*1000) if S["playing"] else 0)
            return s.out({"device":dict(DEV[0],volume_percent=S["vol"]),"is_playing":S["playing"],"item":S["track"],"progress_ms":pos,"shuffle_state":S["shuffle"],"repeat_state":S["repeat"],"context":{"uri":S["ctx"]} if S["ctx"] else None,"actions":{"disallows":{}}})
        if p=="/me/player/devices": return s.out({"devices":DEV})
        if p=="/me/player/queue" and m=="GET": return s.out({"queue":[track(i) for i in range(50,70)]})
        if a[:2]==["me","player"]:
            c=a[2] if len(a)>2 else "transfer"
            if c=="play" and body and "collection" in body.get("context_uri",""): return s.out({"error":{"message":"Can't have offset for context type"}},400)
            now=S["pos"]+(int((time.time()-S["t"])*1000) if S["playing"] else 0); S["pos"]=now; S["t"]=time.time()
            if c=="play":
                S["playing"]=True
                if body:
                    S["ctx"]=body.get("context_uri"); S["pos"]=body.get("position_ms",0); of=body.get("offset",{})
                    if "uris" in body: S["track"]=track(int(body["uris"][of.get("position",0)][19:]))
                    elif "uri" in of: S["track"]=track(int(of["uri"][19:]))
                    elif "playlist" in S["ctx"]: S["track"]=track(int(S["ctx"][25:])*50+of.get("position",0))
            if c=="pause": S["playing"]=False
            if c=="seek": S["pos"]=int(q["position_ms"][0])
            if c=="shuffle": S["shuffle"]=q["state"][0]=="true"
            if c=="repeat": S["repeat"]=q["state"][0]
            if c=="volume": S["vol"]=int(q["volume_percent"][0])
            if c=="next": S["track"]=track(50); S["pos"]=0
            return s.out(None,204)
        s.out({"error":{"message":"unknown "+p}},404)
    def do_GET(s): s.handle_one("GET")
    def do_PUT(s): s.handle_one("PUT")
    def do_POST(s): s.handle_one("POST")
    def do_DELETE(s): s.handle_one("DELETE")
ThreadingHTTPServer(("127.0.0.1",int(sys.argv[1])),H).serve_forever()
