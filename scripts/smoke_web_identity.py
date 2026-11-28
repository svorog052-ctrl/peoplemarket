"""R3G2 HTTP integration using isolated synthetic external signer processes."""
import http.client,json,socket,subprocess,sys,tempfile,time,base64,struct,zlib,hashlib
from pathlib import Path
base=Path(__file__).resolve().parents[1]
suffix=".exe" if sys.platform=="win32" else ""
exe=base/"target/debug/examples"/("web_identity"+suffix)
signer=base/"target/debug/examples"/("portable_identity"+suffix)
with socket.socket() as s:s.bind(("127.0.0.1",0));port=s.getsockname()[1]
origin=f"http://127.0.0.1:{port}"
def req(path,data=None,cookie=None,headers=None):
    c=http.client.HTTPConnection("127.0.0.1",port,timeout=10)
    h={}
    if data is not None:h.update({"Origin":origin,"Sec-Fetch-Site":"same-origin","Content-Type":"application/json"})
    if cookie:h["Cookie"]=cookie
    h.update(headers or {})
    try:
        c.request("GET" if data is None else "POST",path,body=json.dumps(data).encode() if data is not None else None,headers=h)
        r=c.getresponse();return r.status,r.getheaders(),r.read()
    finally:c.close()
def js(r):return json.loads(r[2])
def getcookie(r,name):
    return next(v.split(";",1)[0] for k,v in r[1] if k.lower()=="set-cookie" and v.startswith(name+"="))
