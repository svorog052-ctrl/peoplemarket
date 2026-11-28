use nostr::prelude::*;
use peoplemarket_core::{PersistentCatalog, StoreOutcome};
use std::path::PathBuf;

fn path() -> PathBuf {
    std::env::temp_dir().join(format!(
        "peoplemarket-r1b-{}.db",
        Keys::generate().public_key().to_hex()
    ))
}
fn listing(k: &Keys, d: &str, title: &str, at: u64, status: &str) -> Event {
    let tags = [
        Tag::parse(["d", d]).unwrap(),
        Tag::parse(["title", title]).unwrap(),
        Tag::parse(["location", "Москва"]).unwrap(),
        Tag::parse(["price", "10.50", "EUR"]).unwrap(),
        Tag::parse(["status", status]).unwrap(),
    ];
    EventBuilder::new(Kind::from(30402u16), "Описание товара")
        .tags(tags)
        .custom_created_at(Timestamp::from_secs(at))
        .finalize(k)
        .unwrap()
}
fn deletion(k: &Keys, tag: &[&str], at: u64) -> Event {
    EventBuilder::new(Kind::from(5u16), "")
        .tags([Tag::parse(tag.iter().copied()).unwrap()])
        .custom_created_at(Timestamp::from_secs(at))
        .finalize(k)
        .unwrap()
}
#[test]
fn persists_search_revisions_and_sold_status() {
    let p = path();
    let k = Keys::generate();
    let a = listing(&k, "bike", "Красный велосипед", 1000, "active");
    let b = listing(&k, "bike", "Синий велосипед", 1001, "active");
    let sold = listing(&k, "bike", "Синий велосипед", 1002, "sold");
    {
        let mut s = PersistentCatalog::open(&p).unwrap();
        assert_eq!(s.ingest(&a.as_json(), 1000).unwrap(), StoreOutcome::Added);
        assert_eq!(
            s.ingest(&b.as_json(), 1001).unwrap(),
            StoreOutcome::Replaced
        );
        assert_eq!(s.ingest(&a.as_json(), 1001).unwrap(), StoreOutcome::Stale);
        assert_eq!(
            s.ingest(&b.as_json(), 1001).unwrap(),
            StoreOutcome::Duplicate
        );
        assert_eq!(s.search("ВЕЛОСИПЕД", 20).unwrap().len(), 1);
        assert!(s.search("Красный", 20).unwrap().is_empty());
    }
    {
        let mut s = PersistentCatalog::open(&p).unwrap();
        assert_eq!(s.search("Синий", 20).unwrap()[0].id, b.id);
        s.ingest(&sold.as_json(), 1002).unwrap();
        assert!(s.search("велосипед", 20).unwrap().is_empty());
    }
    std::fs::remove_file(p).unwrap();
}
#[test]
fn author_owned_address_deletion_survives_restart_and_replay() {
    let p = path();
    let k = Keys::generate();
    let other = Keys::generate();
    let a = listing(&k, "bike", "Bike", 1000, "active");
    let address = format!("30402:{}:bike", k.public_key().to_hex());
    let forged = deletion(&other, &["a", &address], 1001);
    let legit = deletion(&k, &["a", &address], 1002);
    {
        let mut s = PersistentCatalog::open(&p).unwrap();
        s.ingest(&a.as_json(), 1000).unwrap();
        assert!(s.ingest(&forged.as_json(), 1001).is_err());
        assert_eq!(s.search("Bike", 20).unwrap().len(), 1);
        s.ingest(&legit.as_json(), 1002).unwrap();
        assert!(s.search("Bike", 20).unwrap().is_empty());
    }
    {
        let mut s = PersistentCatalog::open(&p).unwrap();
        assert_eq!(s.ingest(&a.as_json(), 1002).unwrap(), StoreOutcome::Deleted);
        assert!(s.search("Bike", 20).unwrap().is_empty());
        let newer = listing(&k, "bike", "Bike new", 1003, "active");
        assert!(s.ingest(&newer.as_json(), 1003).is_ok());
        assert_eq!(s.search("Bike", 20).unwrap()[0].id, newer.id);
    }
    std::fs::remove_file(p).unwrap();
}
#[test]
fn exact_deletion_is_author_scoped_and_blocks_late_event() {
    let mut s = PersistentCatalog::open_in_memory().unwrap();
    let k = Keys::generate();
    let other = Keys::generate();
    let a = listing(&k, "bike", "Bike", 1000, "active");
    let id = a.id.to_hex();
    s.ingest(&deletion(&other, &["e", &id], 1001).as_json(), 1001)
        .unwrap();
    s.ingest(&a.as_json(), 1001).unwrap();
    assert_eq!(s.search("Bike", 20).unwrap().len(), 1);
    s.ingest(&deletion(&k, &["e", &id], 1002).as_json(), 1002)
        .unwrap();
    assert!(s.search("Bike", 20).unwrap().is_empty());
    assert_eq!(s.ingest(&a.as_json(), 1002).unwrap(), StoreOutcome::Deleted);
    let mut late = PersistentCatalog::open_in_memory().unwrap();
    late.ingest(&deletion(&k, &["e", &id], 1002).as_json(), 1002)
        .unwrap();
    assert_eq!(
        late.ingest(&a.as_json(), 1002).unwrap(),
        StoreOutcome::Deleted
    );
    assert!(late.search("Bike", 20).unwrap().is_empty());
}
#[test]
fn deletion_signature_time_and_search_bounds() {
    let k = Keys::generate();
    let mut s = PersistentCatalog::open_in_memory().unwrap();
    let a = listing(&k, "bike", "Bike", 1000, "active");
    s.ingest(&a.as_json(), 1000).unwrap();
    let mut d = deletion(&k, &["e", &a.id.to_hex()], 1301);
    assert!(s.ingest(&d.as_json(), 1000).is_err());
    d.content = "tampered".into();
    assert!(s.ingest(&d.as_json(), 1301).is_err());
    assert_eq!(s.search("Bike", 10).unwrap().len(), 1);
    assert!(s.search("Bike", 101).is_err());
    assert!(s.search(" \"", 10).is_err());
}

