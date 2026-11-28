"""Isolated source and replica, no real accounts or public endpoints."""
import base64
import hashlib
import http.client
import json
import re
import shutil
import socket
import struct
import subprocess
import sys
import tempfile
import time
import urllib.parse
import zlib
from pathlib import Path

base=Path(__file__).resolve().parents[1]
suffix=".exe" if sys.platform=="win32" else ""
seller=base/"target/debug/examples"/("seller_catalog"+suffix)
replica=base/"target/debug/examples"/("replica_catalog"+suffix)
sync_script=base/"scripts/sync_replica.py"

def port():
    with socket.socket() as s:
        s.bind(("127.0.0.1",0));return s.getsockname()[1]
source_port=port();replica_port=port()
while replica_port==source_port:replica_port=port()
origin=f"http://127.0.0.1:{source_port}"

def request(p,path,data=None,cookie=None):
    c=http.client.HTTPConnection("127.0.0.1",p,timeout=5)
    h={}
    if cookie:h["Cookie"]=cookie
    body=None
    if data is not None:
        body=urllib.parse.urlencode(data)
        h.update({"Origin":origin,"Sec-Fetch-Site":"same-origin","Content-Type":"application/x-www-form-urlencoded"})
    try:
        c.request("POST" if data is not None else "GET",path,body,h)
        r=c.getresponse();return r.status,dict(r.getheaders()),r.read()
    finally:c.close()

