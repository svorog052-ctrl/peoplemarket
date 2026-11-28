use nostr::prelude::*;
use peoplemarket_core::{serve_local_connection, PersistentCatalog};
use serde_json::{json, Value};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::thread::{self, JoinHandle};
use tungstenite::{client, Message, WebSocket};

type Peer = WebSocket<TcpStream>;

fn node(path: PathBuf) -> (SocketAddr, JoinHandle<()>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap();
    let t = thread::spawn(move || {
        let mut store = PersistentCatalog::open(path).unwrap();
        let (stream, _) = l.accept().unwrap();
        serve_local_connection(stream, &mut store, 1005).unwrap();
    });
    (addr, t)
}
fn connect(addr: SocketAddr) -> Peer {
    let tcp = TcpStream::connect_timeout(&addr, std::time::Duration::from_secs(3)).unwrap();
    tcp.set_read_timeout(Some(std::time::Duration::from_secs(5)))
        .unwrap();
    tcp.set_write_timeout(Some(std::time::Duration::from_secs(5)))
        .unwrap();
    client(format!("ws://{addr}/"), tcp).unwrap().0
}
fn send(peer: &mut Peer, v: Value) {
    peer.send(Message::Text(v.to_string().into())).unwrap();
}
fn recv(peer: &mut Peer) -> Value {
    serde_json::from_str(peer.read().unwrap().to_text().unwrap()).unwrap()
}
fn publish(peer: &mut Peer, e: &Event) -> Value {
    send(
        peer,
        json!([
            "EVENT",
            serde_json::from_str::<Value>(&e.as_json()).unwrap()
        ]),
    );
    recv(peer)
}
fn snapshot(peer: &mut Peer) -> Vec<Event> {
    send(peer, json!(["REQ","sync",{"kinds":[30402,5],"limit":100}]));
    let mut result = Vec::new();
    loop {
        let msg = recv(peer);
        match msg[0].as_str().unwrap() {
            "EVENT" => {
                assert_eq!(msg[1], "sync");
                result.push(Event::from_json(msg[2].to_string()).unwrap());
            }
            "EOSE" => {
                assert_eq!(msg[1], "sync");
                break;
            }
            other => panic!("unexpected: {other}"),
        }
    }
    assert_eq!(recv(peer)[0], "CLOSED");
    result
}
fn stop(mut peer: Peer, t: JoinHandle<()>) {
    peer.close(None).unwrap();
    t.join().unwrap();
}
#[test]
fn three_loopback_websocket_nodes_recover_offline_catalog() {
    let key = Keys::generate();
    let path = |label: &str| {
        std::env::temp_dir().join(format!(
            "peoplemarket-ws-{}-{label}.db",
            key.public_key().to_hex()
        ))
    };
    let (a, ta) = node(path("a"));
    let (b, tb) = node(path("b"));
    let (c, tc) = node(path("c"));
    let mut pa = connect(a);
    let mut pb = connect(b);
    let mut pc = connect(c);
    let listing = |d: &str, title: &str, at: u64| {
        EventBuilder::new(Kind::from(30402u16), "Synthetic")
            .tags([
                Tag::parse(["d", d]).unwrap(),
                Tag::parse(["title", title]).unwrap(),
                Tag::parse(["location", "City"]).unwrap(),
                Tag::parse(["price", "10", "EUR"]).unwrap(),
            ])
            .custom_created_at(Timestamp::from_secs(at))
            .finalize(&key)
            .unwrap()
    };
    let old = listing("bike", "Bike", 1000);
    let item = listing("chair", "Chair", 1001);
    assert_eq!(publish(&mut pa, &old)[2], true);
    assert_eq!(publish(&mut pb, &old)[2], true);
    stop(pb, tb); // B goes offline with old data
    assert_eq!(publish(&mut pa, &item)[2], true);
    let address = format!("30402:{}:bike", key.public_key().to_hex());
    let del = EventBuilder::new(Kind::from(5u16), "")
        .tags([Tag::parse(["a", address.as_str()]).unwrap()])
        .custom_created_at(Timestamp::from_secs(1002))
        .finalize(&key)
        .unwrap();
    assert_eq!(publish(&mut pa, &del)[2], true);
    let mut forged = item.clone();
    forged.content = "changed".into();
    assert_eq!(publish(&mut pa, &forged)[2], false);
    let events = snapshot(&mut pa);
    assert_eq!(events.len(), 2);
    stop(pa, ta); // A offline; C still reachable
    for e in &events {
        assert_eq!(publish(&mut pc, e)[2], true);
    }
    let (b2, tb2) = node(path("b"));
    let mut pb2 = connect(b2);
    for e in snapshot(&mut pc) {
        assert_eq!(publish(&mut pb2, &e)[2], true);
    }
    assert_eq!(publish(&mut pb2, &old)[2], false);
    let out = snapshot(&mut pb2);
    assert_eq!(out.len(), 2);
    assert!(out.iter().any(|e| e.id == item.id));
    assert!(out.iter().any(|e| e.id == del.id));
    assert!(!out.iter().any(|e| e.id == old.id));
    stop(pb2, tb2);
    stop(pc, tc);
    for label in ["a", "b", "c"] {
        std::fs::remove_file(path(label)).unwrap();
    }
}