#[test]
fn signed_export_recovers_three_catalogs_and_address_tombstone() {
    let k = Keys::generate();
    let mut a = PersistentCatalog::open_in_memory().unwrap();
    let mut b = PersistentCatalog::open_in_memory().unwrap();
    let mut c = PersistentCatalog::open_in_memory().unwrap();
    let old = listing(&k, "bike", "Bike", 1000, "active");
    let other = listing(&k, "chair", "Chair", 1001, "active");
    let address = format!("30402:{}:bike", k.public_key().to_hex());
    let del = deletion(&k, &["a", &address], 1002);
    a.ingest(&old.as_json(), 1000).unwrap();
    b.ingest(&old.as_json(), 1000).unwrap();
    a.ingest(&other.as_json(), 1001).unwrap();
    a.ingest(&del.as_json(), 1002).unwrap();
    // Node C missed all earlier traffic; B has a stale copy.
    let mut cursor = None;
    let mut count = 0;
    loop {
        let page = a.export_page(cursor.as_deref(), 1).unwrap();
        if page.is_empty() {
            break;
        }
        assert_eq!(page.len(), 1);
        let e = &page[0];
        e.verify().unwrap();
        b.ingest(&e.as_json(), 1002).unwrap();
        c.ingest(&e.as_json(), 1002).unwrap();
        cursor = Some(e.id.to_hex());
        count += 1;
    }
    assert_eq!(count, 2);
    for s in [&b, &c] {
        assert!(s.search("Bike", 10).unwrap().is_empty());
        assert_eq!(s.search("Chair", 10).unwrap()[0].id, other.id);
    }
    assert_eq!(
        c.ingest(&old.as_json(), 1002).unwrap(),
        StoreOutcome::Deleted
    );
    assert_eq!(
        c.ingest(&del.as_json(), 1002).unwrap(),
        StoreOutcome::Duplicate
    );
}
#[test]
fn mixed_deletion_targets_are_atomic() {
    let k = Keys::generate();
    let other = Keys::generate();
    let a = listing(&k, "bike", "Bike", 1000, "active");
    let mut s = PersistentCatalog::open_in_memory().unwrap();
    s.ingest(&a.as_json(), 1000).unwrap();
    let invalid = format!("30402:{}:bike", other.public_key().to_hex());
    let tags = [
        Tag::parse(["e", a.id.to_hex().as_str()]).unwrap(),
        Tag::parse(["a", invalid.as_str()]).unwrap(),
    ];
    let d = EventBuilder::new(Kind::from(5u16), "")
        .tags(tags)
        .custom_created_at(Timestamp::from_secs(1001))
        .finalize(&k)
        .unwrap();
    assert!(s.ingest(&d.as_json(), 1001).is_err());
    assert_eq!(s.search("Bike", 10).unwrap().len(), 1);
}