def start(args,cwd,p):
    child=subprocess.Popen([str(a) for a in args],cwd=cwd,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
    try:
        for _ in range(60):
            try:
                if request(p,"/")[0]==200:return child
            except (OSError,http.client.HTTPException):pass
            if child.poll() is not None:raise RuntimeError("child exited")
            time.sleep(.2)
        raise RuntimeError("child not ready")
    except BaseException:
        child.terminate();child.wait(timeout=10);raise

def stop(child):
    if child is not None and child.poll() is None:child.terminate();child.wait(timeout=10)

def sync(root,ok=True):
    r=subprocess.run([sys.executable,str(sync_script),origin,str(root),str(replica),"--local-test","--replica-port",str(replica_port)],capture_output=True,timeout=120)
    assert (r.returncode==0)==ok,(r.returncode,r.stdout[-1000:],r.stderr[-1000:])
    return r.stdout

def png():
    def chunk(t,data):return struct.pack(">I",len(data))+t+data+struct.pack(">I",zlib.crc32(t+data)&0xffffffff)
    return b"\x89PNG\r\n\x1a\n"+chunk(b"IHDR",struct.pack(">IIBBBBB",8,8,8,2,0,0,0))+chunk(b"IDAT",zlib.compress((b"\x00"+bytes([20,100,130])*8)*8))+chunk(b"IEND",b"")

def csrf(cookie):
    return re.search(rb'name="csrf" value="([0-9a-f]{64})"',request(source_port,"/seller",cookie=cookie)[2]).group(1).decode()

with tempfile.TemporaryDirectory() as tmp:
    root=Path(tmp);source_root=root/"source";source_root.mkdir();cache=root/"replica"
    a=start([seller,source_port,"--persistent"],source_root,source_port)
    b=None
    try:
        status,h,body=request(source_port,"/seller/new",{})
        assert status==200
        secret=re.search(rb'<code class="recovery-key">([0-9a-f]{64})</code>',body).group(1)
        cookie=h["Set-Cookie"].split(";")[0]
        data={"csrf":csrf(cookie),"title":"Replica synthetic bicycle","city":"Test city","price":"1200","currency":"RUB","category":"sport","description":"Synthetic only","photo":base64.b64encode(png()).decode()}
        assert request(source_port,"/seller/create",data,cookie)[0]==303
        item=re.search(rb'/seller/edit/([0-9a-f]{64})',request(source_port,"/seller",cookie=cookie)[2]).group(1).decode()
        detail=request(source_port,"/listing/"+item)[2]
        photo_url=re.search(rb'src="(/media/[0-9a-f]{64}/[0-9a-f]{64})"',detail).group(1).decode()
        photo=request(source_port,photo_url)[2]
        snapshot=request(source_port,"/replication/v1/catalog")[2]
        assert secret not in snapshot and b"csrf" not in snapshot and b"recovery" not in snapshot
        v=json.loads(snapshot)
        assert len(v["listings"])==1 and json.loads(v["listings"][0]["event"])["id"]==item
        assert sync(cache).find(b"REPLICA_ACTIVATED")>=0
        pointer=(cache/"current").read_text()
        assert sync(cache).find(b"REPLICA_UNCHANGED")>=0
        assert (cache/"current").read_text()==pointer
        b=start([replica,"--serve",cache,replica_port],root,replica_port)
        assert b"Replica synthetic bicycle" in request(replica_port,"/?q=bicycle")[2]
        assert request(replica_port,photo_url)[2]==photo
        health=json.loads(request(replica_port,"/healthz")[2])
        assert health["fresh"] and health["generation"]==pointer.strip()
        assert request(replica_port,"/seller")[0]==404
        assert request(replica_port,"/replication/v1/catalog")[0]==404
        assert request(replica_port,"/seller/new",{})[0]==405
        gen=cache/"generations"/pointer.strip()
        bad=root/"bad";shutil.copytree(gen,bad)
        blob=next((bad/"a").iterdir());blob.write_bytes(b"bad")
        assert subprocess.run([str(replica),"--check",str(bad)],capture_output=True).returncode!=0
        shutil.rmtree(bad);shutil.copytree(gen,bad)
        bad_view=json.loads((bad/"snapshot.json").read_bytes())
        event=json.loads(bad_view["listings"][0]["event"]);event["content"]="tampered"
        bad_view["listings"][0]["event"]=json.dumps(event)
        (bad/"snapshot.json").write_text(json.dumps(bad_view),encoding="utf-8")
        assert subprocess.run([str(replica),"--check",str(bad)],capture_output=True).returncode!=0
        # A corrupt local copy is repaired by rebuilding from the same signed view.
        first_blob=next((gen/"a").iterdir())
        first_blob.write_bytes(b"damaged replica copy")
        assert sync(cache).find(b"REPLICA_ACTIVATED")>=0
        assert request(replica_port,photo_url)[2]==photo
        pointer=(cache/"current").read_text()
        assert json.loads(request(replica_port,"/healthz")[2])["fresh"]
        # Third logical node: separate cache and separate listener, not a third machine.
        third_cache=root/"third"
        third_port=port()
        while third_port in (source_port,replica_port):third_port=port()
        assert sync(third_cache).find(b"REPLICA_ACTIVATED")>=0
        third=start([replica,"--serve",third_cache,third_port],root,third_port)
        try:
            assert request(third_port,photo_url)[2]==photo
            stop(a);a=None
            assert request(third_port,"/listing/"+item)[0]==200
            assert request(third_port,photo_url)[2]==photo
        finally:stop(third)
        assert request(replica_port,photo_url)[2]==photo
        sync(cache,ok=False)
        assert (cache/"current").read_text()==pointer
        assert not json.loads(request(replica_port,"/healthz")[2])["fresh"]
        assert request(replica_port,"/listing/"+item)[0]==200
        a=start([seller,source_port,"--persistent"],source_root,source_port)
        status,h,_=request(source_port,"/seller/login",{"recovery":secret.decode()})
        assert status==303
        cookie=h["Set-Cookie"].split(";")[0]
        data.update({"csrf":csrf(cookie),"price":"1800"});data.pop("photo")
        assert request(source_port,"/seller/edit/"+item,data,cookie)[0]==303
        new=re.search(rb'/seller/edit/([0-9a-f]{64})',request(source_port,"/seller",cookie=cookie)[2]).group(1).decode()
        assert sync(cache).find(b"REPLICA_ACTIVATED")>=0
        assert request(replica_port,"/listing/"+item)[0]==404
        assert b"1800 RUB" in request(replica_port,"/listing/"+new)[2]
        assert request(replica_port,photo_url.replace(item,new))[2]==photo
        for price in ("1801","1802","1803","1804","1805"):
            data["price"]=price
            assert request(source_port,"/seller/edit/"+new,data,cookie)[0]==303
            new=re.search(rb'/seller/edit/([0-9a-f]{64})',request(source_port,"/seller",cookie=cookie)[2]).group(1).decode()
            sync(cache)
            assert price.encode()+b" RUB" in request(replica_port,"/listing/"+new)[2]
            assert json.loads(request(replica_port,"/healthz")[2])["fresh"]
            assert len(list((cache/"generations").iterdir()))<=3
        assert request(source_port,"/seller/delete/"+new,{"csrf":csrf(cookie)},cookie)[0]==303
        sync(cache)
        assert request(replica_port,"/listing/"+new)[0]==404
        assert request(replica_port,photo_url.replace(item,new))[0]==404
        stop(b);b=None
        b=start([replica,"--serve",cache,replica_port],root,replica_port)
        assert request(replica_port,"/listing/"+new)[0]==404
    finally:
        stop(b);stop(a)
print("Replica smoke passed: signed catalog, SHA-256 photos, tamper rejection, source outage, retained view, revision/delete convergence, replica restart, health freshness and managed generation retention.")
