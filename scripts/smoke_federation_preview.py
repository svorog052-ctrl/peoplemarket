"""R3G: local moderation gate on signed federated listing revisions."""
import hashlib,http.client,json,socket,subprocess,sys,tempfile,time
from pathlib import Path
base=Path(__file__).resolve().parents[1]
exe=base/"target/debug/examples"/("federation_bundle.exe" if sys.platform=="win32" else "federation_bundle")
def call(*args):
    return subprocess.check_output([str(exe),*map(str,args)],timeout=60)
def read(p):return json.loads(p.read_bytes())
def write(p,v):p.write_text(json.dumps(v),encoding="utf-8")
def port():
    with socket.socket() as s:s.bind(("127.0.0.1",0));return s.getsockname()[1]
p=port()
def request(path,method="GET",headers=None):
    c=http.client.HTTPConnection("127.0.0.1",p,timeout=5)
    try:
        c.request(method,path,headers=headers or {})
        r=c.getresponse();return r.status,r.read()
    finally:c.close()
with tempfile.TemporaryDirectory() as tmp:
    root=Path(tmp);node=root/"node";node.mkdir()
    af,ad,bf,bd=[root/x for x in ("a.json","ad.json","b.json","bd.json")]
    ak=call("--fixture",af,ad,"DOM synthetic").decode().strip()
    bk=call("--fixture",bf,bd,"Samsung synthetic").decode().strip()
    write(node/"federation-authors.json",[ak,bk])
    call("--import",node,af);call("--import",node,bf)
    a=json.loads(read(af)["events"][0]);b=json.loads(read(bf)["events"][0])
    ahash=next(iter(read(af)["blobs"]));bhash=next(iter(read(bf)["blobs"]))
    apath="/media/"+a["id"]+"/"+ahash;bpath="/media/"+b["id"]+"/"+bhash
    approvals=root/"approvals.json"
    def approve(ids):write(approvals,{"version":1,"approved":ids})
    approve([a["id"]])
    proc=subprocess.Popen([str(exe),"--preview",str(node),str(approvals),str(p)],stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
    try:
        for _ in range(50):
            try:
                if request("/")[0]==200:break
            except (OSError,http.client.HTTPException):pass
            if proc.poll() is not None:raise RuntimeError("preview exited")
            time.sleep(.2)
        else:raise RuntimeError("preview not ready")
        code,body=request("/")
        assert code==200 and a["id"].encode() in body and b["id"].encode() not in body
        assert request("/listing/"+b["id"])[0]==404 and request(bpath)[0]==404
        assert request("/listing/"+a["id"])[0]==200
        code,blob=request(apath);assert code==200 and hashlib.sha256(blob).hexdigest()==ahash
        assert request("/?q=Samsung")[0]==200 and b["id"].encode() not in request("/?q=Samsung")[1]
        assert request("/replication/v1/catalog")[0]==404
        assert request("/seller")[0]==404 and request("/","POST")[0]==405
        assert request("/",headers={"Host":"invalid.example"})[0]==400
        approve([a["id"],b["id"]])
        assert all(x.encode() in request("/")[1] for x in (a["id"],b["id"]))
        assert request(bpath)[0]==200
        call("--import",node,ad)
        assert request("/listing/"+a["id"])[0]==404 and request(apath)[0]==404
        assert request("/listing/"+b["id"])[0]==200
        call("--import",node,af)
        assert request("/listing/"+a["id"])[0]==404
        approve([b["id"],b["id"]]);assert request("/")[0]==503
        approve([b["id"]])
        assert request("/")[0]==200
        approve([]);assert request(bpath)[0]==404 and b["id"].encode() not in request("/")[1]
        approve([b["id"]])
        (node/"b"/bhash).unlink()
        assert request("/")[0]==503 and request(bpath)[0]==503
        call("--import",node,bf);assert request(bpath)[0]==200
    finally:
        proc.terminate();proc.wait(timeout=10)
print("R3G preview smoke passed: exact approval, search/detail/media denial, signed deletion, replay rejection, malformed policy and lost-media fail-closed.")
