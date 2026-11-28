//! R3D offline authenticated-transport bundle lab. No production data.
use base64::{engine::general_purpose::STANDARD, Engine};
use image::{DynamicImage, ImageFormat, Rgb, RgbImage};
use nostr::prelude::*;
use peoplemarket_core::{
    prepare_photo, validate_received_json, BlobId, FederationCatalog, ListingDraft, MirroredMedia,
};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    error::Error,
    fs,
    io::{Cursor, Read, Write},
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};
type Result<T> = std::result::Result<T, Box<dyn Error + Send + Sync>>;
const MAX_FILE: usize = 48 * 1024 * 1024;
const MAX_MEDIA: usize = 24 * 1024 * 1024;
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
fn read(path: &Path, limit: usize) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take((limit + 1) as u64)
        .read_to_end(&mut bytes)?;
    if bytes.len() > limit {
        return Err("file limit".into());
    }
    Ok(bytes)
}
fn write(path: &Path, value: &Value) -> Result<()> {
    let bytes = serde_json::to_vec(value)?;
    if bytes.len() > MAX_FILE {
        return Err("bundle limit".into());
    }
    let mut f = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(path)?;
    f.write_all(&bytes)?;
    f.sync_all()?;
    Ok(())
}
struct Bundle {
    events: Vec<String>,
    blobs: HashMap<BlobId, Vec<u8>>,
}
impl Bundle {
    fn refs(events: &[String], authors: &HashSet<PublicKey>) -> Result<HashSet<BlobId>> {
        let mut refs = HashSet::new();
        let mut ids = HashSet::new();
        let mut size = 0usize;
        if events.len() > 1024 {
            return Err("event count".into());
        }
        for raw in events {
            size = size.checked_add(raw.len()).ok_or("event size")?;
            if raw.len() > 65536 || size > 8 * 1024 * 1024 {
                return Err("event size".into());
            }
            let e = Event::from_json(raw)?;
            e.verify()?;
            if !authors.contains(&e.pubkey)
                || !ids.insert(e.id)
                || e.created_at.as_secs() > now().saturating_add(300)
            {
                return Err("unapproved, duplicate or future event".into());
            }
            match e.kind.as_u16() {
                30402 => {
                    for p in validate_received_json(raw, now())?.photos() {
                        refs.insert(p.main.clone());
                        refs.insert(p.thumbnail.clone());
                    }
                }
                5 => {
                    if !e.content.is_empty()
                        || e.tags.len() != 1
                        || !e.tags.iter().all(|t| {
                            let p = t.as_slice();
                            p.len() == 2
                                && p[0] == "a"
                                && p[1].starts_with(&format!("30402:{}:", e.pubkey.to_hex()))
                        })
                    {
                        return Err("invalid deletion profile".into());
                    }
                }
                _ => return Err("unsupported event".into()),
            }
        }
        Ok(refs)
    }
    fn parse(path: &Path, authors: &HashSet<PublicKey>, media: &MirroredMedia) -> Result<Self> {
        let v: Value = serde_json::from_slice(&read(path, MAX_FILE)?)?;
        let o = v
            .as_object()
            .filter(|o| o.len() == 3)
            .ok_or("bundle object")?;
        let version = o
            .get("version")
            .and_then(Value::as_u64)
            .ok_or("bundle version")?;
        if !matches!(version, 1 | 2) {
            return Err("bundle version".into());
        }
        let events = o
            .get("events")
            .and_then(Value::as_array)
            .filter(|a| a.len() <= 1024)
            .ok_or("events")?
            .iter()
            .map(|v| v.as_str().map(str::to_owned).ok_or("event string"))
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let refs = Self::refs(&events, authors)?;
        let entries = o
            .get("blobs")
            .and_then(Value::as_object)
            .filter(|b| {
                if version == 1 {
                    b.len() == refs.len()
                } else {
                    b.len() <= refs.len()
                }
            })
            .ok_or("blob set")?;
        let mut blobs = HashMap::new();
        let mut total = 0usize;
        for (hash, v) in entries {
            let id = BlobId::parse(hash)?;
            if !refs.contains(&id) {
                return Err("unreferenced blob".into());
            }
            let s = v
                .as_str()
                .filter(|s| s.len() <= 11_184_812)
                .ok_or("blob size")?;
            let data = STANDARD.decode(s)?;
            total = total.checked_add(data.len()).ok_or("media budget")?;
            if total > MAX_MEDIA {
                return Err("media budget".into());
            }
            MirroredMedia::validate_federated_jpeg(&id, &data)?;
            blobs.insert(id, data);
        }
        for id in refs {
            if !blobs.contains_key(&id) {
                media.verify_replica_jpeg(&id)?;
            }
        }
        Ok(Self { events, blobs })
    }
    fn value(&self) -> Value {
        self.versioned_value(1)
    }
    fn versioned_value(&self, version: u64) -> Value {
        let blobs: serde_json::Map<String, Value> = self
            .blobs
            .iter()
            .map(|(id, b)| (id.as_str().to_owned(), json!(STANDARD.encode(b))))
            .collect();
        json!({"version":version,"events":self.events,"blobs":blobs})
    }
}
fn fixture(out: &Path, delete_out: &Path, title: &str) -> Result<()> {
    if !matches!(
        title,
        "DOM synthetic" | "Samsung synthetic" | "Local synthetic"
    ) {
        return Err("synthetic labels only".into());
    }
    let keys = Keys::generate();
    let mut bytes = Cursor::new(Vec::new());
    let color = if title == "Samsung synthetic" {
        [90, 140, 80]
    } else {
        [20, 110, 150]
    };
    let im = RgbImage::from_fn(640, 480, |x, y| {
        Rgb(if (x / 80 + y / 80) % 2 == 0 {
            color
        } else {
            [230, 235, 240]
        })
    });
    DynamicImage::ImageRgb8(im).write_to(&mut bytes, ImageFormat::Png)?;
    let p = prepare_photo(&bytes.into_inner())?;
    let draft = ListingDraft {
        id: "synthetic".into(),
        title: title.into(),
        description: "R3D synthetic fixture, not for sale".into(),
        city: "Test city".into(),
        price: 100,
        currency: "RUB".into(),
    };
    let e = draft
        .sign_with_photos(&keys, std::slice::from_ref(p.manifest()))
        .map_err(|e| e.to_string())?;
    let mut blobs = HashMap::new();
    blobs.insert(p.manifest().main.clone(), p.main_bytes().to_vec());
    blobs.insert(p.manifest().thumbnail.clone(), p.thumbnail_bytes().to_vec());
    write(
        out,
        &Bundle {
            events: vec![e.as_json()],
            blobs,
        }
        .value(),
    )?;
    let address = format!("30402:{}:synthetic", keys.public_key().to_hex());
    let deletion = EventBuilder::new(Kind::from(5u16), "")
        .tags([Tag::parse(["a", address.as_str()])?])
        .custom_created_at(Timestamp::from_secs(e.created_at.as_secs() + 1))
        .finalize(&keys)?;
    write(
        delete_out,
        &Bundle {
            events: vec![deletion.as_json()],
            blobs: HashMap::new(),
        }
        .value(),
    )?;
    println!("{}", keys.public_key().to_hex());
    Ok(())
}
fn check_quota(root: &Path, blobs: &HashMap<BlobId, Vec<u8>>) -> Result<()> {
    for name in ["a", "b"] {
        let dir = root.join(name);
        let mut total = 0u64;
        let mut existing = HashSet::new();
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let id = BlobId::parse(entry.file_name().to_str().ok_or("media filename")?)?;
            let m = fs::symlink_metadata(entry.path())?;
            if !m.file_type().is_file() {
                return Err("unexpected media path".into());
            }
            total = total.checked_add(m.len()).ok_or("media quota")?;
            existing.insert(id);
        }
        for (id, b) in blobs {
            if !existing.contains(id) {
                total = total.checked_add(b.len() as u64).ok_or("media quota")?;
            }
        }
        if total > MAX_MEDIA as u64 {
            return Err("node media quota".into());
        }
    }
    Ok(())
}
const MAX_INVENTORY: usize = 2 * 1024 * 1024;
struct Inventory {
    events: HashSet<String>,
    blobs: HashSet<BlobId>,
}
fn inventory(
    db: &FederationCatalog,
    media: &MirroredMedia,
    allow: &HashSet<PublicKey>,
) -> Result<Value> {
    let all = db.snapshot()?;
    let raw: Vec<_> = all.iter().map(Event::as_json).collect();
    let refs = Bundle::refs(&raw, allow)?;
    let good: HashSet<_> = refs
        .into_iter()
        .filter(|id| media.verify_replica_jpeg(id).is_ok())
        .collect();
    let mut available = Vec::new();
    let mut ids = Vec::new();
    for e in all {
        let id = e.id.to_hex();
        let complete = if e.kind.as_u16() == 30402 {
            validate_received_json(&e.as_json(), now())?
                .photos()
                .iter()
                .all(|p| good.contains(&p.main) && good.contains(&p.thumbnail))
        } else {
            true
        };
        if complete {
            available.push(id.clone());
        }
        ids.push(id);
    }
    let mut blobs: Vec<_> = good.iter().map(|b| b.as_str()).collect();
    blobs.sort_unstable();
    ids.sort_unstable();
    available.sort_unstable();
    let mut authors: Vec<_> = allow.iter().map(PublicKey::to_hex).collect();
    authors.sort_unstable();
    Ok(json!({"version":1,"authors":authors,"events":available,"all_events":ids,"blobs":blobs}))
}
fn parse_inventory(path: &Path, allow: &HashSet<PublicKey>) -> Result<Inventory> {
    let v: Value = serde_json::from_slice(&read(path, MAX_INVENTORY)?)?;
    let o = v
        .as_object()
        .filter(|o| o.len() == 5)
        .ok_or("inventory object")?;
    if o.get("version").and_then(Value::as_u64) != Some(1) {
        return Err("inventory version".into());
    }
    let list = |name: &str, limit: usize| -> Result<Vec<String>> {
        let a = o
            .get(name)
            .and_then(Value::as_array)
            .filter(|a| a.len() <= limit)
            .ok_or("inventory count")?;
        let mut out = Vec::new();
        for v in a {
            let s = v.as_str().ok_or("inventory id")?;
            BlobId::parse(s)?;
            if out.last().is_some_and(|p: &String| p.as_str() >= s) {
                return Err("inventory order or duplicate".into());
            }
            out.push(s.to_owned());
        }
        Ok(out)
    };
    let mut authors: Vec<_> = allow.iter().map(PublicKey::to_hex).collect();
    authors.sort_unstable();
    if list("authors", 32)? != authors {
        return Err("author policy mismatch".into());
    }
    let all: HashSet<_> = list("all_events", 1024)?.into_iter().collect();
    let events: HashSet<_> = list("events", 1024)?.into_iter().collect();
    if !events.is_subset(&all) {
        return Err("inventory inconsistent".into());
    }
    let blobs = list("blobs", 16384)?
        .iter()
        .map(|s| BlobId::parse(s))
        .collect::<std::result::Result<HashSet<_>, _>>()?;
    Ok(Inventory { events, blobs })
}
/// Explicitly initialize a new empty lab with an operator-approved author policy.
/// No auto-discovery, no transfer of account credentials and no overwrite.
fn init_node(root: &Path, policy: &Path) -> Result<()> {
    let raw = read(policy, 4096)?;
    let entries: Vec<String> = serde_json::from_slice(&raw)?;
    let mut keys = HashSet::new();
    if entries.is_empty() || entries.len() > 32 {
        return Err("author policy size".into());
    }
    for entry in &entries {
        BlobId::parse(entry)?;
        let key = PublicKey::parse(entry)?;
        if key.to_hex() != *entry || !keys.insert(key) {
            return Err("duplicate or noncanonical author".into());
        }
    }
    fs::create_dir(root)?;
    write(&root.join("federation-authors.json"), &json!(entries))?;
    println!("NODE_INITIALIZED authors={}", keys.len());
    Ok(())
}
fn run(mode: &str, root: &Path, path: Option<&Path>, peer: Option<&Path>) -> Result<()> {
    let authors: Vec<String> =
        serde_json::from_slice(&read(&root.join("federation-authors.json"), 4096)?)?;
    let allow: HashSet<PublicKey> = authors
        .iter()
        .map(|s| PublicKey::parse(s))
        .collect::<std::result::Result<_, _>>()?;
    if allow.len() != authors.len() || allow.is_empty() || allow.len() > 32 {
        return Err("allowlist".into());
    }
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(root.join("bundle.lock"))?;
    lock.try_lock()?;
    let media = MirroredMedia::open(root.join("a"), root.join("b"))?;
    let mut db = FederationCatalog::open_with_media(
        root.join("bundle.db"),
        allow.clone(),
        MirroredMedia::open(root.join("a"), root.join("b"))?,
    )?;
    match mode {
        "--import" => {
            let bundle = Bundle::parse(path.ok_or("bundle path")?, &allow, &media)?;
            check_quota(root, &bundle.blobs)?;
            // Bytes are verified before staging. Individual event commits remain idempotent.
            for (id, bytes) in &bundle.blobs {
                media.stage_federated_jpeg(id, bytes)?;
            }
            // Validate every event against an isolated empty database before touching real heads.
            let temp = tempfile::tempdir_in(root)?;
            let mut probe = FederationCatalog::open_with_media(
                temp.path().join("probe.db"),
                allow.clone(),
                MirroredMedia::open(root.join("a"), root.join("b"))?,
            )?;
            for raw in &bundle.events {
                probe.ingest(raw, now())?;
            }
            drop(probe);
            for raw in &bundle.events {
                db.ingest(raw, now())?;
            }
            println!(
                "IMPORT_OK events={} blobs={}",
                bundle.events.len(),
                bundle.blobs.len()
            );
        }
        "--inventory" => {
            write(
                path.ok_or("inventory path")?,
                &inventory(&db, &media, &allow)?,
            )?;
        }
        "--export" | "--delta" => {
            let peer = if mode == "--delta" {
                Some(parse_inventory(peer.ok_or("peer inventory")?, &allow)?)
            } else {
                None
            };
            let events = db
                .snapshot()?
                .iter()
                .filter(|e| {
                    peer.as_ref()
                        .is_none_or(|p| !p.events.contains(&e.id.to_hex()))
                })
                .map(Event::as_json)
                .collect::<Vec<_>>();
            let refs = Bundle::refs(&events, &allow)?;
            let mut blobs = HashMap::new();
            let mut total = 0usize;
            for id in refs {
                if peer.as_ref().is_some_and(|p| p.blobs.contains(&id)) {
                    continue;
                }
                media.verify_replica_jpeg(&id)?;
                let bytes = media.fetch(&id)?;
                total += bytes.len();
                if total > MAX_MEDIA {
                    return Err("media limit".into());
                }
                blobs.insert(id, bytes);
            }
            write(
                path.ok_or("bundle path")?,
                &Bundle { events, blobs }.versioned_value(if peer.is_some() { 2 } else { 1 }),
            )?;
        }
        "--status" => {
            let all = db.snapshot()?;
            let events = db.active()?;
            let strings = all.iter().map(Event::as_json).collect::<Vec<_>>();
            let refs = Bundle::refs(&strings, &allow)?;
            for id in &refs {
                media.verify_replica_jpeg(id)?;
            }
            println!(
                "{}",
                json!({"events":all.len(),"active":events.iter().map(|e|e.id.to_hex()).collect::<Vec<_>>(),"blobs":refs.len()})
            );
        }
        _ => return Err("unsupported mode".into()),
    }
    Ok(())
}

