"""Start isolated seller lab and verify its HTTP lifecycle using synthetic data."""
import base64
import http.client
import re
import socket
import struct
import subprocess
import sys
import time
import zlib
from pathlib import Path
from urllib.parse import urlencode

exe = Path(sys.argv[1] if len(sys.argv)>1 else ("target/debug/examples/seller_catalog.exe" if sys.platform=="win32" else "target/debug/examples/seller_catalog")).resolve()
with socket.socket() as sock:
    sock.bind(("127.0.0.1",0))
    port = sock.getsockname()[1]
origin = f"http://127.0.0.1:{port}"
process = subprocess.Popen([str(exe), str(port)], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)

def request(path, method="GET", data=None, cookie=None, cross_origin=None, raw=None, fetch_site=None, omit_origin=False):
    conn = http.client.HTTPConnection("127.0.0.1",port,timeout=5)
    headers = {}
    if cookie:
        headers["Cookie"] = cookie
    body = None
    if method == "POST":
        body = raw if raw is not None else urlencode(data or {})
        headers["Content-Type"] = "application/x-www-form-urlencoded"
        if not omit_origin:
            headers["Origin"] = cross_origin if cross_origin is not None else origin
        if fetch_site is not None:
            headers["Sec-Fetch-Site"] = fetch_site
    try:
        conn.request(method,path,body=body,headers=headers)
        r=conn.getresponse()
        return r.status,dict(r.getheaders()),r.read()
    finally:
        conn.close()

def account():
    status,headers,_=request("/seller/new","POST")
    assert status==303,(status,headers)
    assert "HttpOnly" in headers["Set-Cookie"] and "SameSite=Strict" in headers["Set-Cookie"]
    cookie=headers["Set-Cookie"].split(";")[0]
    status,_,body=request("/seller",cookie=cookie)
    assert status==200
    assert cookie.split("=",1)[1].encode() not in body
    csrf=re.search(rb'name="csrf" value="([0-9a-f]{64})"',body).group(1).decode()
    return cookie,csrf

def png():
    def chunk(t,data):
        return struct.pack(">I",len(data))+t+data+struct.pack(">I",zlib.crc32(t+data)&0xffffffff)
    return b"\x89PNG\r\n\x1a\n"+chunk(b"IHDR",struct.pack(">IIBBBBB",8,8,8,2,0,0,0))+chunk(b"IDAT",zlib.compress((b"\x00"+bytes([20,100,130])*8)*8))+chunk(b"IEND",b"")

def current_id(cookie):
    status,_,body=request("/seller",cookie=cookie)
    assert status==200
    return re.search(rb'/seller/edit/([0-9a-f]{64})',body).group(1).decode()

try:
    for _ in range(50):
        try:
            if request("/")[0]==200:
                break
        except (OSError,http.client.HTTPException):
            pass
        if process.poll() is not None:
            raise RuntimeError("Seller lab exited before ready")
        time.sleep(0.2)
    else:
        raise RuntimeError("Seller lab not ready")
    status,headers,body=request("/")
    assert b'href="/seller"' in body
    assert "script-src 'self'" in headers["Content-Security-Policy"]
    assert request("/seller.js")[0]==200
    assert request("/seller/new","POST",cross_origin="https://invalid.example")[0]==403
    assert headers["Referrer-Policy"]=="same-origin"
    assert request("/seller/new","POST",cross_origin="null")[0]==403
    assert request("/seller/new","POST",omit_origin=True)[0]==403
    assert request("/seller/new","POST",cross_origin="null",fetch_site="cross-site")[0]==403
    assert request("/seller/new","POST",cross_origin="https://invalid.example",fetch_site="same-origin")[0]==403
    assert request("/seller/new","POST",fetch_site="same-site")[0]==403
    assert request("/seller/new","POST",cross_origin="null",fetch_site="same-origin")[0]==303
    assert request("/seller/new","POST",omit_origin=True,fetch_site="same-origin")[0]==303
    a,csrf_a=account()
    b,csrf_b=account()
    d={"csrf":csrf_a,"title":"Тестовый велосипед","city":"Москва","price":"1200","currency":"RUB","description":"Тест <script>example</script>","photo":base64.b64encode(png()).decode()}
    assert request("/seller/create","POST",d)[0]==403
    assert request("/seller/create","POST",{**d,"csrf":csrf_b},cookie=a)[0]==403
    assert request("/seller/create","POST",{**d,"photo":"invalid!"},cookie=a)[0]==400
    assert request("/seller/create","POST",cookie=a,raw=urlencode(d)+"&price=1")[0]==400
    assert request("/seller/create","POST",d,cookie=a)[0]==303
    old=current_id(a)
    detail=f"/listing/{old}"
    status,_,body=request(detail)
    assert status==200 and b"&lt;script&gt;" in body
    old_photo=re.search(rb'src="(/media/[0-9a-f]{64}/[0-9a-f]{64})"',body).group(1).decode()
    status,headers,photo=request(old_photo)
    assert status==200 and headers["Content-Type"]=="image/jpeg" and photo[:2]==b"\xff\xd8"
    assert request("/seller/edit/"+old,cookie=b)[0]==404
    assert request("/seller/delete/"+old,"POST",{"csrf":csrf_b},cookie=b)[0]==404
    assert request("/seller/edit/"+old,"POST",{**d,"csrf":csrf_b},cookie=b)[0]==404
    d.pop("photo")
    d["price"]="1900"
    assert request("/seller/edit/"+old,"POST",d,cookie=a)[0]==303
    new=current_id(a)
    assert new!=old
    assert request(detail)[0]==404 and request(old_photo)[0]==404
    assert request("/seller/edit/"+old,"POST",d,cookie=a)[0]==404
    status,_,body=request("/listing/"+new)
    assert status==200 and b"1900 RUB" in body
    new_photo=re.search(rb'src="(/media/[0-9a-f]{64}/[0-9a-f]{64})"',body).group(1).decode()
    assert request(new_photo)[2]==photo
    assert request("/seller/sold/"+new,"POST",{"csrf":csrf_a},cookie=a)[0]==303
    assert request("/listing/"+new)[0]==404
    status,_,body=request("/seller",cookie=a)
    assert "Продано".encode() in body
    sold=re.search(rb'/seller/delete/([0-9a-f]{64})',body).group(1).decode()
    assert request("/seller/delete/"+sold,"POST",{"csrf":csrf_a},cookie=a)[0]==303
    assert b'/seller/delete/' not in request("/seller",cookie=a)[2]
    assert request("/seller/logout","POST",{"csrf":csrf_a},cookie=a)[0]==303
    assert request("/seller/create","POST",d,cookie=a)[0]==403
    print("Seller HTTP smoke passed: 2 sessions, origin/CSRF, upload, create, edit, ownership, stale revision, sold, delete, logout.")
finally:
    process.terminate()
    process.wait(timeout=10)
