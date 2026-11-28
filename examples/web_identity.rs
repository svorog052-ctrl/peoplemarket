//! R3G2 isolated web identity experiment; no existing accounts or private keys.
use nostr::prelude::*;
use peoplemarket_core::{
    prepare_photo, validate_received_json, BlobId, MirroredMedia, PersistentCatalog, PhotoRef,
    PortableAuth, PreparedPhoto, StoreOutcome,
};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    error::Error,
    io::Read,
    net::SocketAddr,
    path::Path,
    time::{Instant, SystemTime, UNIX_EPOCH},
};
use tiny_http::{Header, Method, Request, Response, Server, StatusCode};
type Result<T> = std::result::Result<T, Box<dyn Error + Send + Sync>>;
const HTML: &str = include_str!("web_identity.html");
const JS: &str = include_str!("web_identity.js");
const CSS: &str = include_str!("web_identity.css");
fn token() -> String {
    Keys::generate().public_key().to_hex()
}
fn header<'a>(r: &'a Request, name: &'static str) -> Option<&'a str> {
    let mut it = r.headers().iter().filter(|h| h.field.equiv(name));
    let a = it.next()?;
    if it.next().is_some() {
        None
    } else {
        Some(a.value.as_str())
    }
}
fn cookie(r: &Request, name: &str) -> Option<String> {
    let raw = header(r, "Cookie")?;
    let mut result = None;
    for pair in raw.split(';') {
        if let Some((k, v)) = pair.trim().split_once('=') {
            if k == name {
                if result.is_some() || BlobId::parse(v).is_err() {
                    return None;
                }
                result = Some(v.to_owned());
            }
        }
    }
    result
}
fn body(r: &mut Request) -> Result<Value> {
    let limit = if r.url() == "/api/photo" {
        1_400_000
    } else {
        150000
    };
    if header(r, "Content-Type") != Some("application/json") {
        return Err("content type".into());
    }
    let n = header(r, "Content-Length")
        .and_then(|v| v.parse::<usize>().ok())
        .filter(|n| *n > 0 && *n <= limit)
        .ok_or("body size")?;
    if r.body_length() != Some(n) {
        return Err("length".into());
    }
    let mut b = Vec::new();
    r.as_reader().take((limit + 1) as u64).read_to_end(&mut b)?;
    if b.len() != n {
        return Err("length".into());
    }
    Ok(serde_json::from_slice(&b)?)
}
struct Reply {
    status: u16,
    kind: &'static str,
    body: Vec<u8>,
    cookies: Vec<String>,
}
impl Reply {
    fn json(status: u16, v: Value) -> Self {
        Self {
            status,
            kind: "application/json",
            body: v.to_string().into_bytes(),
            cookies: vec![],
        }
    }
    fn err(status: u16, msg: &str) -> Self {
        Self::json(status, json!({"error":msg}))
    }
    fn static_file(kind: &'static str, body: &str) -> Self {
        Self {
            status: 200,
            kind,
            body: body.as_bytes().to_vec(),
            cookies: vec![],
        }
    }
    fn set(&mut self, name: &str, value: &str, age: u64) {
        self.cookies.push(format!(
            "{name}={value}; Path=/; Max-Age={age}; HttpOnly; SameSite=Strict"
        ));
    }
}
#[derive(Clone)]
struct Session {
    author: PublicKey,
    csrf: String,
    expires: u64,
}
struct Lab {
    auth: PortableAuth,
    sessions: HashMap<String, Session>,
    bindings: HashMap<String, (String, u64)>,
    db: PersistentCatalog,
    media: MirroredMedia,
    root: std::path::PathBuf,
    pending: HashMap<String, Vec<PreparedPhoto>>,
    uploads: usize,
}
impl Lab {
    // A reference is usable only if the owner staged that exact pair in this
    // session, or it is already bound to this owner's current base revision.
    fn persist_gallery(
        &self,
        session: &Session,
        photos: &[PhotoRef],
        old: &[PhotoRef],
    ) -> std::result::Result<(), u16> {
        let staged = self.pending.get(&session.csrf);
        let mut selected = Vec::new();
        for p in photos {
            if old
                .iter()
                .any(|o| o.main == p.main && o.thumbnail == p.thumbnail)
            {
                self.media
                    .verify_replica_jpeg(&p.main)
                    .map_err(|_| 503u16)?;
                self.media
                    .verify_replica_jpeg(&p.thumbnail)
                    .map_err(|_| 503u16)?;
            } else {
                let Some(prepared) = staged.and_then(|v| {
                    v.iter().find(|x| {
                        x.manifest().main == p.main && x.manifest().thumbnail == p.thumbnail
                    })
                }) else {
                    return Err(403);
                };
                selected.push(prepared);
            }
        }
        // Conservative bound; existing deduplicated bytes can be counted twice.
        let added = selected
            .iter()
            .map(|p| p.main_bytes().len() + p.thumbnail_bytes().len())
            .sum::<usize>() as u64;
        for dir in [&self.root.join("media-a"), &self.root.join("media-b")] {
            let mut used = 0u64;
            let mut files = 0usize;
            for entry in std::fs::read_dir(dir).map_err(|_| 503u16)? {
                let e = entry.map_err(|_| 503u16)?;
                let m = std::fs::symlink_metadata(e.path()).map_err(|_| 503u16)?;
                if !m.file_type().is_file()
                    || BlobId::parse(&e.file_name().to_string_lossy()).is_err()
                {
                    return Err(503);
                }
                used = used.checked_add(m.len()).ok_or(429u16)?;
                files += 1;
            }
            if used.saturating_add(added) > 64 * 1024 * 1024 || files + selected.len() * 2 > 4096 {
                return Err(429);
            }
        }
        for p in selected {
            self.media.store_photo(p).map_err(|_| 503u16)?;
        }
        Ok(())
    }
    fn photo(&mut self, s: &Session, v: &Value) -> Reply {
        use base64::{engine::general_purpose::STANDARD, Engine};
        let Some(raw) = v
            .get("photo")
            .and_then(Value::as_str)
            .filter(|x| x.len() <= 1_398_104 && v.as_object().is_some_and(|o| o.len() == 2))
        else {
            return Reply::err(400, "photo size");
        };
        if self.uploads >= 128 {
            return Reply::err(429, "upload limit");
        }
        self.uploads += 1;
        let Ok(bytes) = STANDARD.decode(raw) else {
            return Reply::err(422, "photo encoding");
        };
        if bytes.len() > 1024 * 1024 {
            return Reply::err(400, "photo size");
        }
        let Ok(p) = prepare_photo(&bytes) else {
            return Reply::err(422, "invalid image");
        };
        let pair = json!([p.manifest().main.as_str(), p.manifest().thumbnail.as_str()]);
        let used: usize = self
            .pending
            .values()
            .flatten()
            .map(|p| p.main_bytes().len() + p.thumbnail_bytes().len())
            .sum();
        let current = self.pending.entry(s.csrf.clone()).or_default();
        if current.iter().any(|x| {
            x.manifest().main == p.manifest().main
                && x.manifest().thumbnail == p.manifest().thumbnail
        }) {
            return Reply::json(200, json!({"pair":pair}));
        }
        if current.len() >= 8
            || used + p.main_bytes().len() + p.thumbnail_bytes().len() > 24 * 1024 * 1024
        {
            return Reply::err(429, "staging limit");
        }
        current.push(p);
        Reply::json(200, json!({"pair":pair}))
    }
    fn image(&self, s: Option<&Session>, path: &str, now: u64) -> Reply {
        let Some(s) = s else {
            return Reply::err(401, "login required");
        };
        let Some((id, hash)) = path
            .strip_prefix("/api/media/")
            .and_then(|p| p.split_once('/'))
        else {
            return Reply::err(404, "media");
        };
        let (Ok(_), Ok(blob)) = (BlobId::parse(id), BlobId::parse(hash)) else {
            return Reply::err(404, "media");
        };
        let event = match self.db.active_by_id(id) {
            Ok(Some(e)) if e.pubkey == s.author => e,
            Ok(_) => return Reply::err(404, "media"),
            Err(_) => return Reply::err(503, "catalog"),
        };
        let Ok(v) = validate_received_json(&event.as_json(), now) else {
            return Reply::err(503, "catalog");
        };
        if !v
            .photos()
            .iter()
            .any(|p| p.main == blob || p.thumbnail == blob)
        {
            return Reply::err(404, "media");
        }
        if self.media.verify_replica_jpeg(&blob).is_err() {
            return Reply::err(503, "media unavailable");
        }
        match self.media.fetch(&blob) {
            Ok(bytes) => Reply {
                status: 200,
                kind: "image/jpeg",
                body: bytes,
                cookies: vec![],
            },
            Err(_) => Reply::err(503, "media unavailable"),
        }
    }
    fn handle(&mut self, r: &mut Request, host: &str, now: u64) -> Reply {
        if header(r, "Host") != Some(host) {
            return Reply::err(400, "host");
        }
        self.sessions.retain(|_, s| now <= s.expires);
        self.pending
            .retain(|csrf, _| self.sessions.values().any(|s| &s.csrf == csrf));
        self.bindings.retain(|_, (_, expiry)| now <= *expiry);
        let sid = cookie(r, "pm_web_session");
        let session = sid.as_ref().and_then(|id| self.sessions.get(id)).cloned();
        if r.method() == &Method::Get {
            if r.url().starts_with("/api/media/") {
                return self.image(session.as_ref(), r.url(), now);
            }
            return match r.url() {
                "/" => Reply::static_file("text/html; charset=utf-8", HTML),
                "/identity.js" => Reply::static_file("text/javascript; charset=utf-8", JS),
                "/identity.css" => Reply::static_file("text/css; charset=utf-8", CSS),
                "/api/me" => match session {
                    Some(s) => match self.db.public_snapshot() {
                        Ok(events) => Reply::json(
                            200,
                            json!({"author":s.author.to_hex(),"csrf":s.csrf,"listings":events.into_iter().filter(|e|e.pubkey==s.author).map(|e|e.as_json()).collect::<Vec<_>>()}),
                        ),
                        Err(_) => Reply::err(503, "catalog"),
                    },
                    None => Reply::err(401, "login required"),
                },
                _ => Reply::err(404, "route"),
            };
        }
        if r.method() != &Method::Post {
            return Reply::err(405, "method");
        }
        if header(r, "Origin") != Some(&format!("http://{host}"))
            || header(r, "Sec-Fetch-Site").is_some_and(|s| s != "same-origin")
        {
            return Reply::err(403, "origin");
        }
        let Ok(v) = body(r) else {
            return Reply::err(400, "body");
        };
        match r.url() {
            "/api/challenge" => {
                let Some(raw) = v
                    .get("author")
                    .and_then(Value::as_str)
                    .filter(|_| v.as_object().is_some_and(|o| o.len() == 1))
                else {
                    return Reply::err(400, "author");
                };
                let Ok(k) = PublicKey::parse(raw) else {
                    return Reply::err(400, "author");
                };
                if k.to_hex() != raw {
                    return Reply::err(400, "author");
                }
                let Ok(c) = self.auth.issue(k, None, now) else {
                    return Reply::err(429, "limit");
                };
                let mut out = Reply::json(
                    200,
                    json!({"audience":c.audience,"nonce":c.nonce,"author":c.author.to_hex(),"target":null,"issued":c.issued,"expires":c.expires}),
                );
                let binding = token();
                self.bindings.insert(binding.clone(), (c.nonce, c.expires));
                out.set("pm_web_challenge", &binding, 60);
                out
            }
            "/api/login" => {
                let Some(raw) = v
                    .get("proof")
                    .and_then(Value::as_str)
                    .filter(|s| s.len() <= 8192 && v.as_object().is_some_and(|o| o.len() == 1))
                else {
                    return Reply::err(400, "proof");
                };
                let Ok(event) = Event::from_json(raw) else {
                    return Reply::err(403, "proof");
                };
                let nonce = event
                    .tags
                    .iter()
                    .find(|t| t.as_slice().first().is_some_and(|s| s == "pm-nonce"))
                    .and_then(|t| t.as_slice().get(1))
                    .map(String::as_str);
                let bound = cookie(r, "pm_web_challenge");
                if bound
                    .as_ref()
                    .and_then(|b| self.bindings.get(b))
                    .map(|(n, _)| n.as_str())
                    != nonce
                    || nonce.is_none()
                {
                    return Reply::err(403, "challenge binding");
                }
                if self.sessions.len() >= 64 && session.is_none() {
                    return Reply::err(429, "sessions");
                }
                let Ok((author, None)) = self.auth.consume(raw, now) else {
                    return Reply::err(403, "proof");
                };
                if let Some(binding) = bound {
                    self.bindings.remove(&binding);
                }
                if let Some(id) = sid {
                    self.sessions.remove(&id);
                }
                let id = token();
                self.sessions.insert(
                    id.clone(),
                    Session {
                        author,
                        csrf: token(),
                        expires: now.saturating_add(1800),
                    },
                );
                let mut out = Reply::json(200, json!({"author":author.to_hex()}));
                out.set("pm_web_challenge", "", 0);
                out.set("pm_web_session", &id, 1800);
                out
            }
            "/api/logout" | "/api/publish" | "/api/edit" | "/api/delete" | "/api/photo"
            | "/api/photo/reset" => {
                let Some(s) = session else {
                    return Reply::err(401, "login required");
                };
                if v.get("csrf").and_then(Value::as_str) != Some(s.csrf.as_str()) {
                    return Reply::err(403, "csrf");
                }
                if r.url() == "/api/photo/reset" {
                    if v.as_object().is_none_or(|o| o.len() != 1) {
                        return Reply::err(400, "shape");
                    }
                    self.pending.remove(&s.csrf);
                    return Reply::json(200, json!({"ok":true}));
                }
                if r.url() == "/api/photo" {
                    return self.photo(&s, &v);
                }
                if r.url() == "/api/logout" {
                    if v.as_object().is_none_or(|o| o.len() != 1) {
                        return Reply::err(400, "shape");
                    }
                    if let Some(id) = sid {
                        self.sessions.remove(&id);
                    }
                    let mut out = Reply::json(200, json!({"ok":true}));
                    out.set("pm_web_session", "", 0);
                    return out;
                }
                if matches!(r.url(), "/api/edit" | "/api/delete") {
                    let Some(raw) = v.get("event").and_then(Value::as_str).filter(|s| {
                        s.len() <= 65536 && v.as_object().is_some_and(|o| o.len() == 3)
                    }) else {
                        return Reply::err(400, "event");
                    };
                    let Some(base) = v
                        .get("base")
                        .and_then(Value::as_str)
                        .filter(|id| BlobId::parse(id).is_ok())
                    else {
                        return Reply::err(400, "base");
                    };
                    let Ok(e) = Event::from_json(raw) else {
                        return Reply::err(422, "event");
                    };
                    if e.pubkey != s.author {
                        return Reply::err(403, "author");
                    }
                    if e.verify().is_err() {
                        return Reply::err(422, "signature");
                    }
                    let old = match self.db.active_by_id(base) {
                        Ok(Some(e)) => e,
                        Ok(None) => return Reply::err(409, "stale revision"),
                        Err(_) => return Reply::err(503, "catalog"),
                    };
                    if old.pubkey != s.author {
                        return Reply::err(403, "owner");
                    }
                    let Ok(old_v) = validate_received_json(&old.as_json(), now) else {
                        return Reply::err(503, "catalog");
                    };
                    if e.created_at <= old.created_at
                        || e.created_at.as_secs() > now.saturating_add(300)
                    {
                        return Reply::err(409, "revision time");
                    }
                    if r.url() == "/api/edit" {
                        let Ok(new) = validate_received_json(raw, now) else {
                            return Reply::err(422, "listing");
                        };
                        if new.identifier() != old_v.identifier()
                            || e.tags.iter().any(|t| {
                                t.as_slice().first().is_some_and(|s| s == "status")
                                    && t.as_slice().get(1).is_some_and(|s| s != "active")
                            })
                        {
                            return Reply::err(422, "revision profile");
                        }
                        if let Err(code) = self.persist_gallery(&s, new.photos(), old_v.photos()) {
                            return Reply::err(code, "photo unavailable or not owned");
                        }
                    } else {
                        let address = format!("30402:{}:{}", s.author.to_hex(), old_v.identifier());
                        if e.kind.as_u16() != 5
                            || !e.content.is_empty()
                            || e.tags.len() != 1
                            || !e
                                .tags
                                .iter()
                                .all(|t| t.as_slice() == ["a", address.as_str()])
                        {
                            return Reply::err(422, "deletion profile");
                        }
                    }
                    return match self.db.ingest(raw, now) {
                        Ok(outcome @ (StoreOutcome::Replaced | StoreOutcome::DeletionRecorded)) => {
                            Reply::json(
                                200,
                                json!({"event":e.id.to_hex(),"outcome":format!("{outcome:?}")}),
                            )
                        }
                        Ok(_) => Reply::err(409, "stale revision"),
                        Err(_) => Reply::err(422, "store"),
                    };
                }
                let Some(raw) = v
                    .get("event")
                    .and_then(Value::as_str)
                    .filter(|_| v.as_object().is_some_and(|o| o.len() == 2))
                else {
                    return Reply::err(400, "event");
                };
                let Ok(e) = validate_received_json(raw, now) else {
                    return Reply::err(422, "listing");
                };
                if e.event().pubkey != s.author
                    || e.event().tags.iter().any(|t| {
                        t.as_slice().first().is_some_and(|s| s == "status")
                            && t.as_slice().get(1).is_some_and(|s| s != "active")
                    })
                {
                    return Reply::err(403, "author or photos");
                }
                let mut existing = Vec::new();
                match self.db.active_by_address(s.author, e.identifier()) {
                    Ok(Some(old)) if old.id != e.event().id => {
                        return Reply::err(409, "use edit with current revision")
                    }
                    Ok(Some(old)) => {
                        let Ok(v) = validate_received_json(&old.as_json(), now) else {
                            return Reply::err(503, "catalog");
                        };
                        existing = v.photos().to_vec();
                    }
                    Ok(None) => {}
                    Err(_) => return Reply::err(503, "catalog"),
                }
                match self.db.public_snapshot() {
                    Ok(events) if events.len() < 128 => {}
                    _ => return Reply::err(429, "lab catalog limit"),
                }
                if let Err(code) = self.persist_gallery(&s, e.photos(), &existing) {
                    return Reply::err(code, "photo unavailable or not owned");
                }
                match self.db.ingest(raw, now) {
                    Ok(StoreOutcome::Stale | StoreOutcome::Deleted) => {
                        Reply::err(409, "obsolete event")
                    }
                    Ok(outcome) => Reply::json(
                        200,
                        json!({"event":e.event().id.to_hex(),"outcome":format!("{outcome:?}")}),
                    ),
                    Err(_) => Reply::err(422, "store"),
                }
            }
            _ => Reply::err(404, "route"),
        }
    }
}
fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let [root, port] = args.as_slice() else {
        return Err("usage: web_identity ROOT PORT".into());
    };
    let root = Path::new(root);
    let port: u16 = port.parse()?;
    if port == 0 || !root.join("web-identity-lab").is_file() {
        return Err("dedicated lab marker required".into());
    }
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(root.join("web-identity.lock"))?;
    lock.try_lock()?;
    let mut lab = Lab {
        auth: PortableAuth::new(),
        sessions: HashMap::new(),
        bindings: HashMap::new(),
        db: PersistentCatalog::open(root.join("web-identity.db"))?,
        media: MirroredMedia::open(root.join("media-a"), root.join("media-b"))?,
        root: root.to_path_buf(),
        pending: HashMap::new(),
        uploads: 0,
    };
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let host = addr.to_string();
    let server = Server::http(addr)?;
    let start = Instant::now();
    let epoch = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
    println!("PeopleMarket isolated web identity: http://{host}/");
    loop {
        let mut req = server.recv()?;
        let reply = lab.handle(
            &mut req,
            &host,
            epoch.saturating_add(start.elapsed().as_secs()),
        );
        let mut r = Response::from_data(reply.body).with_status_code(StatusCode(reply.status));
        for (n,v) in [("Content-Type",reply.kind),("Cache-Control","no-store"),("X-Content-Type-Options","nosniff"),("X-Frame-Options","DENY"),("Referrer-Policy","same-origin"),("Content-Security-Policy","default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self'; connect-src 'self'; base-uri 'none'; frame-ancestors 'none'; form-action 'none'")]{r.add_header(Header::from_bytes(n.as_bytes(),v.as_bytes()).map_err(|_|"header")?);}
        for c in reply.cookies {
            r.add_header(Header::from_bytes("Set-Cookie", c).map_err(|_| "cookie")?);
        }
        if let Err(e) = req.respond(r) {
            eprintln!("response error: {e}");
        }
    }
}
