//! Separate loopback-only portable identity laboratory. Never mount a live database.
use nostr::prelude::*;
use peoplemarket_core::{
    validate_received_json, AuthChallenge, ListingDraft, PersistentCatalog, PortableAuth,
};
use serde_json::{json, Value};
use std::{
    error::Error,
    io::{self, BufRead, Read, Write},
    net::SocketAddr,
    path::Path,
    time::{Instant, SystemTime, UNIX_EPOCH},
};
use tiny_http::{Header, Method, Request, Response, Server, StatusCode};
type Result<T> = std::result::Result<T, Box<dyn Error + Send + Sync>>;
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
fn challenge_json(c: &AuthChallenge) -> Value {
    json!({"audience":c.audience,"nonce":c.nonce,"author":c.author.to_hex(),"target":c.target.map(|id|id.to_hex()),"issued":c.issued,"expires":c.expires})
}
fn str_field<'a>(v: &'a Value, k: &str) -> Result<&'a str> {
    v.get(k)
        .and_then(Value::as_str)
        .ok_or("missing string".into())
}
fn target(v: &Value) -> Result<Option<EventId>> {
    match v.get("target") {
        Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => {
            let id = EventId::from_hex(s)?;
            if id.to_hex() != *s {
                return Err("noncanonical target".into());
            }
            Ok(Some(id))
        }
        _ => Err("missing target".into()),
    }
}
fn pubkey(v: &Value) -> Result<PublicKey> {
    let s = str_field(v, "author")?;
    let k = PublicKey::parse(s)?;
    if k.to_hex() != s {
        return Err("noncanonical public key".into());
    }
    Ok(k)
}
fn parse_challenge(v: &Value) -> Result<AuthChallenge> {
    if v.as_object().is_none_or(|o| o.len() != 6) {
        return Err("invalid challenge".into());
    }
    Ok(AuthChallenge {
        audience: str_field(v, "audience")?.into(),
        nonce: str_field(v, "nonce")?.into(),
        author: pubkey(v)?,
        target: target(v)?,
        issued: v.get("issued").and_then(Value::as_u64).ok_or("issued")?,
        expires: v.get("expires").and_then(Value::as_u64).ok_or("expires")?,
    })
}
fn header<'a>(req: &'a Request, name: &'static str) -> Option<&'a str> {
    let mut it = req.headers().iter().filter(|h| h.field.equiv(name));
    let a = it.next()?;
    if it.next().is_some() {
        None
    } else {
        Some(a.value.as_str())
    }
}
fn body(req: &mut Request) -> Result<Value> {
    if header(req, "Content-Type") != Some("application/json") {
        return Err("content type".into());
    }
    let n = header(req, "Content-Length")
        .and_then(|v| v.parse::<usize>().ok())
        .filter(|n| *n > 0 && *n <= 150000)
        .ok_or("body size")?;
    if req.body_length() != Some(n) {
        return Err("body length".into());
    }
    let mut b = Vec::new();
    req.as_reader().take(150001).read_to_end(&mut b)?;
    if b.len() != n {
        return Err("body length".into());
    }
    Ok(serde_json::from_slice(&b)?)
}
fn handle(
    req: &mut Request,
    host: &str,
    auth: &mut PortableAuth,
    db: &mut PersistentCatalog,
    clock: u64,
) -> (u16, Value) {
    let err = |status, code| (status, json!({"error":code}));
    if header(req, "Host") != Some(host) {
        return err(400, "host");
    }
    if req.method() == &Method::Get && req.url() == "/active" {
        return match db.public_snapshot() {
            Ok(v) => (
                200,
                json!({"events":v.iter().map(Event::as_json).collect::<Vec<_>>()}),
            ),
            Err(_) => err(503, "catalog"),
        };
    }
    if req.method() != &Method::Post {
        return err(405, "method");
    }
    if req
        .headers()
        .iter()
        .any(|h| h.field.equiv("Origin") || h.field.equiv("Sec-Fetch-Site"))
    {
        return err(403, "browser");
    }
    let Ok(v) = body(req) else {
        return err(400, "body");
    };
    match req.url() {
        "/challenge" => {
            if v.as_object().is_none_or(|o| o.len() != 2) {
                return err(400, "shape");
            }
            let (Ok(k), Ok(t)) = (pubkey(&v), target(&v)) else {
                return err(400, "challenge");
            };
            match auth.issue(k, t, clock) {
                Ok(c) => (200, challenge_json(&c)),
                Err(_) => err(429, "limit"),
            }
        }
        "/prove" => {
            if v.as_object().is_none_or(|o| o.len() != 2) {
                return err(400, "shape");
            }
            let Ok(proof) = str_field(&v, "proof") else {
                return err(400, "proof");
            };
            let listing = match v.get("listing") {
                Some(Value::Null) => None,
                Some(Value::String(s)) => match validate_received_json(s, clock) {
                    Ok(e) if e.photos().is_empty() => Some(e),
                    _ => return err(422, "listing"),
                },
                _ => return err(400, "listing"),
            };
            let Ok((author, target)) = auth.consume(proof, clock) else {
                return err(403, "authorization");
            };
            match (target, listing) {
                (None, None) => (200, json!({"author":author.to_hex(),"scope":"login"})),
                (Some(id), Some(e)) if e.event().id == id && e.event().pubkey == author => {
                    match db.ingest(&e.event().as_json(), clock) {
                        Ok(_) => (
                            200,
                            json!({"author":author.to_hex(),"scope":"publish","event":id.to_hex()}),
                        ),
                        Err(_) => err(422, "store"),
                    }
                }
                _ => err(403, "scope"),
            }
        }
        _ => err(404, "route"),
    }
}
fn serve(root: &Path, port: u16) -> Result<()> {
    if port == 0 || !root.join("portable-identity-lab").is_file() {
        return Err("dedicated lab marker and nonzero port required".into());
    }
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(root.join("identity.lock"))?;
    lock.try_lock()?;
    let mut db = PersistentCatalog::open(root.join("identity.db"))?;
    let mut auth = PortableAuth::new();
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let host = addr.to_string();
    let server = Server::http(addr)?;
    let start = Instant::now();
    let epoch = now();
    loop {
        let mut req = server.recv()?;
        let (status, v) = handle(
            &mut req,
            &host,
            &mut auth,
            &mut db,
            epoch.saturating_add(start.elapsed().as_secs()),
        );
        let body = v.to_string();
        let (status, body) = if body.len() > 16 * 1024 * 1024 {
            (503, "{\"error\":\"response_limit\"}".into())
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
fn read_password(reader: &mut impl BufRead) -> Result<zeroize::Zeroizing<String>> {
    let mut password = zeroize::Zeroizing::new(String::new());
    reader.take(259).read_line(&mut password)?;
    if !password.ends_with('\n') {
        return Err("bounded password line required".into());
    }
    let length = password.trim_end_matches(['\r', '\n']).len();
    password.truncate(length);
    Ok(password)
}
fn client(vault: Option<&Path>, create: bool) -> Result<()> {
    use std::io::IsTerminal;
    let input = io::stdin();
    let mut reader = input.lock();
    let keys = if let Some(path) = vault {
        if input.is_terminal() {
            return Err("test-only client requires private stdin pipe, no interactive echo".into());
        }
        let password = read_password(&mut reader)?;
        if create {
            let keys = peoplemarket_core::create_client_vault(path, &password)?;
            println!("{}", json!({"author":keys.public_key().to_hex()}));
            return Ok(());
        }
        peoplemarket_core::unlock_client_vault(path, &password)?
    } else {
        Keys::generate()
    };
    // One synthetic identity held only in this client process. No secret output or files.

    let draft = ListingDraft {
        id: "portable-synthetic".into(),
        title: "Portable synthetic test".into(),
        description: "Not for sale".into(),
        city: "Test city".into(),
        price: 100,
        currency: "RUB".into(),
    };
    let listing = draft.sign(&keys).map_err(|e| e.to_string())?;
    println!(
        "{}",
        json!({"author":keys.public_key().to_hex(),"listing":listing.as_json()})
    );
    io::stdout().flush()?;
    for line in reader.lines() {
        let line = line?;
        if line.len() > 8192 {
            return Err("input limit".into());
        }
        let v: Value = serde_json::from_str(&line)?;
        if v.get("fixture_lifecycle").and_then(Value::as_bool) == Some(true) && vault.is_none() {
            let at = listing.created_at.as_secs() + 1;
            let tags = listing
                .tags
                .iter()
                .map(|t| {
                    if t.as_slice().first().is_some_and(|s| s == "title") {
                        Tag::parse(["title", "Synthetic revised listing"]).unwrap()
                    } else {
                        t.clone()
                    }
                })
                .collect::<Vec<_>>();
            let edit = EventBuilder::new(Kind::from(30402u16), listing.content.clone())
                .tags(tags)
                .custom_created_at(Timestamp::from_secs(at))
                .finalize(&keys)?;
            let address = format!("30402:{}:portable-synthetic", keys.public_key().to_hex());
            let deletion = EventBuilder::new(Kind::from(5u16), "")
                .tags([Tag::parse(["a", address.as_str()])?])
                .custom_created_at(Timestamp::from_secs(at + 1))
                .finalize(&keys)?;
            println!(
                "{}",
                json!({"edit":edit.as_json(),"deletion":deletion.as_json()})
            );
            io::stdout().flush()?;
            continue;
        }
        if let Some(pairs) = v
            .get("fixture_photos")
            .and_then(Value::as_array)
            .filter(|_| vault.is_none())
        {
            if pairs.len() > 8 {
                return Err("fixture limit".into());
            }
            let mut tags = vec![
                Tag::parse(["d", "photo-synthetic"])?,
                Tag::parse(["title", "Synthetic photo listing"])?,
                Tag::parse(["location", "Test city"])?,
                Tag::parse(["price", "100", "RUB"])?,
                Tag::parse(["status", "active"])?,
            ];
            for pair in pairs {
                let p = pair.as_array().filter(|p| p.len() == 2).ok_or("pair")?;
                let a = p[0].as_str().ok_or("main")?;
                let b = p[1].as_str().ok_or("thumb")?;
                peoplemarket_core::BlobId::parse(a)?;
                peoplemarket_core::BlobId::parse(b)?;
                tags.push(Tag::parse(["pm-photo", a, b])?);
            }
            let at = now();
            let e = EventBuilder::new(Kind::from(30402u16), "Synthetic image fixture")
                .tags(tags.clone())
                .custom_created_at(Timestamp::from_secs(at))
                .finalize(&keys)?;
            let edit = EventBuilder::new(Kind::from(30402u16), "Edited synthetic image fixture")
                .tags(tags)
                .custom_created_at(Timestamp::from_secs(at + 1))
                .finalize(&keys)?;
            let address = format!("30402:{}:photo-synthetic", keys.public_key().to_hex());
            let deletion = EventBuilder::new(Kind::from(5u16), "")
                .tags([Tag::parse(["a", address.as_str()])?])
                .custom_created_at(Timestamp::from_secs(at + 2))
                .finalize(&keys)?;
            println!(
                "{}",
                json!({"event":e.as_json(),"edit":edit.as_json(),"deletion":deletion.as_json()})
            );
            io::stdout().flush()?;
            continue;
        }
        let c = parse_challenge(&v)?;
        if c.target.is_some_and(|id| id != listing.id) {
            return Err("unexpected target".into());
        }
        let proof = c.sign(&keys, now())?;
        println!("{}", json!({"proof":proof.as_json()}));
        io::stdout().flush()?;
    }
    Ok(())
}
fn main() -> Result<()> {
    let a: Vec<_> = std::env::args().skip(1).collect();
    match a.as_slice() {
        [mode, root, port] if mode == "--serve" => serve(Path::new(root), port.parse()?),
        [mode] if mode == "--client" => client(None,false),
        [mode,path] if mode=="--create-vault"=>client(Some(Path::new(path)),true),
        [mode,path] if mode=="--client-vault"=>client(Some(Path::new(path)),false),
        _ => Err("usage: portable_identity --serve ROOT PORT | --client | --create-vault PATH | --client-vault PATH".into()),
    }
}
