"""Explicit two-way exchange for the loopback-only signed federation lab."""
import argparse
import http.client
import json

LIMIT=16*1024*1024
OUTCOMES={"added","replaced","duplicate","stale","deleted","deletion"}

def call(port,path,event=None):
    if not 1<=port<=65535:raise ValueError("invalid loopback port")
    conn=http.client.HTTPConnection("127.0.0.1",port,timeout=10)
    try:
        conn.request("GET" if event is None else "POST",path,body=event.encode("utf-8") if event is not None else None,headers={"Content-Type":"application/json"} if event is not None else {})
        r=conn.getresponse()
        data=r.read(LIMIT+1)
        if len(data)>LIMIT:raise ValueError("response limit")
        if r.status!=200:raise ValueError(f"peer rejected request: HTTP {r.status}")
        return json.loads(data)
    finally:conn.close()

def snapshot(port):
    v=call(port,"/events")
    if set(v)!={"version","events"} or v["version"]!=1 or not isinstance(v["events"],list) or len(v["events"])>1024:raise ValueError("invalid snapshot")
    total=0;last=""
    for raw in v["events"]:
        if not isinstance(raw,str):raise ValueError("invalid event")
        n=len(raw.encode("utf-8"));total+=n
        if n>65536 or total>8*1024*1024:raise ValueError("event budget exceeded")
        id=json.loads(raw)["id"]
        if not isinstance(id,str) or len(id)!=64 or any(c not in "0123456789abcdef" for c in id) or id<=last:raise ValueError("invalid event ordering")
        last=id
    return v["events"]

def exchange(a,b):
    if a==b:raise ValueError("distinct nodes required")
    # Both snapshots must be available before transmitting any events.
    left=snapshot(a);right=snapshot(b)
    outcomes={}
    for port,events in ((a,right),(b,left)):
        for event in events:
            r=call(port,"/events",event)
            if set(r)!={"outcome"} or r["outcome"] not in OUTCOMES:raise ValueError("invalid acknowledgement")
            outcomes[r["outcome"]]=outcomes.get(r["outcome"],0)+1
    return outcomes

if __name__=="__main__":
    p=argparse.ArgumentParser()
    p.add_argument("left",type=int);p.add_argument("right",type=int)
    a=p.parse_args()
    print(json.dumps(exchange(a.left,a.right),sort_keys=True))