// Private HTML projection of locally approved *current* signed revisions.
// Read-only lab. No account data, no approval via HTTP and no relay export.
fn preview_response(
    root: &Path,
    policy: &Path,
    target: &str,
) -> Result<peoplemarket_core::WebResponse> {
    use peoplemarket_core::{ApprovedPhotos, CatalogWeb, PersistentCatalog};
    let raw = read(policy, 72 * 1024)?;
    let v: Value = serde_json::from_slice(&raw)?;
    let o = v
        .as_object()
        .filter(|o| o.len() == 2)
        .ok_or("approval object")?;
    if o.get("version").and_then(Value::as_u64) != Some(1) {
        return Err("approval version".into());
    }
    let list = o
        .get("approved")
        .and_then(Value::as_array)
        .filter(|a| a.len() <= 1024)
        .ok_or("approval count")?;
    let mut ids = HashSet::new();
    for item in list {
        let id = item.as_str().ok_or("approval id")?;
        BlobId::parse(id)?;
        if !ids.insert(id.to_owned()) {
            return Err("duplicate approval".into());
        }
    }
    let authors: Vec<String> =
        serde_json::from_slice(&read(&root.join("federation-authors.json"), 4096)?)?;
    let allow: HashSet<PublicKey> = authors
        .iter()
        .map(|s| PublicKey::parse(s))
        .collect::<std::result::Result<_, _>>()?;
    if allow.is_empty() || allow.len() > 32 || allow.len() != authors.len() {
        return Err("author policy".into());
    }
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(root.join("bundle.lock"))?;
    lock.try_lock()?;
    if !root.join("bundle.db").is_file() {
        return Err("existing isolated bundle database required".into());
    }
    let media = MirroredMedia::open(root.join("a"), root.join("b"))?;
    let db = FederationCatalog::open_with_media(
        root.join("bundle.db"),
        allow,
        MirroredMedia::open(root.join("a"), root.join("b"))?,
    )?;
    let mut view = PersistentCatalog::open_in_memory()?;
    let mut approved = ApprovedPhotos::default();
    for e in db.active()? {
        if !ids.contains(&e.id.to_hex()) {
            continue;
        }
        let raw = e.as_json();
        let v = validate_received_json(&raw, now())?;
        // Never reveal an approved revision with missing or corrupted media.
        for p in v.photos() {
            media.verify_replica_jpeg(&p.main)?;
            media.verify_replica_jpeg(&p.thumbnail)?;
        }
        for p in v.photos() {
            approved.restore_approval(p.clone());
        }
        view.ingest(&raw, now())?;
    }
    let mut reply = CatalogWeb::new(&view, &media, &approved).get(target);
    if reply.content_type.starts_with("text/html") {
        let banner="<div class=\"notice\">Распределённый тестовый каталог · Только локально одобренные версии · Не совершайте сделки.</div>";
        reply.body = String::from_utf8(reply.body)?
            .replace("<main>", &format!("<main>{banner}"))
            .into_bytes();
    }
    Ok(reply)
}
fn preview(root: &Path, policy: &Path, port: u16) -> Result<()> {
    use std::net::SocketAddr;
    use tiny_http::{Header, Method, Response, Server, StatusCode};
    if port == 0 || !root.join("bundle.db").is_file() {
        return Err("existing isolated lab required".into());
    }
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let host = addr.to_string();
    let server = Server::http(addr)?;
    println!("Federated read-only preview: http://{host}/");
    loop {
        let req = server.recv()?;
        let error = |status, text: &str| peoplemarket_core::WebResponse {
            status,
            content_type: "text/plain; charset=utf-8",
            body: text.as_bytes().to_vec(),
        };
        let mut hosts = req.headers().iter().filter(|h| h.field.equiv("Host"));
        let reply =
            if hosts.next().is_none_or(|h| h.value.as_str() != host) || hosts.next().is_some() {
                error(400, "Invalid Host")
            } else if req.method() != &Method::Get {
                error(405, "GET only")
            } else {
                preview_response(root, policy, req.url())
                    .unwrap_or_else(|_| error(503, "Verified catalog unavailable"))
            };
        let mut response =
            Response::from_data(reply.body).with_status_code(StatusCode(reply.status));
        for (n,v) in [("Content-Type",reply.content_type),("Cache-Control","no-store"),("X-Content-Type-Options","nosniff"),("X-Frame-Options","DENY"),("Referrer-Policy","no-referrer"),("Content-Security-Policy","default-src 'none'; style-src 'self'; img-src 'self'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'")]{response.add_header(Header::from_bytes(n.as_bytes(),v.as_bytes()).map_err(|_|"header")?);}
        if let Err(e) = req.respond(response) {
            eprintln!("preview response: {e}");
        }
    }
}