def start(root):
    p=subprocess.Popen([str(exe),str(root),str(port)],stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
    try:
        for _ in range(50):
            try:
                if req("/")[0]==200:return p
            except OSError:pass
            if p.poll() is not None:raise RuntimeError("server exited")
            time.sleep(.2)
        raise RuntimeError("server not ready")
    except BaseException:p.terminate();p.wait(timeout=10);raise
def stop(p):
    if p is not None and p.poll() is None:p.terminate();p.wait(timeout=10)
def client():
    p=subprocess.Popen([str(signer),"--client"],stdin=subprocess.PIPE,stdout=subprocess.PIPE,text=True,encoding="utf-8")
    return p,json.loads(p.stdout.readline())
def sign(p,challenge):
    p.stdin.write(json.dumps(challenge)+"\n");p.stdin.flush()
    return json.loads(p.stdout.readline())["proof"]
def challenge(author):
    r=req("/api/challenge",{"author":author})
    assert r[0]==200
    return js(r),getcookie(r,"pm_web_challenge")
def login(p,author):
    c,b=challenge(author);proof=sign(p,c)
    r=req("/api/login",{"proof":proof},b)
    assert r[0]==200 and js(r)["author"]==author
    return getcookie(r,"pm_web_session"),proof,b
with tempfile.TemporaryDirectory() as tmp:
    root=Path(tmp);(root/"web-identity-lab").touch()
    server=a=b=None
    try:
        server=start(root);a,alice=client();b,bob=client()
        assert req("/api/me")[0]==401
        assert req("/identity.js")[0]==200 and b"window.nostr" in req("/identity.js")[2]
        assert req("/identity.css")[0]==200
        assert req("/",headers={"Host":"invalid.example"})[0]==400
        assert req("/api/challenge",{"author":alice["author"]},headers={"Origin":"http://invalid.example"})[0]==403
        assert req("/api/challenge",{"author":alice["author"]},headers={"Sec-Fetch-Site":"cross-site"})[0]==403
        c,ac=challenge(alice["author"]);d,bc=challenge(bob["author"])
        proof=sign(a,c)
        assert req("/api/login",{"proof":proof})[0]==403
        assert req("/api/login",{"proof":proof},"pm_web_challenge="+c["nonce"])[0]==403
        assert req("/api/login",{"proof":proof},bc)[0]==403
        assert req("/api/login",{"proof":proof},ac,headers={"Origin":"null"})[0]==403
        r=req("/api/login",{"proof":proof},ac)
        assert r[0]==200
        alice_cookie=getcookie(r,"pm_web_session")
        assert any("HttpOnly" in v and "SameSite=Strict" in v for k,v in r[1] if k.lower()=="set-cookie" and v.startswith("pm_web_session="))
        assert req("/api/login",{"proof":proof},ac)[0]==403
        r=req("/api/login",{"proof":sign(b,d)},bc);assert r[0]==200
        bob_cookie=getcookie(r,"pm_web_session")
        ma=js(req("/api/me",cookie=alice_cookie));mb=js(req("/api/me",cookie=bob_cookie))
        assert ma["author"]==alice["author"] and mb["author"]==bob["author"] and ma["csrf"]!=mb["csrf"]
        assert req("/api/publish",{"csrf":ma["csrf"],"event":alice["listing"]})[0]==401
        assert req("/api/publish",{"csrf":"invalid","event":alice["listing"]},alice_cookie)[0]==403
        assert req("/api/publish",{"csrf":ma["csrf"],"event":bob["listing"]},alice_cookie)[0]==403
        raw=json.loads(alice["listing"]);raw["content"]="tampered"
        assert req("/api/publish",{"csrf":ma["csrf"],"event":json.dumps(raw)},alice_cookie)[0]==422
        r=req("/api/publish",{"csrf":ma["csrf"],"event":alice["listing"]},alice_cookie)
        assert r[0]==200 and js(r)["outcome"]=="Added"
        assert js(req("/api/publish",{"csrf":ma["csrf"],"event":alice["listing"]},alice_cookie))["outcome"]=="Duplicate"
        assert js(req("/api/me",cookie=alice_cookie))["listings"]==[alice["listing"]]
        assert js(req("/api/me",cookie=bob_cookie))["listings"]==[]
        assert req("/api/logout",{"csrf":mb["csrf"]},alice_cookie)[0]==403
        assert req("/api/logout",{"csrf":ma["csrf"]},alice_cookie)[0]==200
        assert req("/api/me",cookie=alice_cookie)[0]==401
        old,oldproof,oldchallenge=login(a,alice["author"])
        stop(server);server=start(root)
        assert req("/api/me",cookie=old)[0]==401
        assert req("/api/login",{"proof":oldproof},oldchallenge)[0]==403
        new,_,_=login(a,alice["author"])
        assert js(req("/api/me",cookie=new))["listings"]==[alice["listing"]]
        a.stdin.write(json.dumps({"fixture_lifecycle":True})+"\n");a.stdin.flush()
        lifecycle=json.loads(a.stdout.readline())
        edit=lifecycle["edit"]; deletion=lifecycle["deletion"]
        old_id=json.loads(alice["listing"])["id"];new_id=json.loads(edit)["id"]
        me=js(req("/api/me",cookie=new));csrf=me["csrf"]
        bob_new,_,_=login(b,bob["author"])
        bob_csrf=js(req("/api/me",cookie=bob_new))["csrf"]
        assert req("/api/edit",{"csrf":bob_csrf,"base":old_id,"event":edit},bob_new)[0]==403
        assert req("/api/publish",{"csrf":csrf,"event":edit},new)[0]==409
        assert req("/api/edit",{"csrf":csrf,"base":old_id,"event":edit},new)[0]==200
        assert js(req("/api/me",cookie=new))["listings"]==[edit]
        assert req("/api/edit",{"csrf":csrf,"base":old_id,"event":edit},new)[0]==409
        assert req("/api/delete",{"csrf":bob_csrf,"base":new_id,"event":deletion},bob_new)[0]==403
        assert req("/api/delete",{"csrf":"invalid","base":new_id,"event":deletion},new)[0]==403
        assert req("/api/delete",{"csrf":csrf,"base":new_id,"event":edit},new)[0]==409
        assert req("/api/delete",{"csrf":csrf,"base":new_id,"event":deletion},new)[0]==200
        assert js(req("/api/me",cookie=new))["listings"]==[]
        assert req("/api/publish",{"csrf":csrf,"event":edit},new)[0]==409
        stop(server);server=start(root)
        new,_,_=login(a,alice["author"])
        assert js(req("/api/me",cookie=new))["listings"]==[]
        assert req("/seller")[0]==404 and req("/replication/v1/catalog")[0]==404
        # Photo preparation is session-scoped, not a public upload or approval.
        def chunk(t,x):return struct.pack(">I",len(x))+t+x+struct.pack(">I",zlib.crc32(t+x)&0xffffffff)
        png=b"\x89PNG\r\n\x1a\n"+chunk(b"IHDR",struct.pack(">IIBBBBB",8,8,8,2,0,0,0))+chunk(b"IDAT",zlib.compress((b"\x00"+bytes([30,130,80])*8)*8))+chunk(b"IEND",b"")
        csrf=js(req("/api/me",cookie=new))["csrf"]
        upload={"csrf":csrf,"photo":base64.b64encode(png).decode()}
        assert req("/api/photo",upload)[0]==401
        assert req("/api/photo",dict(upload,csrf="invalid"),new)[0]==403
        assert req("/api/photo",dict(upload,photo="invalid"),new)[0]==422
        assert req("/api/photo/reset",{"csrf":"invalid"},new)[0]==403
        assert req("/api/photo/reset",{"csrf":csrf},new)[0]==200
        r=req("/api/photo",upload,new);assert r[0]==200,r[0]
        pair=js(r)["pair"];assert len(pair)==2 and all(len(x)==64 for x in pair)
        def make_png(color):
            return b"\x89PNG\r\n\x1a\n"+chunk(b"IHDR",struct.pack(">IIBBBBB",8,8,8,2,0,0,0))+chunk(b"IDAT",zlib.compress((b"\x00"+bytes(color)*8)*8))+chunk(b"IEND",b"")
        pairs=[pair]
        for i in range(7):
            r=req("/api/photo",dict(upload,photo=base64.b64encode(make_png([10+30*i,40,200])).decode()),new)
            assert r[0]==200
            pairs.append(js(r)["pair"])
        assert len({p[0] for p in pairs})==8
        assert req("/api/photo",dict(upload,photo=base64.b64encode(make_png([200,200,30])).decode()),new)[0]==429
        a.stdin.write(json.dumps({"fixture_photos":pairs})+"\n");a.stdin.flush()
        photo=json.loads(a.stdout.readline())
        e=json.loads(photo["event"]);edited=json.loads(photo["edit"])
        path="/api/media/"+e["id"]+"/"+pair[0]
        assert req(path,cookie=new)[0]==404
        bob_new,_,_=login(b,bob["author"])
        bc=js(req("/api/me",cookie=bob_new))["csrf"]
        b.stdin.write(json.dumps({"fixture_photos":[pair]})+"\n");b.stdin.flush()
        foreign=json.loads(b.stdout.readline())["event"]
        assert req("/api/publish",{"csrf":bc,"event":foreign},bob_new)[0]==403
        assert req("/api/publish",{"csrf":csrf,"event":photo["event"]},new)[0]==200
        assert req(path)[0]==401 and req(path,cookie=bob_new)[0]==404
        r=req(path,cookie=new);assert r[0]==200 and hashlib.sha256(r[2]).hexdigest()==pair[0]
        assert req("/api/photo/reset",{"csrf":csrf},new)[0]==200
        for p in pairs:
            for digest in p:
                r=req("/api/media/"+e["id"]+"/"+digest,cookie=new)
                assert r[0]==200 and hashlib.sha256(r[2]).hexdigest()==digest
                assert all(hashlib.sha256((root/d/digest).read_bytes()).hexdigest()==digest for d in ("media-a","media-b"))
        bundle=base/"target/debug/examples"/("federation_bundle"+suffix)
        def bundle_call(*args,ok=True):
            r=subprocess.run([str(bundle),*map(str,args)],capture_output=True,timeout=60)
            assert (r.returncode==0)==ok,(r.returncode,r.stdout[-500:],r.stderr[-500:])
            return r.stdout
        policy=root/"export-policy.json";auth=root/"peer-authors.json";peer=root/"peer"
        auth.write_text(json.dumps([alice["author"]]),encoding="utf-8")
        def export_policy(approved,deletions=(),authors=None):
            policy.write_text(json.dumps({"version":1,"authors":authors or [alice["author"]],"approved":approved,"deletions":list(deletions)}),encoding="utf-8")
        export_policy([e["id"]])
        bundle_call("--cabinet-export",root,policy,root/"locked.json",ok=False)
        stop(server);server=None
        export_policy([e["id"]],authors=[bob["author"]])
        bundle_call("--cabinet-export",root,policy,root/"wrong-author.json",ok=False)
        export_policy([e["id"]])
        initial=root/"initial-bundle.json"
        bundle_call("--cabinet-export",root,policy,initial)
        view=json.loads(initial.read_bytes())
        assert len(view["events"])==1 and json.loads(view["events"][0])["id"]==e["id"]
        assert set(view["blobs"])=={digest for p in pairs for digest in p}
        bundle_call("--init",peer,auth)
        bundle_call("--import",peer,initial)
        assert json.loads(bundle_call("--status",peer))["active"]==[e["id"]]
        server=start(root);new,_,_=login(a,alice["author"]);csrf=js(req("/api/me",cookie=new))["csrf"]
        assert req("/api/edit",{"csrf":csrf,"base":e["id"],"event":photo["edit"]},new)[0]==200
        assert req(path,cookie=new)[0]==404
        path="/api/media/"+edited["id"]+"/"+pair[1]
        assert req(path,cookie=new)[0]==200
        stop(server);server=start(root)
        new,_,_=login(a,alice["author"]);csrf=js(req("/api/me",cookie=new))["csrf"]
        for p in pairs:
            assert req("/api/media/"+edited["id"]+"/"+p[1],cookie=new)[0]==200
        assert req("/api/delete",{"csrf":csrf,"base":edited["id"],"event":photo["deletion"]},new)[0]==200
        assert req(path,cookie=new)[0]==404
        stop(server);server=None
        export_policy([edited["id"]])
        bundle_call("--cabinet-export",root,policy,root/"obsolete.json",ok=False)
        export_policy([], [json.loads(photo["deletion"])["id"]])
        delete_bundle=root/"delete-bundle.json"
        bundle_call("--cabinet-export",root,policy,delete_bundle)
        assert not json.loads(delete_bundle.read_bytes())["blobs"]
        bundle_call("--import",peer,delete_bundle)
        assert json.loads(bundle_call("--status",peer))["active"]==[]
        bundle_call("--import",peer,initial)
        assert json.loads(bundle_call("--status",peer))["active"]==[]
        for p in (a,b):p.stdin.close();assert p.wait(timeout=10)==0
    finally:stop(a);stop(b);stop(server)
print("R3H2 web identity smoke passed: browser-bound proof, origin, replay, account isolation, CSRF, signed publication, revision conflicts, signed deletion, stale replay, logout, restart, staged photos, owner-only media, preserved gallery and signed deletion.")
