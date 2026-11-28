use nostr::prelude::*;
use peoplemarket_core::{FederationCatalog, StoreOutcome};
use std::{collections::HashSet, time::Instant};

#[test]
fn bounded_federation_load_500_listings_100_deletions() {
    let started = Instant::now();
    let temp = tempfile::tempdir().unwrap();
    let a = Keys::generate();
    let b = Keys::generate();
    let authors = HashSet::from([a.public_key(), b.public_key()]);
    let mut left = FederationCatalog::open(temp.path().join("left.db"), authors.clone()).unwrap();
    let mut right = FederationCatalog::open(temp.path().join("right.db"), authors).unwrap();
    let t = 1000;
    for i in 0..500 {
        let k = if i % 2 == 0 { &a } else { &b };
        let d = format!("fixture-{i}");
        let e = EventBuilder::new(Kind::from(30402u16), "Synthetic load fixture")
            .tags([
                Tag::parse(["d", d.as_str()]).unwrap(),
                Tag::parse(["title", "Synthetic item"]).unwrap(),
                Tag::parse(["location", "Test city"]).unwrap(),
                Tag::parse(["price", "100", "RUB"]).unwrap(),
            ])
            .custom_created_at(Timestamp::from_secs(t))
            .finalize(k)
            .unwrap();
        let db = if i % 2 == 0 { &mut left } else { &mut right };
        assert_eq!(db.ingest(&e.as_json(), t).unwrap(), StoreOutcome::Added);
    }
    let initial = started.elapsed();
    let l = left.snapshot().unwrap();
    let r = right.snapshot().unwrap();
    for e in &l {
        right.ingest(&e.as_json(), t).unwrap();
    }
    for e in &r {
        left.ingest(&e.as_json(), t).unwrap();
    }
    assert_eq!(left.active().unwrap().len(), 500);
    assert_eq!(right.active().unwrap().len(), 500);
    for i in 0..100 {
        let k = if i % 2 == 0 { &a } else { &b };
        let addr = format!("30402:{}:fixture-{i}", k.public_key().to_hex());
        let e = EventBuilder::new(Kind::from(5u16), "")
            .tags([Tag::parse(["a", addr.as_str()]).unwrap()])
            .custom_created_at(Timestamp::from_secs(t + 1))
            .finalize(k)
            .unwrap();
        let db = if i % 2 == 0 { &mut left } else { &mut right };
        db.ingest(&e.as_json(), t + 1).unwrap();
    }
    let l = left.snapshot().unwrap();
    let r = right.snapshot().unwrap();
    for e in &l {
        right.ingest(&e.as_json(), t + 1).unwrap();
    }
    for e in &r {
        left.ingest(&e.as_json(), t + 1).unwrap();
    }
    let ids = |db: &FederationCatalog| {
        db.snapshot()
            .unwrap()
            .iter()
            .map(|e| e.id.to_hex())
            .collect::<Vec<_>>()
    };
    assert_eq!(ids(&left), ids(&right));
    assert_eq!(left.active().unwrap().len(), 400);
    assert_eq!(right.active().unwrap().len(), 400);
    assert_eq!(ids(&left).len(), 500);
    println!(
        "LOAD_500: initial publication {:?}; full convergence and 100 deletions {:?}",
        initial,
        started.elapsed()
    );
}
