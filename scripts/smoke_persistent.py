"""Persistent lab restart and recovery test. Never prints recovery keys."""
import base64
import http.client
import re
import socket
import sqlite3
from contextlib import closing
import struct
import subprocess
import sys
import tempfile
import time
import zlib
from pathlib import Path
from urllib.parse import urlencode

exe = Path(sys.argv[1] if len(sys.argv)>1 else ("target/debug/examples/seller_catalog.exe" if sys.platform=="win32" else "target/debug/examples/seller_catalog")).resolve()
with socket.socket() as sock:
    sock.bind(("127.0.0.1",0))
    port=sock.getsockname()[1]
origin=f"http://127.0.0.1:{port}"

def request(path, data=None, cookie=None):
    c=http.client.HTTPConnection("127.0.0.1",port,timeout=5)
    h={}
    if cookie: h["Cookie"]=cookie
    body=None
    if data is not None:
        body=urlencode(data)
        h.update({"Origin":origin,"Sec-Fetch-Site":"same-origin","Content-Type":"application/x-www-form-urlencoded"})
    try:
        c.request("POST" if data is not None else "GET",path,body,h)
        r=c.getresponse()
        return r.status,dict(r.getheaders()),r.read()
    finally: c.close()

def account():
    status,headers,body=request("/seller/new",{})
    assert status==200, "account creation failed"
    recovery=re.search(rb'<code class="recovery-key">([0-9a-f]{64})</code>',body)
    assert recovery is not None,"recovery not shown"
    assert headers["Cache-Control"]=="no-store"
    return headers["Set-Cookie"].split(";")[0],recovery.group(1).decode()

def csrf_for(cookie):
    status,_,body=request("/seller",cookie=cookie)
    assert status==200
    return re.search(rb'name="csrf" value="([0-9a-f]{64})"',body).group(1).decode()

def login(key):
    status,h,_=request("/seller/login",{"recovery":key})
    assert status==303,"recovery failed"
    return h["Set-Cookie"].split(";")[0]

def png():
    def chunk(t,data):
        return struct.pack(">I",len(data))+t+data+struct.pack(">I",zlib.crc32(t+data)&0xffffffff)
    return b"\x89PNG\r\n\x1a\n"+chunk(b"IHDR",struct.pack(">IIBBBBB",8,8,8,2,0,0,0))+chunk(b"IDAT",zlib.compress((b"\x00"+bytes([20,100,130])*8)*8))+chunk(b"IEND",b"")

def start(root):
    p=subprocess.Popen([str(exe),str(port),"--persistent"],cwd=root,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
    try:
        for _ in range(50):
            try:
                if request("/")[0]==200:return p
            except (OSError,http.client.HTTPException):pass
            if p.poll() is not None:raise RuntimeError("server exited")
            time.sleep(.2)
        raise RuntimeError("server not ready")
    except BaseException:
        p.terminate();p.wait(timeout=10);raise

def stop(p):
    p.terminate()
    p.wait(timeout=10)

with tempfile.TemporaryDirectory() as root:
    p=start(root)
    try:
        cookie,key=account()
        csrf=csrf_for(cookie)
        data={"csrf":csrf,"title":"Persistent bicycle","city":"Test city","price":"1200","currency":"RUB","description":"Synthetic only","photo":base64.b64encode(png()).decode()}
        assert request("/seller/create",data,cookie)[0]==303
        _,_,body=request("/seller",cookie=cookie)
        id=re.search(rb'/seller/edit/([0-9a-f]{64})',body).group(1).decode()
        _,_,detail=request("/listing/"+id)
        photo_url=re.search(rb'src="(/media/[0-9a-f]{64}/[0-9a-f]{64})"',detail).group(1).decode()
        status,_,photo=request(photo_url)
        assert status==200 and photo[:2]==b"\xff\xd8"
    finally:stop(p)
    dbroot=Path(root)/"target/persistent-lab"
    with closing(sqlite3.connect(dbroot/"meta.db")) as db:
        assert db.execute("SELECT count(*) FROM accounts").fetchone()[0]==1
        assert db.execute("SELECT count(*) FROM approvals").fetchone()[0]==1
        assert db.execute("PRAGMA integrity_check").fetchone()[0]=="ok"
    for path in dbroot.rglob("*"):
        if path.is_file(): assert key.encode() not in path.read_bytes(),"secret persisted"
    p=start(root)
    try:
        assert request("/listing/"+id)[0]==200
        assert request(photo_url)[2]==photo
        assert request("/seller/edit/"+id,cookie=cookie)[0]==403
        assert request("/seller/login",{"recovery":"0"*64})[0]==403
        other,otherkey=account()
        assert request("/seller/edit/"+id,cookie=other)[0]==404
        recovered=login(key)
        assert request("/seller/edit/"+id,cookie=recovered)[0]==200
        csrf=csrf_for(recovered)
        assert request("/seller/delete/"+id,{"csrf":csrf},recovered)[0]==303
        assert request("/listing/"+id)[0]==404
        assert request(photo_url)[0]==404
    finally:stop(p)
    p=start(root)
    try:
        assert request("/listing/"+id)[0]==404
        assert request(photo_url)[0]==404
        recovered=login(key)
        assert b'/seller/delete/' not in request("/seller",cookie=recovered)[2]
    finally:stop(p)
print("Persistent lab smoke passed: 3 starts, account recovery, owner isolation, durable photo and deletion, no persisted secret.")
