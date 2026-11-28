use nostr::prelude::*;
use peoplemarket_core::{pull_peer, serve_local_connection, PersistentCatalog};
use std::net::{SocketAddr, TcpListener};
use std::thread::{self, JoinHandle};
fn event(key: &Keys, i: usize) -> Event {
    EventBuilder::new(Kind::from(30402u16), "Synthetic")
        .tags([
            Tag::parse(["d", &format!("item-{i}")]).unwrap(),
            Tag::parse(["title", "Bicycle"]).unwrap(),
            Tag::parse(["location", "City"]).unwrap(),
            Tag::parse(["price", "10", "EUR"]).unwrap(),
        ])
        .custom_created_at(Timestamp::from_secs(1000 + i as u64))
        .finalize(key)
        .unwrap()
}
fn serve(l: TcpListener, events: Vec<Event>, sessions: usize) -> JoinHandle<()> {
    thread::spawn(move || {
        let mut s = PersistentCatalog::open_in_memory().unwrap();
        for e in events {
            s.ingest(&e.as_json(), 2000).unwrap();
        }
        for _ in 0..sessions {
            let (tcp, _) = l.accept().unwrap();
            serve_local_connection(tcp, &mut s, 2000).unwrap();
        }
    })
}
#[test]
fn paged_sync_resumes_after_restart_and_offline_peer() {
    let key = Keys::generate();
    let events = (0..7).map(|i| event(&key, i)).collect::<Vec<_>>();
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap();
    let t = serve(l, events.clone(), 1);
    let path = std::env::temp_dir().join(format!(
        "peoplemarket-sync-{}.db",
        key.public_key().to_hex()
    ));
    {
        let mut s = PersistentCatalog::open(&path).unwrap();
        let r = pull_peer(&mut s, addr, 2, 1, 2000).unwrap();
        assert_eq!(r.received, 2);
        assert!(!r.complete);
        assert_eq!(s.search("Bicycle", 100).unwrap().len(), 2);
    }
    t.join().unwrap();
    {
        let mut s = PersistentCatalog::open(&path).unwrap();
        assert!(pull_peer(&mut s, addr, 2, 10, 2000).is_err());
        assert_eq!(s.search("Bicycle", 100).unwrap().len(), 2);
        let l = TcpListener::bind(addr).unwrap();
        let t = serve(l, events.clone(), 1);
        let r = pull_peer(&mut s, addr, 2, 10, 2000).unwrap();
        assert!(r.complete);
        assert_eq!(r.received, 5);
        assert_eq!(s.search("Bicycle", 100).unwrap().len(), 7);
        t.join().unwrap();
        let l = TcpListener::bind(addr).unwrap();
        let t = serve(l, events, 1);
        let r = pull_peer(&mut s, addr, 3, 10, 2000).unwrap();
        assert!(r.complete);
        assert_eq!(r.received, 7);
        assert_eq!(r.changed, 0);
        t.join().unwrap();
    }
    std::fs::remove_file(path).unwrap();
}
#[test]
fn rejects_non_loopback_and_invalid_budget() {
    let mut s = PersistentCatalog::open_in_memory().unwrap();
    assert!(pull_peer(
        &mut s,
        "192.0.2.1:1234".parse::<SocketAddr>().unwrap(),
        2,
        1,
        2000
    )
    .is_err());
    assert!(pull_peer(&mut s, "127.0.0.1:1".parse().unwrap(), 0, 1, 2000).is_err());
    assert!(pull_peer(&mut s, "127.0.0.1:1".parse().unwrap(), 2, 65, 2000).is_err());
}

#[test]
fn rejects_bad_ack_and_replays_uncommitted_page() {
    use serde_json::json;
    use tungstenite::{accept, Message};
    let k = Keys::generate();
    let e = event(&k, 1);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let e1 = e.clone();
    let t = thread::spawn(move || {
        let (tcp, _) = listener.accept().unwrap();
        tcp.set_read_timeout(Some(std::time::Duration::from_secs(5)))
            .unwrap();
        let mut ws = accept(tcp).unwrap();
        let _ = ws.read().unwrap();
        ws.send(Message::Text(
            format!("[\"PM_EVENT\",{}]", e1.as_json()).into(),
        ))
        .unwrap();
        ws.send(Message::Text(
            json!(["PM_DONE", 2, e1.id.to_hex()]).to_string().into(),
        ))
        .unwrap();
    });
    let mut store = PersistentCatalog::open_in_memory().unwrap();
    assert!(pull_peer(&mut store, addr, 2, 1, 2000).is_err());
    t.join().unwrap();
    assert_eq!(store.search("Bicycle", 10).unwrap().len(), 1);
    let listener = TcpListener::bind(addr).unwrap();
    let t = serve(listener, vec![e], 1);
    let report = pull_peer(&mut store, addr, 2, 1, 2000).unwrap();
    assert!(report.complete);
    assert_eq!(report.received, 1);
    assert_eq!(report.changed, 0);
    t.join().unwrap();
}

#[test]
fn migrates_v1_without_losing_data() {
    let k = Keys::generate();
    let p = std::env::temp_dir().join(format!("peoplemarket-v1-{}.db", k.public_key().to_hex()));
    {
        let mut s = PersistentCatalog::open(&p).unwrap();
        s.ingest(&event(&k, 1).as_json(), 2000).unwrap();
    }
    {
        let db = rusqlite::Connection::open(&p).unwrap();
        db.execute_batch("DROP TABLE sync_cursors; PRAGMA user_version=1;")
            .unwrap();
    }
    {
        let s = PersistentCatalog::open(&p).unwrap();
        assert_eq!(s.search("Bicycle", 10).unwrap().len(), 1);
    }
    {
        let db = rusqlite::Connection::open(&p).unwrap();
        let version: i64 = db
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, 2);
    }
    std::fs::remove_file(p).unwrap();
}
