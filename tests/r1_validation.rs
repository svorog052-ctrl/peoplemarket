use nostr::prelude::*;
use peoplemarket_core::{
    validate_received_json, Catalog, InsertOutcome, ListingDraft, ValidationError,
};

fn signed(keys: &Keys, time: u64, title: &str, extra: &[&[&str]]) -> Event {
    let mut tags = vec![
        Tag::parse(["d", "bike"]).unwrap(),
        Tag::parse(["title", title]).unwrap(),
        Tag::parse(["location", "Example city"]).unwrap(),
        Tag::parse(["price", "19.95", "EUR"]).unwrap(),
        Tag::parse(["status", "active"]).unwrap(),
    ];
    for tag in extra {
        tags.push(Tag::parse(tag.iter().copied()).unwrap());
    }
    EventBuilder::new(Kind::from(30402u16), "Example description")
        .tags(tags)
        .custom_created_at(Timestamp::from_secs(time))
        .finalize(keys)
        .unwrap()
}

#[test]
fn accepts_signed_decimal_and_rejects_tampering() {
    let keys = Keys::generate();
    let mut e = signed(&keys, 1000, "Bike", &[]);
    let v = validate_received_json(&e.as_json(), 1000).unwrap();
    assert_eq!(v.event().id, e.id);
    assert_eq!(v.identifier(), "bike");
    e.content = "Modified".into();
    assert_eq!(
        validate_received_json(&e.as_json(), 1000).unwrap_err(),
        ValidationError::BadSignature
    );
}

#[test]
fn rejects_future_and_duplicate_singletons() {
    let k = Keys::generate();
    assert_eq!(
        validate_received_json(&signed(&k, 1301, "Bike", &[]).as_json(), 1000).unwrap_err(),
        ValidationError::FutureTimestamp
    );
    assert!(validate_received_json(
        &signed(&k, 1000, "Bike", &[&["title", "Other"]]).as_json(),
        1000
    )
    .is_err());
    assert!(validate_received_json(
        &signed(&k, 1000, "Bike", &[&["price", "1", "EUR"]]).as_json(),
        1000
    )
    .is_err());
}

#[test]
fn rejects_bidi_blank_and_oversized() {
    let k = Keys::generate();
    for title in [" ", " Bike", "Bike\u{202e}", "Bike\n"] {
        assert!(validate_received_json(&signed(&k, 1000, title, &[]).as_json(), 1000).is_err());
    }
    assert_eq!(
        validate_received_json(&" ".repeat(65537), 1000).unwrap_err(),
        ValidationError::TooLarge
    );
}

#[test]
fn rejects_wrong_kind_and_missing_required_fields() {
    let k = Keys::generate();
    for kind in [1u16, 30402] {
        let e = EventBuilder::new(Kind::from(kind), "description")
            .finalize(&k)
            .unwrap();
        assert!(validate_received_json(&e.as_json(), e.created_at.as_secs()).is_err());
    }
}

#[test]
fn rejects_invalid_money() {
    let k = Keys::generate();
    for price in [
        "-1",
        "1e5",
        "1.2.3",
        "0.",
        " 1",
        "1234567890123",
        "0.123456789",
    ] {
        let tags = [
            Tag::parse(["d", "x"]).unwrap(),
            Tag::parse(["title", "Bike"]).unwrap(),
            Tag::parse(["location", "City"]).unwrap(),
            Tag::parse(["price", price, "EUR"]).unwrap(),
        ];
        let e = EventBuilder::new(Kind::from(30402u16), "desc")
            .tags(tags)
            .finalize(&k)
            .unwrap();
        assert!(
            validate_received_json(&e.as_json(), e.created_at.as_secs()).is_err(),
            "{price}"
        );
    }
}

#[test]
fn catalog_replay_revision_and_tie_are_deterministic() {
    let k = Keys::generate();
    let old = signed(&k, 1000, "Old", &[]);
    let a = signed(&k, 1001, "A", &[]);
    let b = signed(&k, 1001, "B", &[]);
    let best = if a.id.as_bytes() < b.id.as_bytes() {
        a.id
    } else {
        b.id
    };
    let mut c = Catalog::default();
    let mut d = Catalog::default();
    for e in [&old, &a, &b, &old] {
        c.insert(validate_received_json(&e.as_json(), 1001).unwrap());
    }
    for e in [&b, &a, &old] {
        d.insert(validate_received_json(&e.as_json(), 1001).unwrap());
    }
    assert_eq!(c.get(k.public_key(), "bike").unwrap().event().id, best);
    assert_eq!(d.get(k.public_key(), "bike").unwrap().event().id, best);
    assert_eq!(
        c.insert(
            validate_received_json(
                &c.get(k.public_key(), "bike").unwrap().event().as_json(),
                1001
            )
            .unwrap()
        ),
        InsertOutcome::Duplicate
    );
    let other = Keys::generate();
    c.insert(validate_received_json(&signed(&other, 1001, "Other", &[]).as_json(), 1001).unwrap());
    assert_eq!(c.len(), 2);
}

#[test]
fn old_signer_rejects_bad_city() {
    let d = ListingDraft {
        id: "x".into(),
        title: "Bike".into(),
        description: "desc".into(),
        city: " ".into(),
        price: 1,
        currency: "EUR".into(),
    };
    assert!(d.sign(&Keys::generate()).is_err());
}

#[test]
fn accepts_unicode_content_and_exact_time_boundary() {
    let k = Keys::generate();
    let tags = [
        Tag::parse(["d", "велосипед"]).unwrap(),
        Tag::parse(["title", "Велосипед"]).unwrap(),
        Tag::parse(["location", "Москва"]).unwrap(),
        Tag::parse(["price", "1.12345678", "EUR"]).unwrap(),
    ];
    let e = EventBuilder::new(Kind::from(30402u16), "Описание 😊\nВторая строка")
        .tags(tags)
        .custom_created_at(Timestamp::from_secs(1300))
        .finalize(&k)
        .unwrap();
    assert!(validate_received_json(&e.as_json(), 1000).is_ok());
}

#[test]
fn rejects_identical_duplicate_singleton() {
    let k = Keys::generate();
    let e = signed(&k, 1000, "Bike", &[&["title", "Bike"]]);
    assert_eq!(
        validate_received_json(&e.as_json(), 1000).unwrap_err(),
        ValidationError::DuplicateField("title")
    );
}

#[test]
fn catalog_replaces_only_with_newer_revision() {
    let k = Keys::generate();
    let old = signed(&k, 1000, "Old", &[]);
    let new = signed(&k, 1001, "New", &[]);
    let mut c = Catalog::default();
    assert_eq!(
        c.insert(validate_received_json(&old.as_json(), 1001).unwrap()),
        InsertOutcome::Added
    );
    assert_eq!(
        c.insert(validate_received_json(&new.as_json(), 1001).unwrap()),
        InsertOutcome::Replaced
    );
    assert_eq!(
        c.insert(validate_received_json(&old.as_json(), 1001).unwrap()),
        InsertOutcome::Stale
    );
    assert_eq!(c.get(k.public_key(), "bike").unwrap().event().id, new.id);
}
