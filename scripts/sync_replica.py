"""Pull only the public catalog view from an explicitly trusted private source.
No account data, keys, chats, favorites, report evidence or local DB copies.
"""
import argparse
import contextlib
import hashlib
import json
import os
import pathlib
import re
import shutil
import subprocess
import tempfile
import time
import urllib.parse
import urllib.request
import uuid

MAX_SNAPSHOT=16*1024*1024
MAX_BLOB=8*1024*1024
MAX_MEDIA=256*1024*1024
HEX=re.compile(r"[0-9a-f]{64}\Z")
GEN=re.compile(r"[0-9a-f]{32}\Z")

class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self,*args,**kwargs):
        raise ValueError("redirect not allowed")

def strict_object(pairs):
    result={}
    for k,v in pairs:
        if k in result: raise ValueError("duplicate JSON key")
        result[k]=v
    return result

def parse(raw):
    return json.loads(raw,object_pairs_hook=strict_object)

def get(opener,source,path,limit,content_type):
    deadline=time.monotonic()+30
    with opener.open(source+path,timeout=10) as r:
        if r.status!=200 or r.headers.get_content_type()!=content_type:
            raise ValueError("unexpected response")
        declared=r.headers.get("Content-Length")
        if declared is not None and (not declared.isdecimal() or int(declared)>limit):
            raise ValueError("response exceeds limit")
        out=bytearray()
        while True:
            if time.monotonic()>deadline: raise TimeoutError("response deadline")
            b=r.read(min(65536,limit+1-len(out)))
            if not b: break
            out.extend(b)
            if len(out)>limit: raise ValueError("response exceeds limit")
        return bytes(out)

@contextlib.contextmanager
def sync_lock(root):
    root.mkdir(parents=True,exist_ok=True)
    with (root/"sync.lock").open("a+b") as f:
        f.seek(0,os.SEEK_END)
        if f.tell()==0: f.write(b"0");f.flush()
        f.seek(0)
        if os.name=="nt":
            import msvcrt
            msvcrt.locking(f.fileno(),msvcrt.LK_NBLCK,1)
        else:
            import fcntl
            fcntl.flock(f,fcntl.LOCK_EX|fcntl.LOCK_NB)
        try: yield
        finally:
            f.seek(0)
            if os.name=="nt": msvcrt.locking(f.fileno(),msvcrt.LK_UNLCK,1)
            else: fcntl.flock(f,fcntl.LOCK_UN)

def atomic_json(path,value):
    temp=path.with_name(path.name+"."+uuid.uuid4().hex+".tmp")
    try:
        with temp.open("w",encoding="utf-8") as f:
            json.dump(value,f,separators=(",",":"));f.flush();os.fsync(f.fileno())
        os.replace(temp,path)
    finally:
        if temp.exists(): temp.unlink()

def prune_acknowledged(root,port):
    """Prune only obsolete generated directories when the reader acknowledges current."""
    if port is None: return
    pointer=root/"current"
    if not pointer.is_file(): return
    current=pointer.read_text(encoding="ascii").strip()
    if not GEN.fullmatch(current): raise ValueError("invalid generation pointer")
    opener=urllib.request.build_opener(urllib.request.ProxyHandler({}),NoRedirect())
    try:
        ack=parse(get(opener,f"http://127.0.0.1:{port}","/healthz",4096,"application/json"))
    except (OSError,ValueError): return
    if ack.get("generation")!=current: return
    gens=root/"generations"
    if not gens.is_dir() or gens.is_symlink(): raise ValueError("invalid generation directory")
    candidates=[]
    for p in gens.iterdir():
        if p.name==current: continue
        if not GEN.fullmatch(p.name) or p.is_symlink() or not p.is_dir() or p.resolve().parent!=gens.resolve():
            raise ValueError("unexpected generation path")
        candidates.append(p)
    # Keep one previous generation; current is never removed.
    for p in sorted(candidates,key=lambda x:x.stat().st_mtime,reverse=True)[1:]:
        shutil.rmtree(p)

def sync(source,root,exe,local_test=False,replica_port=None):
    if replica_port is not None and not 1<=replica_port<=65535: raise ValueError("invalid replica port")
    with sync_lock(root):
        previous={}
        state=root/"sync-status.json"
        if state.is_file():
            try: previous=parse(state.read_bytes())
            except (OSError,ValueError): pass
        status={"last_attempt":int(time.time()),"last_success":previous.get("last_success",0),"generation":previous.get("generation",""),"ok":False}
        try:
            prune_acknowledged(root,replica_port)
            _sync(source,root,exe,local_test)
            status.update(last_success=int(time.time()),generation=(root/"current").read_text(encoding="ascii").strip(),ok=True)
        finally:
            atomic_json(state,status)

