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

def png(color=(20,100,130)):
    def chunk(t,data):
        return struct.pack(">I",len(data))+t+data+struct.pack(">I",zlib.crc32(t+data)&0xffffffff)
    return b"\x89PNG\r\n\x1a\n"+chunk(b"IHDR",struct.pack(">IIBBBBB",8,8,8,2,0,0,0))+chunk(b"IDAT",zlib.compress((b"\x00"+bytes(color)*8)*8))+chunk(b"IEND",b"")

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
        data={"csrf":csrf,"title":"Persistent bicycle","city":"Test city","price":"1200","currency":"RUB","category":"sport","description":"Synthetic only","photo":",".join(base64.b64encode(png((i*25,100,130))).decode() for i in range(8))}
        assert request("/seller/create",{**data,"photo":data["photo"]+","+base64.b64encode(png()).decode()},cookie)[0]==400
        assert request("/seller/create",{**data,"photo":",".join([base64.b64encode(png()).decode()]*2)},cookie)[0]==400
        assert request("/seller/create",data,cookie)[0]==303
        _,_,body=request("/seller",cookie=cookie)
        id=re.search(rb'/seller/edit/([0-9a-f]{64})',body).group(1).decode()
        _,_,detail=request("/listing/"+id)
        assert len(re.findall(rb'src="/media/[0-9a-f]{64}/[0-9a-f]{64}"',detail))==8
        photo_url=re.search(rb'src="(/media/[0-9a-f]{64}/[0-9a-f]{64})"',detail).group(1).decode()
        status,_,photo=request(photo_url)
        assert status==200 and photo[:2]==b"\xff\xd8"
        assert b'/seller/favorite/' in detail
        assert b'Persistent bicycle' in request("/?q=bicycle&city=Test&cat=sport&currency=RUB&min=1000&max=1300&sort=price-asc")[2]
        assert b'Persistent bicycle' not in request("/?cat=home")[2]
        assert request("/?min=1300&max=1000&currency=RUB")[0]==400
        assert request("/?q=bicycle&q=other")[0]==400
        assert request("/seller/favorite/"+id,{"csrf":"invalid"},cookie)[0]==403
        assert request("/seller/favorite/"+id,{"csrf":csrf},cookie)[0]==303
        assert request("/seller/favorite/"+id,{"csrf":csrf},cookie)[0]==303
        favorites=request("/seller/favorites",cookie=cookie)[2]
        assert favorites.count(b'/seller/unfavorite/')==1
        favorite_id=re.search(rb'/seller/unfavorite/([0-9]+)',favorites).group(1).decode()
    finally:stop(p)
    dbroot=Path(root)/"target/persistent-lab"
    with closing(sqlite3.connect(dbroot/"meta.db")) as db:
        assert db.execute("SELECT count(*) FROM accounts").fetchone()[0]==1
        assert db.execute("SELECT count(*) FROM approvals").fetchone()[0]==8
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
        assert b'Persistent bicycle' not in request("/seller/favorites",cookie=other)[2]
        assert request("/seller/unfavorite/"+favorite_id,{"csrf":csrf_for(other)},other)[0]==409
        message="Synthetic encrypted chat marker <script>test</script>"
        assert request("/seller/contact/"+id,{"csrf":"invalid","message":message},other)[0]==403
        assert request("/seller/contact/"+id,{"csrf":csrf_for(other),"message":message},other)[0]==303
        buyer_inbox=request("/seller/messages",cookie=other)[2]
        chat_id=re.search(rb'/seller/chat/([0-9]+)',buyer_inbox).group(1).decode()
        assert b'Synthetic encrypted chat marker &lt;script&gt;' in request("/seller/chat/"+chat_id,cookie=other)[2]
        stranger,strangerkey=account()
        assert request("/seller/chat/"+chat_id,cookie=stranger)[0]==404
        assert request("/seller/chat/"+chat_id,{"csrf":csrf_for(stranger),"message":"Unauthorized"},stranger)[0]==404
        assert request("/seller/read/"+chat_id,{"csrf":csrf_for(stranger)},stranger)[0]==404
        recovered=login(key)
        assert request("/seller/edit/"+id,cookie=recovered)[0]==200
        assert b'/seller/chat/'+chat_id.encode() in request("/seller/messages",cookie=recovered)[2]
        assert b'Synthetic encrypted chat marker &lt;script&gt;' in request("/seller/chat/"+chat_id,cookie=recovered)[2]
        assert b'Synthetic encrypted chat marker' not in request("/")[2]
        assert request("/seller/read/"+chat_id,{"csrf":csrf_for(recovered)},recovered)[0]==303
        assert request("/seller/chat/"+chat_id,{"csrf":csrf_for(recovered),"message":"Synthetic reply marker"},recovered)[0]==303
        assert request("/seller/confirm/"+chat_id,{"csrf":csrf_for(stranger),"revision":id},stranger)[0]==404
        assert request("/seller/confirm/"+chat_id,{"csrf":"invalid","revision":id},other)[0]==403
        assert request("/seller/confirm/"+chat_id,{"csrf":csrf_for(other),"revision":id},other)[0]==303
        assert b'data-trade="pending"' in request("/seller/chat/"+chat_id,cookie=recovered)[2]
        csrf=csrf_for(recovered)
        assert b'Persistent bicycle' in request("/seller/favorites",cookie=recovered)[2]
        data.update({"csrf":csrf,"price":"1250"})
        data.pop("photo")
        assert request("/seller/edit/"+id,data,recovered)[0]==303
        new_id=re.search(rb'/seller/edit/([0-9a-f]{64})',request("/seller",cookie=recovered)[2]).group(1).decode()
        assert new_id!=id
        favorites=request("/seller/favorites",cookie=recovered)[2]
        assert new_id.encode() in favorites and b'1250 RUB' in favorites
        assert request("/seller/report/"+new_id,{"csrf":csrf,"reason":"fraud"},recovered)[0]==409
        assert request("/seller/report/"+new_id,{"csrf":"invalid","reason":"fraud"},other)[0]==403
        assert request("/seller/report/"+new_id,{"csrf":csrf_for(other),"reason":"invalid"},other)[0]==409
        assert request("/seller/report/"+new_id,{"csrf":csrf_for(other),"reason":"fraud"},other)[0]==303
        assert request("/seller/report/"+new_id,{"csrf":csrf_for(other),"reason":"fraud"},other)[0]==409
        assert request("/listing/"+new_id)[0]==200
        assert new_id.encode() in request("/replication/v1/catalog")[2]
        assert b'Pending' not in request("/seller/reports",cookie=stranger)[2]
        with closing(sqlite3.connect(dbroot/"meta.db")) as db:
            report_id=db.execute("SELECT id FROM reports").fetchone()[0]
            assert db.execute("SELECT count(*) FROM reports").fetchone()[0]==1
        subprocess.run([str(exe),"--moderate","hide",str(report_id)],cwd=root,check=True,capture_output=True)
        assert request("/listing/"+new_id)[0]==404
        assert request(photo_url.replace(id,new_id))[0]==404
        assert request("/seller/confirm/"+chat_id,{"csrf":csrf,"revision":new_id},recovered)[0]==409
        assert b'Persistent bicycle' not in request("/?q=bicycle")[2]
        assert new_id.encode() not in request("/replication/v1/catalog")[2]
        assert b'Persistent bicycle' not in request("/seller/favorites",cookie=recovered)[2]
        assert request("/seller/contact/"+new_id,cookie=other)[0]==404
        assert request("/seller/appeal/"+new_id,{"csrf":csrf_for(other)},other)[0]==404
        assert request("/seller/appeal/"+new_id,{"csrf":csrf},recovered)[0]==303
        with closing(sqlite3.connect(dbroot/"meta.db")) as db:
            appeal_id=db.execute("SELECT id FROM appeals").fetchone()[0]
            assert db.execute("SELECT count(*) FROM local_hides").fetchone()[0]==1
        subprocess.run([str(exe),"--moderate","restore",str(appeal_id)],cwd=root,check=True,capture_output=True)
        assert request("/listing/"+new_id)[0]==200
        assert new_id.encode() in request("/replication/v1/catalog")[2]
        assert request("/seller/confirm/"+chat_id,{"csrf":csrf,"revision":id},recovered)[0]==409
        assert request("/seller/confirm/"+chat_id,{"csrf":csrf,"revision":new_id},recovered)[0]==303
        assert b'data-trade="pending"' in request("/seller/chat/"+chat_id,cookie=recovered)[2]
        assert request("/seller/confirm/"+chat_id,{"csrf":csrf_for(other),"revision":new_id},other)[0]==303
        assert request("/seller/confirm/"+chat_id,{"csrf":csrf_for(other),"revision":new_id},other)[0]==303
        assert b'data-trade="both"' in request("/seller/chat/"+chat_id,cookie=recovered)[2]
        assert len(re.findall(rb'src="/media/[0-9a-f]{64}/[0-9a-f]{64}"',request("/listing/"+new_id)[2]))==8
        data["photo"]=base64.b64encode(png((11,33,99))).decode()
        assert request("/seller/edit/"+new_id,data,recovered)[0]==303
        latest=re.search(rb'/seller/edit/([0-9a-f]{64})',request("/seller",cookie=recovered)[2]).group(1).decode()
        assert len(re.findall(rb'src="/media/[0-9a-f]{64}/[0-9a-f]{64}"',request("/listing/"+latest)[2]))==1
        assert request("/listing/"+new_id)[0]==404
        assert request("/seller/delete/"+latest,{"csrf":csrf},recovered)[0]==303
        assert request("/listing/"+id)[0]==404
        assert request(photo_url)[0]==404
    finally:stop(p)
    with closing(sqlite3.connect(dbroot/"meta.db")) as db:
        assert db.execute("SELECT count(*) FROM trade_claims").fetchone()[0]==2
        assert db.execute("SELECT count(DISTINCT revision) FROM trade_claims").fetchone()[0]==1
        assert db.execute("SELECT count(*) FROM moderation_log").fetchone()[0]==2
        assert db.execute("SELECT count(*) FROM chat_messages").fetchone()[0]==2
        assert db.execute("SELECT count(*) FROM chat_messages WHERE is_read=0").fetchone()[0]==1
        for (cipher,) in db.execute("SELECT event FROM chat_messages"):
            assert "Synthetic encrypted chat marker" not in cipher and "Synthetic reply marker" not in cipher
    for path in dbroot.rglob("*"):
        if path.is_file():
            assert b"Synthetic encrypted chat marker" not in path.read_bytes()
            assert b"Synthetic reply marker" not in path.read_bytes()
    p=start(root)
    try:
        assert request("/listing/"+id)[0]==404
        assert request(photo_url)[0]==404
        recovered=login(key)
        assert b'/seller/delete/' not in request("/seller",cookie=recovered)[2]
        assert b'Synthetic reply marker' in request("/seller/chat/"+chat_id,cookie=recovered)[2]
        assert b'data-trade="both"' in request("/seller/chat/"+chat_id,cookie=recovered)[2]
        buyer_recovered=login(otherkey)
        assert b'Synthetic reply marker' in request("/seller/chat/"+chat_id,cookie=buyer_recovered)[2]
        assert request("/seller/read/"+chat_id,{"csrf":csrf_for(buyer_recovered)},buyer_recovered)[0]==303
        assert b'/seller/unfavorite/' in request("/seller/favorites",cookie=recovered)[2]
        assert request("/seller/unfavorite/"+favorite_id,{"csrf":csrf_for(recovered)},recovered)[0]==303
        assert b'/seller/unfavorite/' not in request("/seller/favorites",cookie=recovered)[2]
    finally:stop(p)
print("Persistent lab smoke passed: 3 starts, account recovery, owner isolation, durable photo and deletion, filters, favorites, gallery, signed encrypted chat, moderation, appeals, signed bilateral claims, owner isolation, no persisted secret.")