// Operator-approved, offline export from the isolated synthetic web cabinet.
// Never access the live seller database; do not export accounts or sessions.
fn cabinet_export(root: &Path, policy: &Path, out: &Path) -> Result<()> {
    use peoplemarket_core::PersistentCatalog;
    if !root.join("web-identity-lab").is_file()
        || !root.join("web-identity.db").is_file()
        || !root.join("media-a").is_dir()
        || !root.join("media-b").is_dir()
    {
        return Err("existing isolated web cabinet required".into());
    }
    let v: Value = serde_json::from_slice(&read(policy, 144 * 1024)?)?;
    let o = v
        .as_object()
        .filter(|o| o.len() == 4)
        .ok_or("policy shape")?;
    if o.get("version").and_then(Value::as_u64) != Some(1) {
        return Err("policy version".into());
    }
    let list = |name: &str, limit: usize| -> Result<HashSet<String>> {
        let a = o
            .get(name)
            .and_then(Value::as_array)
            .filter(|a| a.len() <= limit)
            .ok_or("policy count")?;
        let mut ids = HashSet::new();
        for v in a {
            let s = v.as_str().ok_or("policy id")?;
            BlobId::parse(s)?;
            if !ids.insert(s.to_owned()) {
                return Err("duplicate policy id".into());
            }
        }
        Ok(ids)
    };
    let allowed = list("authors", 32)?;
    if allowed.is_empty() {
        return Err("empty author policy".into());
    }
    let authors: HashSet<PublicKey> = allowed
        .iter()
        .map(|s| PublicKey::parse(s))
        .collect::<std::result::Result<_, _>>()?;
    let approved = list("approved", 1024)?;
    let deletions = list("deletions", 1024)?;
    if approved.len() + deletions.len() > 1024 || !approved.is_disjoint(&deletions) {
        return Err("invalid selection".into());
    }
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(root.join("web-identity.lock"))?;
    lock.try_lock()?;
    let db = PersistentCatalog::open(root.join("web-identity.db"))?;
    let media = MirroredMedia::open(root.join("media-a"), root.join("media-b"))?;
    let mut events = Vec::new();
    for id in approved {
        let e = db
            .active_by_id(&id)?
            .ok_or("approved revision no longer active")?;
        if !authors.contains(&e.pubkey) {
            return Err("author not approved".into());
        }
        events.push(e.as_json());
    }
    // Exact, explicitly selected signed deletions; never interpret absence as deletion.
    let mut pending = deletions;
    let mut cursor = None;
    for _ in 0..64 {
        if pending.is_empty() {
            break;
        }
        let page = db.export_page(cursor.as_deref(), 100)?;
        if page.is_empty() {
            break;
        }
        let n = page.len();
        for e in page {
            let id = e.id.to_hex();
            cursor = Some(id.clone());
            if pending.remove(&id) {
                if e.kind.as_u16() != 5 || !authors.contains(&e.pubkey) {
                    return Err("invalid deletion selection".into());
                }
                events.push(e.as_json());
            }
        }
        if n < 100 {
            break;
        }
    }
    if !pending.is_empty() {
        return Err("selected deletion unavailable within bound".into());
    }
    events.sort_unstable_by_key(|raw| {
        Event::from_json(raw)
            .map(|e| e.id.to_hex())
            .unwrap_or_default()
    });
    let refs = Bundle::refs(&events, &authors)?;
    let mut blobs = HashMap::new();
    let mut total = 0usize;
    for id in refs {
        media.verify_replica_jpeg(&id)?;
        let bytes = media.fetch(&id)?;
        total = total.checked_add(bytes.len()).ok_or("media limit")?;
        if total > MAX_MEDIA {
            return Err("media limit".into());
        }
        blobs.insert(id, bytes);
    }
    // The usual receiving-node validation still applies.
    write(out, &Bundle { events, blobs }.value())?;
    println!("CABINET_EXPORT_OK");
    Ok(())
}

