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
    fn parse(path: &Path, authors: &HashSet<PublicKey>) -> Result<Self> {
        let v: Value = serde_json::from_slice(&read(path, MAX_FILE)?)?;
        let o = v
            .as_object()
            .filter(|o| o.len() == 3)
            .ok_or("bundle object")?;
        if o.get("version").and_then(Value::as_u64) != Some(1) {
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
            .filter(|b| b.len() == refs.len())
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
        Ok(Self { events, blobs })
    }
    fn value(&self) -> Value {
        let blobs: serde_json::Map<String, Value> = self
            .blobs
            .iter()
            .map(|(id, b)| (id.as_str().to_owned(), json!(STANDARD.encode(b))))
            .collect();
        json!({"version":1,"events":self.events,"blobs":blobs})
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
fn run(mode: &str, root: &Path, path: Option<&Path>) -> Result<()> {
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
            let bundle = Bundle::parse(path.ok_or("bundle path")?, &allow)?;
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
        "--export" => {
            let events = db
                .snapshot()?
                .iter()
                .map(Event::as_json)
                .collect::<Vec<_>>();
            let refs = Bundle::refs(&events, &allow)?;
            let mut blobs = HashMap::new();
            let mut total = 0usize;
            for id in refs {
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
                &Bundle { events, blobs }.value(),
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
fn main() -> Result<()> {
    let a: Vec<_> = std::env::args().skip(1).collect();
    match a.as_slice(){
        [mode,out,del,title] if mode=="--fixture"=>fixture(Path::new(out),Path::new(del),title),
        [mode,root,path] if mode=="--import"||mode=="--export"=>run(mode,Path::new(root),Some(Path::new(path))),
        [mode,root] if mode=="--status"=>run(mode,Path::new(root),None),
        _=>Err("usage: federation_bundle --fixture OUT DELETE TITLE | --import ROOT FILE | --export ROOT FILE | --status ROOT".into()),
    }
}
