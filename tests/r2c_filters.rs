use nostr::prelude::*;
use peoplemarket_core::{
    validate_received_json, CatalogFilter, Category, ListingDraft, PersistentCatalog, SellerDesk,
    SortOrder,
};

fn draft(title: &str, city: &str, price: u64) -> ListingDraft {
    ListingDraft {
        id: String::new(),
        title: title.into(),
        description: "Synthetic".into(),
        city: city.into(),
        price,
        currency: "RUB".into(),
    }
}

#[test]
fn filters_before_limit_and_preserves_signed_category() {
    let mut db = PersistentCatalog::open_in_memory().unwrap();
    let mut s = SellerDesk::new();
    let low = s
        .create_categorized(
            &mut db,
            draft("Велосипед", "Москва", 100),
            None,
            Category::Sport,
            1000,
        )
        .unwrap();
    let high = s
        .create_categorized(
            &mut db,
            draft("Велосипед", "Москва", 200),
            None,
            Category::Sport,
            1001,
        )
        .unwrap();
    s.create_categorized(
        &mut db,
        draft("Велосипед", "Казань", 50),
        None,
        Category::Sport,
        1002,
    )
    .unwrap();
    s.create_categorized(
        &mut db,
        draft("Велосипед", "Москва", 10),
        None,
        Category::Electronics,
        1003,
    )
    .unwrap();
    let filter = CatalogFilter {
        query: "велосипед".into(),
        city: "москва".into(),
        category: Some(Category::Sport),
        currency: Some("RUB".into()),
        min_price: Some(90),
        max_price: Some(200),
        sort: SortOrder::PriceAsc,
    };
    assert_eq!(db.filtered(&filter, 1).unwrap()[0].id, low.id);
    let mut f = filter;
    f.sort = SortOrder::PriceDesc;
    assert_eq!(db.filtered(&f, 1).unwrap()[0].id, high.id);
    let e = s
        .edit(
            &mut db,
            &low.id.to_hex(),
            draft("Велосипед", "Москва", 150),
            None,
            1004,
        )
        .unwrap();
    assert_eq!(
        validate_received_json(&e.as_json(), 1004)
            .unwrap()
            .category(),
        Category::Sport
    );
    assert_eq!(db.active_by_address(e.pubkey, "not-present").unwrap(), None);
    let v = validate_received_json(&e.as_json(), 1004).unwrap();
    assert_eq!(
        db.active_by_address(e.pubkey, v.identifier())
            .unwrap()
            .unwrap()
            .id,
        e.id
    );
    let sold = s.mark_sold(&mut db, &e.id.to_hex(), 1005).unwrap();
    assert_eq!(
        validate_received_json(&sold.as_json(), 1005)
            .unwrap()
            .category(),
        Category::Sport
    );
    assert!(db
        .active_by_address(e.pubkey, v.identifier())
        .unwrap()
        .is_none());
}
#[test]
fn invalid_filter_and_category_are_rejected() {
    let db = PersistentCatalog::open_in_memory().unwrap();
    let f = CatalogFilter {
        min_price: Some(3),
        ..Default::default()
    };
    assert!(db.filtered(&f, 10).is_err());
    let f = CatalogFilter {
        currency: Some("RUB".into()),
        min_price: Some(3),
        max_price: Some(2),
        ..Default::default()
    };
    assert!(db.filtered(&f, 10).is_err());
    let k = Keys::generate();
    for cats in [vec!["sport", "sport"], vec!["invalid"]] {
        let mut tags = vec![
            Tag::parse(["d", "x"]).unwrap(),
            Tag::parse(["title", "Bike"]).unwrap(),
            Tag::parse(["location", "City"]).unwrap(),
            Tag::parse(["price", "10", "RUB"]).unwrap(),
        ];
        for cat in cats {
            tags.push(Tag::parse(["pm-category", cat]).unwrap());
        }
        let e = EventBuilder::new(Kind::from(30402u16), "Synthetic")
            .tags(tags)
            .finalize(&k)
            .unwrap();
        assert!(validate_received_json(&e.as_json(), e.created_at.as_secs()).is_err());
    }
}
#[test]
fn exact_decimal_boundary_and_no_cross_currency_sort() {
    let mut db = PersistentCatalog::open_in_memory().unwrap();
    let k = Keys::generate();
    let event = |d: &str, price: &str, currency: &str| {
        EventBuilder::new(Kind::from(30402u16), "Synthetic")
            .tags([
                Tag::parse(["d", d]).unwrap(),
                Tag::parse(["title", "Bike"]).unwrap(),
                Tag::parse(["location", "City"]).unwrap(),
                Tag::parse(["price", price, currency]).unwrap(),
            ])
            .finalize(&k)
            .unwrap()
    };
    for e in [
        event("a", "999999999999.00000001", "RUB"),
        event("b", "999999999999", "RUB"),
        event("c", "1", "EUR"),
    ] {
        db.ingest(&e.as_json(), e.created_at.as_secs()).unwrap();
    }
    let f = CatalogFilter {
        currency: Some("RUB".into()),
        max_price: Some(999999999999),
        sort: SortOrder::PriceAsc,
        ..Default::default()
    };
    let hits = db.filtered(&f, 10).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(
        validate_received_json(&hits[0].as_json(), hits[0].created_at.as_secs())
            .unwrap()
            .identifier(),
        "b"
    );
}
