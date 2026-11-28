"""Independent writers, partition and signed tombstone convergence on three local nodes."""
import http.client
import json
import socket
import subprocess
import sys
import tempfile
import time
from pathlib import Path
from federation_exchange import call,exchange,snapshot

base=Path(__file__).resolve().parents[1]
exe=base/"target/debug/examples"/("federation_node.exe" if sys.platform=="win32" else "federation_node")
fixtures=json.loads(subprocess.check_output([str(exe),"--fixtures"]))
def port():
    with socket.socket() as s:s.bind(("127.0.0.1",0));return s.getsockname()[1]
ports=set()
while len(ports)<3:ports.add(port())
a,b,c=sorted(ports)

def start(root,p):
    child=subprocess.Popen([str(exe),"--serve",str(root),str(p)],stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
    try:
        for _ in range(50):
            try:
                if call(p,"/events")["version"]==1:return child
            except (OSError,ValueError,http.client.HTTPException):pass
            if child.poll() is not None:raise RuntimeError("node exited")
            time.sleep(.2)
        raise RuntimeError("node not ready")
    except BaseException:
        child.terminate();child.wait(timeout=10);raise

def stop(child):
    if child is not None and child.poll() is None:child.terminate();child.wait(timeout=10)

def post(p,key,outcome=None):
    r=call(p,"/events",fixtures[key])["outcome"]
    if outcome is not None:assert r==outcome,(key,r,outcome)
    return r
def ids(p,path="/active"):
    return {json.loads(e)["id"] for e in call(p,path)["events"]}
def eid(k):return json.loads(fixtures[k])["id"]
def reject(p,key,status=422,extra=None):
    conn=http.client.HTTPConnection("127.0.0.1",p,timeout=5)
    try:
        headers={"Content-Type":"application/json",**(extra or {})}
        conn.request("POST","/events",fixtures[key].encode(),headers)
        r=conn.getresponse();assert r.status==status,(key,r.status);r.read()
    finally:conn.close()

with tempfile.TemporaryDirectory() as tmp:
    roots=[Path(tmp)/str(i) for i in range(3)]
    for root in roots:
        root.mkdir()
        (root/"federation-authors.json").write_text(json.dumps(fixtures["authors"]),encoding="utf-8")
    pa=pb=pc=None
    try:
        pa=start(roots[0],a);pb=start(roots[1],b);pc=start(roots[2],c)
        post(a,"a0","added");post(b,"b0","added")
        assert ids(a)=={eid("a0")} and ids(b)=={eid("b0")} and not ids(c)
        exchange(a,b);exchange(b,c)
        assert ids(a)==ids(b)==ids(c)=={eid("a0"),eid("b0")}
        for key in ("forged","exact","unknown","invalid"):reject(a,key)
        reject(a,"a1",403,{"Origin":"https://invalid.example"})
        assert ids(a)=={eid("a0"),eid("b0")}
        # Divergent equal-timestamp revisions by the same synthetic author.
        stop(pc);pc=None
        post(a,"a1","replaced");post(b,"a2","replaced")
        assert ids(a)!=ids(b)
        exchange(a,b)
        winner=min(eid("a1"),eid("a2"))
        assert ids(a)==ids(b)=={winner,eid("b0")}
        post(a,"delete","deletion")
        assert ids(a)=={eid("b0")}
        # C restarts with obsolete state. A tombstone, not absence, removes it.
        pc=start(roots[2],c)
        assert eid("a0") in ids(c)
        exchange(a,c);exchange(b,c);exchange(a,b)
        assert ids(a)==ids(b)==ids(c)=={eid("b0")}
        assert eid("delete") in ids(c,"/events")
        for p in (a,b,c):
            for key in ("a0","a1","a2"):post(p,key,"deleted")
        assert not any(v in exchange(a,b) for v in ("added","replaced","deletion"))
        # Explicitly signed newer revision is allowed, but old deletion cannot undo it.
        post(b,"renewed","replaced")
        exchange(b,c);exchange(c,a)
        assert ids(a)==ids(b)==ids(c)=={eid("renewed"),eid("b0")}
        stop(pa);pa=None
        try:exchange(a,c)
        except (OSError,ValueError,http.client.HTTPException):pass
        else:raise AssertionError("offline peer accepted")
        assert ids(c)=={eid("renewed"),eid("b0")}
        pa=start(roots[0],a)
        assert ids(a)==ids(b)==ids(c)
        assert set(snapshot(a))==set(snapshot(b))==set(snapshot(c))
    finally:stop(pa);stop(pb);stop(pc)
print("Federation smoke passed: 3 writable nodes, divergent revisions, deterministic tie, signed address deletion, replay rejection, offline recovery, independent new publication.")