fn main() -> Result<()> {
    let a: Vec<_> = std::env::args().skip(1).collect();
    match a.as_slice(){
        [mode,out,del,title] if mode=="--fixture"=>fixture(Path::new(out),Path::new(del),title),
        [mode,root,policy] if mode=="--init"=>init_node(Path::new(root),Path::new(policy)),
        [mode,root,path] if matches!(mode.as_str(),"--import"|"--export"|"--inventory")=>run(mode,Path::new(root),Some(Path::new(path)),None),
        [mode,root,policy,out] if mode=="--cabinet-export"=>cabinet_export(Path::new(root),Path::new(policy),Path::new(out)),
        [mode,root,policy,port] if mode=="--preview"=>preview(Path::new(root),Path::new(policy),port.parse()?),
        [mode,root,peer,path] if mode=="--delta"=>run(mode,Path::new(root),Some(Path::new(path)),Some(Path::new(peer))),
        [mode,root] if mode=="--status"=>run(mode,Path::new(root),None,None),
        _=>Err("usage: federation_bundle --fixture OUT DELETE TITLE | --import ROOT FILE | --export ROOT FILE | --init NEW_ROOT APPROVED_POLICY | --inventory ROOT FILE | --delta ROOT PEER_INVENTORY FILE | --preview ROOT APPROVALS PORT | --cabinet-export ROOT POLICY OUT | --status ROOT".into()),
    }
}
