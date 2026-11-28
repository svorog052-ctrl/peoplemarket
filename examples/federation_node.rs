//! Loopback-only federation lab. Do not mount the seller or replica database.
use nostr::prelude::*;
use peoplemarket_core::{FederationCatalog, StoreOutcome, MAX_EVENT_BYTES};
use serde_json::{json, Value};
use std::io::Read;
use std::{
    collections::HashSet,
    error::Error,
    net::SocketAddr,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};
use tiny_http::{Header, Method, Request, Response, Server, StatusCode};
type Result<T> = std::result::Result<T, Box<dyn Error + Send + Sync>>;
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
fn listing(k: &Keys, d: &str, title: &str, at: u64) -> Result<Event> {
    let tags = [
        Tag::parse(["d", d])?,
        Tag::parse(["title", title])?,
        Tag::parse(["location", "Test city"])?,
        Tag::parse(["price", "100", "RUB"])?,
        Tag::parse(["status", "active"])?,
    ];
    Ok(
        EventBuilder::new(Kind::from(30402u16), "Synthetic federation fixture")
            .tags(tags)
            .custom_created_at(Timestamp::from_secs(at))
            .finalize(k)?,
    )
}
fn deletion(k: &Keys, address: &str, at: u64) -> Result<Event> {
    Ok(EventBuilder::new(Kind::from(5u16), "")
        .tags([Tag::parse(["a", address])?])
        .custom_created_at(Timestamp::from_secs(at))
        .finalize(k)?)
}
fn fixtures() -> Result<()> {
    let a = Keys::generate();
    let b = Keys::generate();
    let other = Keys::generate();
    let t = now().saturating_sub(20);
    let a0 = listing(&a, "a", "Alpha original", t)?;
    let b0 = listing(&b, "b", "Beta original", t)?;
    let a1 = listing(&a, "a", "Alpha revision one", t + 1)?;
    let a2 = listing(&a, "a", "Alpha revision two", t + 1)?;
    let address = format!("30402:{}:a", a.public_key().to_hex());
    let delete = deletion(&a, &address, t + 2)?;
    let forged = deletion(&b, &address, t + 2)?;
    let exact = EventBuilder::new(Kind::from(5u16), "")
        .tags([Tag::parse(["e", a1.id.to_hex().as_str()])?])
        .custom_created_at(Timestamp::from_secs(t + 2))
        .finalize(&a)?;
    let renewed = listing(&a, "a", "Alpha new after deletion", t + 3)?;
    let unknown = listing(&other, "x", "Unapproved author", t)?;
    let mut invalid = a0.clone();
    invalid.content = "tampered".into();
    println!(
        "{}",
        json!({"authors":[a.public_key().to_hex(),b.public_key().to_hex()],"a0":a0.as_json(),"b0":b0.as_json(),"a1":a1.as_json(),"a2":a2.as_json(),"delete":delete.as_json(),"forged":forged.as_json(),"exact":exact.as_json(),"renewed":renewed.as_json(),"unknown":unknown.as_json(),"invalid":invalid.as_json()})
    );
    Ok(())
}
fn header<'a>(req: &'a Request, name: &'static str) -> Option<&'a str> {
    let mut it = req.headers().iter().filter(|h| h.field.equiv(name));
    let first = it.next()?;
    if it.next().is_some() {
        None
    } else {
        Some(first.value.as_str())
    }
}
fn event_list(events: Vec<Event>) -> Value {
    json!({"version":1,"events":events.iter().map(Event::as_json).collect::<Vec<_>>()})
}
fn respond(req: &mut Request, host: &str, db: &mut FederationCatalog) -> (u16, Value) {
    let error = |s, code| (s, json!({"error":code}));
    if header(req, "Host") != Some(host) {
        return error(400, "host");
    }
    if req.method() == &Method::Get {
        let v = match req.url() {
            "/events" => db.snapshot(),
            "/active" => db.active(),
            _ => return error(404, "route"),
        };
        return match v {
            Ok(events) => (200, event_list(events)),
            Err(_) => error(503, "snapshot"),
        };
    }
    if req.method() != &Method::Post || req.url() != "/events" {
        return error(405, "method");
    }
    // Non-browser explicit lab clients only. No cookie-based authentication.
    if req
        .headers()
        .iter()
        .any(|h| h.field.equiv("Origin") || h.field.equiv("Sec-Fetch-Site"))
    {
        return error(403, "browser");
    }
    if header(req, "Content-Type") != Some("application/json") {
        return error(415, "type");
    }
    let Some(n) = header(req, "Content-Length")
        .and_then(|v| v.parse::<usize>().ok())
        .filter(|n| *n > 0 && *n <= MAX_EVENT_BYTES)
    else {
        return error(400, "size");
    };
    if req.body_length() != Some(n) {
        return error(400, "size");
    }
    let mut body = Vec::new();
    if req
        .as_reader()
        .take((MAX_EVENT_BYTES + 1) as u64)
        .read_to_end(&mut body)
        .is_err()
        || body.len() != n
    {
        return error(400, "body");
    }
    let Ok(raw) = String::from_utf8(body) else {
        return error(400, "utf8");
    };
    match db.ingest(&raw, now()) {
        Ok(outcome) => {
            let s = match outcome {
                StoreOutcome::Added => "added",
                StoreOutcome::Replaced => "replaced",
                StoreOutcome::Duplicate => "duplicate",
                StoreOutcome::Stale => "stale",
                StoreOutcome::Deleted => "deleted",
                StoreOutcome::DeletionRecorded => "deletion",
            };
            (200, json!({"outcome":s}))
        }
        Err(_) => error(422, "invalid_event"),
    }
}
fn serve(root: &Path, port: u16) -> Result<()> {
    if port == 0 {
        return Err("invalid port".into());
    }
    // Dedicated explicit marker and allowlist. Never reuse live application data.
    let raw = std::fs::read_to_string(root.join("federation-authors.json"))?;
    if raw.len() > 4096 {
        return Err("allowlist exceeds limit".into());
    }
    let entries: Vec<String> = serde_json::from_str(&raw)?;
    let authors: HashSet<_> = entries
        .iter()
        .map(|k| PublicKey::parse(k))
        .collect::<std::result::Result<_, _>>()?;
    if authors.len() != entries.len() {
        return Err("duplicate author".into());
    }
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(root.join("federation.lock"))?;
    lock.try_lock()?;
    let mut db = FederationCatalog::open(root.join("federation.db"), authors)?;
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let host = addr.to_string();
    let server = Server::http(addr)?;
    println!("Federation laboratory only: http://{host}");
    loop {
        let mut req = server.recv()?;
        let (status, v) = respond(&mut req, &host, &mut db);
        let body = v.to_string();
        let (status, body) = if body.len() > 16 * 1024 * 1024 {
            (503, json!({"error":"snapshot_limit"}).to_string())
        } else {
            (status, body)
        };
        let mut r = Response::from_string(body).with_status_code(StatusCode(status));
        for (n, v) in [
            ("Content-Type", "application/json"),
            ("Cache-Control", "no-store"),
            ("X-Content-Type-Options", "nosniff"),
        ] {
            r.add_header(Header::from_bytes(n.as_bytes(), v.as_bytes()).map_err(|_| "header")?);
        }
        if let Err(e) = req.respond(r) {
            eprintln!("response error: {e}");
        }
    }
}
fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [mode] if mode == "--fixtures" => fixtures(),
        [mode, root, port] if mode == "--serve" => serve(Path::new(root), port.parse()?),
        _ => Err("usage: federation_node --fixtures | --serve ROOT PORT".into()),
    }
}
