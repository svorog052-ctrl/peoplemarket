"""R3E delta protocol: explicit inventories, signed deletion and missing photo repair."""
import base64,json,subprocess,tempfile,sys
from pathlib import Path
base=Path(__file__).resolve().parents[1]
exe=base/"target/debug/examples"/("federation_bundle.exe" if sys.platform=="win32" else "federation_bundle")
def call(*args,ok=True):
    r=subprocess.run([str(exe),*map(str,args)],capture_output=True,timeout=60)
    assert (r.returncode==0)==ok,(r.returncode,r.stdout[-500:],r.stderr[-500:])
    return r.stdout
def read(p):return json.loads(p.read_bytes())
def write(p,v):p.write_text(json.dumps(v),encoding="utf-8")
def inv(node,path):
    call("--inventory",node,path);return read(path)
def delta(node,peer,path):
    call("--delta",node,peer,path);return read(path)
with tempfile.TemporaryDirectory() as tmp:
    root=Path(tmp);a=root/"a-node";b=root/"b-node";a.mkdir();b.mkdir()
    af,ad,bf,bd=[root/p for p in ("a.json","ad.json","b.json","bd.json")]
    # The two fixture labels differ but generate the same image bytes.
    ak=call("--fixture",af,ad,"DOM synthetic").decode().strip()
    bk=call("--fixture",bf,bd,"Local synthetic").decode().strip()
    for node in (a,b):write(node/"federation-authors.json",[ak,bk])
    call("--import",a,af);call("--import",b,bf)
    ai,bi=root/"ai.json",root/"bi.json"
    ia,ib=inv(a,ai),inv(b,bi)
    assert ia["events"]!=ib["events"] and ia["blobs"]==ib["blobs"]
    da,db=root/"da.json",root/"db.json"
    va,vb=delta(a,bi,da),delta(b,ai,db)
    assert va["version"]==2 and len(va["events"])==1 and not va["blobs"]
    assert vb["version"]==2 and len(vb["events"])==1 and not vb["blobs"]
    # If the receiver loses a claimed blob between inventory and import, fail closed.
    target=b/"b"/ib["blobs"][0];target.unlink()
    call("--import",b,da,ok=False)
    repair_inv=root/"repair-inv.json";inv(b,repair_inv)
    repair=root/"repair.json";v=delta(a,repair_inv,repair)
    assert len(v["events"])==1 and len(v["blobs"])==1
    call("--import",b,repair);call("--import",a,db)
    ia=inv(a,root/"ai2.json");ib=inv(b,root/"bi2.json")
    assert ia==ib and len(ia["all_events"])==2 and len(ia["blobs"])==2
    empty=root/"empty.json";v=delta(a,root/"bi2.json",empty)
    assert not v["events"] and not v["blobs"]
    full=root/"full.json";call("--export",a,full)
    print("unchanged delta bytes=%d full bytes=%d"%(empty.stat().st_size,full.stat().st_size))
    # Missing blob of a known event causes that event to be offered again.
    target.unlink()
    inv(b,root/"bi3.json");v=delta(a,root/"bi3.json",root/"repair2.json")
    assert len(v["events"])==2 and len(v["blobs"])==1
    call("--import",b,root/"repair2.json")
    # Deletion is a signed event, never inferred from missing inventory entries.
    call("--import",a,ad)
    v=delta(a,root/"bi2.json",root/"delete.json")
    assert len(v["events"])==1 and not v["blobs"] and json.loads(v["events"][0])["kind"]==5
    call("--import",b,root/"delete.json")
    assert inv(a,root/"ai4.json")==inv(b,root/"bi4.json")
    assert len(json.loads(call("--status",b))["active"])==1
    call("--import",b,af)
    assert len(json.loads(call("--status",b))["active"])==1
    # Bootstrap a third isolated node from an explicit approved public-key policy.
    third=root/"third"
    call("--init",third,a/"federation-authors.json")
    call("--init",third,a/"federation-authors.json",ok=False)
    ci=root/"ci.json";assert not inv(third,ci)["all_events"]
    bootstrap=root/"bootstrap.json";v=delta(a,ci,bootstrap)
    assert len(v["events"])==2 and len(v["blobs"])==2
    call("--import",third,bootstrap)
    assert inv(third,root/"ci2.json")==read(root/"ai4.json")
    bad_policy=root/"bad-policy.json";write(bad_policy,[ak,ak])
    call("--init",root/"bad-node",bad_policy,ok=False)
    assert not (root/"bad-node").exists()
    # Reject incorrect author policy, unordered duplicates, and invented available events.
    bad=root/"bad.json";v=read(root/"ai4.json");v["authors"]=[ak];write(bad,v)
    call("--delta",a,bad,root/"bad-out.json",ok=False)
    v=read(root/"ai4.json");v["all_events"]+=v["all_events"][:1];write(bad,v)
    call("--delta",a,bad,root/"bad-out.json",ok=False)
    v=read(root/"ai4.json");v["events"]=["0"*64];write(bad,v)
    call("--delta",a,bad,root/"bad-out.json",ok=False)
print("R3E delta smoke passed: shared media omission, stale inventory rejection, missing media repair, empty delta, signed deletion, policy mismatch.")
