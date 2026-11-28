"""R3D isolated bundle integration, no production data or keys."""
import json,subprocess,tempfile,sys,time,base64,hashlib
from pathlib import Path
base=Path(__file__).resolve().parents[1]
exe=base/"target/debug/examples"/("federation_bundle.exe" if sys.platform=="win32" else "federation_bundle")
def call(*args,ok=True):
    r=subprocess.run([str(exe),*map(str,args)],capture_output=True,timeout=60)
    assert (r.returncode==0)==ok,(r.returncode,r.stdout[-500:],r.stderr[-500:])
    return r.stdout
def status(root):return json.loads(call("--status",root))
def read(p):return json.loads(p.read_bytes())
def write(p,v):p.write_text(json.dumps(v),encoding="utf-8")
with tempfile.TemporaryDirectory() as tmp:
    root=Path(tmp);a=root/"a-node";b=root/"b-node";a.mkdir();b.mkdir()
    af=root/"a.json";ad=root/"a-delete.json";bf=root/"b.json";bd=root/"b-delete.json"
    ak=call("--fixture",af,ad,"DOM synthetic").decode().strip()
    bk=call("--fixture",bf,bd,"Samsung synthetic").decode().strip()
    for node in (a,b):write(node/"federation-authors.json",[ak,bk])
    call("--import",a,af);call("--import",b,bf)
    assert len(status(a)["active"])==len(status(b)["active"])==1
    assert status(a)["active"]!=status(b)["active"]
    original=status(b)
    value=read(af);hash=next(iter(value["blobs"]))
    bad=root/"bad.json"
    v=read(af);v["blobs"][hash]=base64.b64encode(b"tampered").decode();write(bad,v)
    call("--import",b,bad,ok=False)
    v=read(af);v["blobs"].pop(hash);write(bad,v)
    call("--import",b,bad,ok=False)
    v=read(af);raw=json.loads(v["events"][0]);raw["content"]="tampered";v["events"][0]=json.dumps(raw);write(bad,v)
    call("--import",b,bad,ok=False)
    assert status(b)==original
    call("--import",a,bf);call("--import",b,af)
    assert status(a)==status(b) and len(status(a)["active"])==2 and status(a)["blobs"]==4
    for node in (a,b):
        for d in ("a","b"):
            for p in (node/d).iterdir():assert hashlib.sha256(p.read_bytes()).hexdigest()==p.name
    call("--import",a,ad);call("--import",b,ad)
    call("--import",b,af)
    assert status(a)==status(b) and len(status(a)["active"])==1 and status(a)["blobs"]==2
    export=root/"export.json";call("--export",a,export)
    assert len(read(export)["events"])==2 and len(read(export)["blobs"])==2
    call("--import",b,export)
    assert status(a)==status(b)
    # A missing copy is restored by a verified bundle; corrupt files fail closed.
    target=b/"b"/next(iter(read(bf)["blobs"]))
    target.unlink()
    call("--status",b,ok=False)
    call("--import",b,bf)
    assert status(b)==status(a)
    target.write_bytes(b"corrupt")
    call("--import",b,bf,ok=False)
    call("--status",b,ok=False)
print("R3D smoke passed: 2 independent writers, four signed JPEG blobs, corrupt/missing bundle rejection, tombstone replay, restart, missing replica repair.")
