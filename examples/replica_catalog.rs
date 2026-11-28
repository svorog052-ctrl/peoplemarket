//! Read-only private replica of a complete trusted-operator view, not a peer-to-peer relay.
use peoplemarket_core::{
    validate_received_json, ApprovedPhotos, BlobId, CatalogWeb, MirroredMedia, PersistentCatalog,
    PhotoRef, StoreOutcome, WebResponse,
};
use serde_json::Value;
use std::{
    collections::HashSet,
    error::Error,
    fs,
    io::Read,
    net::SocketAddr,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
use tiny_http::{Header, Method, Response, Server, StatusCode};
type Result<T> = std::result::Result<T, Box<dyn Error + Send + Sync>>;
const MAX_SNAPSHOT: usize = 16 * 1024 * 1024;
const MAX_MEDIA: u64 = 256 * 1024 * 1024;
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
struct Replica {
    db: PersistentCatalog,
    media: MirroredMedia,
    approved: ApprovedPhotos,
    created: u64,
    count: usize,
    blobs: usize,
}
fn object(v: &Value, len: usize) -> Result<&serde_json::Map<String, Value>> {
    v.as_object()
        .filter(|o| o.len() == len)
        .ok_or("invalid object".into())
}
fn hex(s: &str, n: usize) -> bool {
    s.len() == n
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
impl Replica {
    fn load(root: &Path) -> Result<Self> {
        let mut bytes = Vec::new();
        fs::File::open(root.join("snapshot.json"))?
            .take((MAX_SNAPSHOT + 1) as u64)
            .read_to_end(&mut bytes)?;
        if bytes.len() > MAX_SNAPSHOT {
            return Err("snapshot too large".into());
        }
        let value: Value = serde_json::from_slice(&bytes)?;
        let o = object(&value, 3)?;
        if o.get("version").and_then(Value::as_u64) != Some(1) {
            return Err("unsupported snapshot".into());
        }
        let created = o
            .get("created_at")
            .and_then(Value::as_u64)
            .filter(|v| *v > 0 && *v <= now().saturating_add(300))
            .ok_or("invalid creation time")?;
        let listings = o
            .get("listings")
            .and_then(Value::as_array)
            .filter(|v| v.len() <= 1024)
            .ok_or("invalid listings")?;
        let mut db = PersistentCatalog::open_in_memory()?;
        let media = MirroredMedia::open(root.join("a"), root.join("b"))?;
        let mut approved = ApprovedPhotos::default();
        let mut seen = HashSet::new();
        let mut blobs = HashSet::new();
        let mut total = 0u64;
        for listing in listings {
            let l = object(listing, 2)?;
            let raw = l
                .get("event")
                .and_then(Value::as_str)
                .ok_or("missing event")?;
            let v = validate_received_json(raw, now())?;
            let e = v.event();
            if e.tags.iter().any(|t| {
                t.as_slice().first().is_some_and(|s| s == "status")
                    && t.as_slice().get(1).is_some_and(|s| s != "active")
            }) {
                return Err("inactive listing".into());
            }
            if !seen.insert((e.pubkey, v.identifier().to_owned()))
                || db.ingest(raw, now())? != StoreOutcome::Added
            {
                return Err("duplicate listing".into());
            }
            let photos = l
                .get("photos")
                .and_then(Value::as_array)
                .filter(|p| p.len() <= 8)
                .ok_or("invalid photos")?;
            let mut pairs = HashSet::new();
            for pair in photos {
                let p = pair
                    .as_array()
                    .filter(|p| p.len() == 2)
                    .ok_or("invalid photo pair")?;
                let main = BlobId::parse(p[0].as_str().ok_or("invalid main")?)?;
                let thumbnail = BlobId::parse(p[1].as_str().ok_or("invalid thumbnail")?)?;
                if !v
                    .photos()
                    .iter()
                    .any(|x| x.main == main && x.thumbnail == thumbnail)
                    || !pairs.insert((main.clone(), thumbnail.clone()))
                {
                    return Err("unsigned or duplicate photo".into());
                }
                for id in [&main, &thumbnail] {
                    if blobs.insert(id.clone()) {
                        let size = fs::metadata(root.join("a").join(id.as_str()))?.len();
                        total = total.checked_add(size).ok_or("media limit")?;
                        if total > MAX_MEDIA {
                            return Err("media limit".into());
                        }
                        media.verify_replica_jpeg(id)?;
                    }
                }
                approved.restore_approval(PhotoRef { main, thumbnail });
            }
        }
        Ok(Self {
            db,
            media,
            approved,
            created,
            count: listings.len(),
            blobs: blobs.len(),
        })
    }
    fn get(&self, path: &str, root: &Path, generation: &str) -> WebResponse {
        let status = fs::read(root.join("sync-status.json"))
            .ok()
            .filter(|v| v.len() <= 4096)
            .and_then(|v| serde_json::from_slice::<Value>(&v).ok());
        let matched = status
            .as_ref()
            .filter(|s| s.get("generation").and_then(Value::as_str) == Some(generation));
        let success = matched
            .and_then(|s| s.get("last_success"))
            .and_then(Value::as_u64)
            .filter(|v| *v <= now())
            .unwrap_or(self.created.min(now()));
        let age = now().saturating_sub(success);
        let fresh =
            matched.and_then(|s| s.get("ok")).and_then(Value::as_bool) == Some(true) && age <= 900;
        if path == "/healthz" {
            return WebResponse{status:200,content_type:"application/json",body:serde_json::json!({"generation":generation,"listings":self.count,"blobs":self.blobs,"last_success":success,"age_seconds":age,"fresh":fresh}).to_string().into_bytes()};
        }
        let mut r = CatalogWeb::new(&self.db, &self.media, &self.approved).get(path);
        if r.content_type.starts_with("text/html") {
            let h = String::from_utf8_lossy(&r.body);
            let banner=format!("<div class=\"notice\">Резервная копия каталога. Только чтение. {} Последняя успешная проверка: {} мин. назад. Не совершайте сделки по резервной копии.</div>",if fresh{"Синхронизация подтверждена."}else{"Свежесть данных не подтверждена."},age/60);
            r.body = h.replace("<main>", &format!("<main>{banner}")).into_bytes();
        }
        r
    }
}
fn generation(root: &Path) -> Result<(String, PathBuf)> {
    let id = fs::read_to_string(root.join("current"))?;
    let id = id.trim();
    if !hex(id, 32) {
        return Err("invalid generation pointer".into());
    }
    Ok((id.into(), root.join("generations").join(id)))
}
fn error(status: u16, text: &str) -> WebResponse {
    WebResponse {
        status,
        content_type: "text/plain; charset=utf-8",
        body: text.as_bytes().to_vec(),
    }
}
fn serve(root: &Path, port: u16) -> Result<()> {
    if port == 0 {
        return Err("invalid port".into());
    }
    let (mut current, path) = generation(root)?;
    let mut replica = Replica::load(&path)?;
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let host = addr.to_string();
    let server = Server::http(addr)?;
    println!("PeopleMarket read-only replica: http://{host}/");
    loop {
        let req = server.recv()?;
        let hosts: Vec<_> = req
            .headers()
            .iter()
            .filter(|h| h.field.equiv("Host"))
            .collect();
        let response = if hosts.len() != 1 || hosts[0].value.as_str() != host {
            error(400, "Invalid Host")
        } else if req.method() != &Method::Get {
            error(405, "GET only")
        } else {
            if let Ok((id, path)) = generation(root) {
                if id != current {
                    match Replica::load(&path) {
                        Ok(next) => {
                            replica = next;
                            current = id;
                        }
                        Err(_) => {
                            eprintln!("New generation invalid; retaining last verified view.");
                        }
                    }
                }
            }
            replica.get(req.url(), root, &current)
        };
        let mut r =
            Response::from_data(response.body).with_status_code(StatusCode(response.status));
        for (n,v) in [("Content-Type",response.content_type),("Cache-Control","no-store"),("X-Content-Type-Options","nosniff"),("X-Frame-Options","DENY"),("Referrer-Policy","no-referrer"),("Content-Security-Policy","default-src 'none'; style-src 'self'; img-src 'self'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'")]{r.add_header(Header::from_bytes(n.as_bytes(),v.as_bytes()).map_err(|_|"header")?);}
        if let Err(e) = req.respond(r) {
            eprintln!("response error: {e}");
        }
    }
}
fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [mode, root] if mode == "--check" => {
            let replica = Replica::load(Path::new(root))?;
            println!(
                "REPLICA_VALID listings={} blobs={}",
                replica.count, replica.blobs
            );
            Ok(())
        }
        [mode, root, port] if mode == "--serve" => serve(Path::new(root), port.parse()?),
        _ => Err("usage: replica_catalog --check GENERATION | --serve ROOT PORT".into()),
    }
}
