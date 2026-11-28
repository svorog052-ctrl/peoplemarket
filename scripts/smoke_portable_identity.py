"""Two separate loopback servers and one isolated synthetic key-holder process."""
import http.client,json,socket,subprocess,sys,tempfile,time,secrets
from pathlib import Path
base=Path(__file__).resolve().parents[1]
exe=base/"target/debug/examples"/("portable_identity.exe" if sys.platform=="win32" else "portable_identity")
def port():
    with socket.socket() as s:s.bind(("127.0.0.1",0));return s.getsockname()[1]
a,b=port(),port()
while a==b:b=port()
def request(p,path,data=None):
    c=http.client.HTTPConnection("127.0.0.1",p,timeout=5)
    try:
        c.request("GET" if data is None else "POST",path,body=json.dumps(data).encode() if data is not None else None,headers={"Content-Type":"application/json"} if data is not None else {})
        r=c.getresponse();return r.status,json.loads(r.read())
    finally:c.close()
def start(root,p):
    child=subprocess.Popen([str(exe),"--serve",str(root),str(p)],stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
    try:
        for _ in range(50):
            try:
                if request(p,"/active")[0]==200:return child
            except (OSError,http.client.HTTPException):pass
            if child.poll() is not None:raise RuntimeError("node exited")
            time.sleep(.2)
        raise RuntimeError("node not ready")
    except BaseException:child.terminate();child.wait(timeout=10);raise
def stop(p):
    if p is not None and p.poll() is None:p.terminate();p.wait(timeout=10)
with tempfile.TemporaryDirectory() as tmp:
    roots=[Path(tmp)/str(i) for i in range(2)]
    for root in roots:root.mkdir();(root/"portable-identity-lab").touch()
    pa=pb=client=None
    try:
        pa=start(roots[0],a);pb=start(roots[1],b)
        vault=Path(tmp)/"client.ncryptsec"
        password=secrets.token_urlsafe(24)
        def create(pw):
            return subprocess.run([str(exe),"--create-vault",str(vault)],input=pw+"\n",text=True,encoding="utf-8",capture_output=True,timeout=120)
        created=create(password)
        assert created.returncode==0
        encrypted=vault.read_bytes()
        assert encrypted.startswith(b"ncryptsec1") and password.encode() not in encrypted
        assert create(password).returncode!=0 and vault.read_bytes()==encrypted
        wrong=subprocess.run([str(exe),"--client-vault",str(vault)],input=secrets.token_urlsafe(24)+"\n",text=True,capture_output=True,timeout=120)
        assert wrong.returncode!=0 and not wrong.stdout
        def unlock():
            c=subprocess.Popen([str(exe),"--client-vault",str(vault)],stdin=subprocess.PIPE,stdout=subprocess.PIPE,text=True,encoding="utf-8")
            c.stdin.write(password+"\n");c.stdin.flush();return c
        client=unlock()
        ident=json.loads(client.stdout.readline())
        author=ident["author"];listing=ident["listing"];eid=json.loads(listing)["id"]
        assert json.loads(created.stdout)["author"]==author
        def challenge(p,target=None):
            status,c=request(p,"/challenge",{"author":author,"target":target})
            assert status==200;return c
        def sign(c):
            client.stdin.write(json.dumps(c)+"\n");client.stdin.flush()
            return json.loads(client.stdout.readline())["proof"]
        def prove(p,proof,event=None):return request(p,"/prove",{"proof":proof,"listing":event})
        ca,cb=challenge(a),challenge(b);assert ca["audience"]!=cb["audience"]
        proof=sign(ca)
        assert prove(b,proof)[0]==403
        assert prove(a,proof)==(200,{"author":author,"scope":"login"})
        assert prove(a,proof)[0]==403
        assert prove(b,sign(cb))==(200,{"author":author,"scope":"login"})
        assert prove(a,sign(challenge(a)),listing)[0]==403
        assert prove(a,sign(challenge(a,eid)))[0]==403
        for p in (a,b):
            proof=sign(challenge(p,eid))
            assert prove(p,proof,listing)==(200,{"author":author,"scope":"publish","event":eid})
            assert prove(p,proof,listing)[0]==403
            assert json.loads(request(p,"/active")[1]["events"][0])["id"]==eid
        old=sign(challenge(a))
        stop(pa);pa=start(roots[0],a)
        assert prove(a,old)[0]==403
        assert prove(a,sign(challenge(a)))[0]==200
        assert request(a,"/active")[1]==request(b,"/active")[1]
        client.stdin.close();assert client.wait(timeout=10)==0
        client=unlock()
        assert json.loads(client.stdout.readline())["author"]==author
        assert prove(b,sign(challenge(b)))[0]==200
        assert vault.read_bytes()==encrypted
        client.stdin.close();assert client.wait(timeout=10)==0
    finally:stop(client);stop(pa);stop(pb)
print("R3F identity smoke passed: encrypted client vault, client restart, wrong password, no overwrite, 2 servers, same public identity, scoped publication, replay/cross-node/restart rejection.")