def _sync(source,root,exe,local_test=False):
    u=urllib.parse.urlsplit(source)
    if (u.scheme!="https" and not(local_test and u.scheme=="http" and u.hostname=="127.0.0.1")) or not u.hostname or u.username or u.password or u.path not in ("","/") or u.query or u.fragment:
        raise ValueError("expected trusted HTTPS origin; HTTP loopback only in tests")
    source=source.rstrip("/")
    opener=urllib.request.build_opener(urllib.request.ProxyHandler({}),NoRedirect())
    root.mkdir(parents=True,exist_ok=True)
    gens=root/"generations";gens.mkdir(exist_ok=True)

    raw=get(opener,source,"/replication/v1/catalog",MAX_SNAPSHOT,"application/json")
    view=parse(raw)
    if set(view)!={"version","created_at","listings"} or view["version"]!=1 or not isinstance(view["listings"],list) or len(view["listings"])>1024: raise ValueError("invalid view")
    old=None
    pointer=root/"current"
    if pointer.exists():
        name=pointer.read_text(encoding="ascii").strip()
        if not GEN.fullmatch(name): raise ValueError("invalid current generation")
        old=gens/name
        prior=parse((old/"snapshot.json").read_bytes())
        if view["created_at"]<prior["created_at"]: raise ValueError("source snapshot moved backward")
        if view["listings"]==prior["listings"]:
            check=subprocess.run([str(exe),"--check",str(old)],timeout=180)
            if check.returncode==0:
                print("REPLICA_UNCHANGED")
                return
            # Rebuild a damaged generation from verified source bytes.
    if len(list(gens.iterdir()))>=4: raise ValueError("generation retention limit; inspect before cleanup")
    with tempfile.TemporaryDirectory(prefix=".staging-",dir=root) as temp:
        stage=pathlib.Path(temp)
        for sub in ("a","b"): (stage/sub).mkdir()
        (stage/"snapshot.json").write_bytes(raw)
        hashes=set();total=0
        for item in view["listings"]:
            if set(item)!={"event","photos"} or not isinstance(item["photos"],list) or len(item["photos"])>8: raise ValueError("invalid listing")
            event=parse(item["event"])
            eid=event["id"]
            if not isinstance(eid,str) or not HEX.fullmatch(eid): raise ValueError("invalid event id")
            for pair in item["photos"]:
                if not isinstance(pair,list) or len(pair)!=2: raise ValueError("invalid pair")
                for digest in pair:
                    if not isinstance(digest,str) or not HEX.fullmatch(digest): raise ValueError("invalid digest")
                    if digest in hashes: continue
                    data=None
                    if old:
                        prior=old/"a"/digest
                        if prior.is_file() and prior.stat().st_size<=MAX_BLOB:
                            candidate=prior.read_bytes()
                            if hashlib.sha256(candidate).hexdigest()==digest: data=candidate
                    if data is None: data=get(opener,source,f"/media/{eid}/{digest}",MAX_BLOB,"image/jpeg")
                    if hashlib.sha256(data).hexdigest()!=digest: raise ValueError("blob hash mismatch")
                    total+=len(data)
                    if total>MAX_MEDIA: raise ValueError("media budget exceeded")
                    for sub in ("a","b"): (stage/sub/digest).write_bytes(data)
                    hashes.add(digest)
        subprocess.run([str(exe),"--check",str(stage)],check=True,timeout=180)
        # A concurrent edit/deletion must abort activation rather than expose an outdated view.
        latest=parse(get(opener,source,"/replication/v1/catalog",MAX_SNAPSHOT,"application/json"))
        if set(latest)!={"version","created_at","listings"} or latest["version"]!=1 or latest["listings"]!=view["listings"] or latest["created_at"]<view["created_at"]:
            raise ValueError("source changed during pull; keep previous generation and retry later")
        name=uuid.uuid4().hex
        # Activation is atomic; a failure never changes the current pointer.
        destination=gens/name
        shutil.copytree(stage,destination)
        tmp=root/("current."+name+".tmp")
        with tmp.open("w",encoding="ascii") as f:
            f.write(name+"\n");f.flush();os.fsync(f.fileno())
        os.replace(tmp,pointer)
        print(f"REPLICA_ACTIVATED listings={len(view['listings'])} blobs={len(hashes)} bytes={total}")

if __name__=="__main__":
    p=argparse.ArgumentParser()
    p.add_argument("source");p.add_argument("root",type=pathlib.Path);p.add_argument("exe",type=pathlib.Path)
    p.add_argument("--local-test",action="store_true")
    p.add_argument("--replica-port",type=int)
    a=p.parse_args()
    sync(a.source,a.root.resolve(),a.exe.resolve(),a.local_test,a.replica_port)
