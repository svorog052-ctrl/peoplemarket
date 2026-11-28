use image::{DynamicImage, ImageFormat, RgbImage};
use peoplemarket_core::{
    prepare_photo, ApprovedPhotos, CatalogWeb, ListingDraft, MirroredMedia, PersistentCatalog,
    SellerDesk, SellerError,
};
use std::io::Cursor;
fn draft(title: &str, price: u64) -> ListingDraft {
    ListingDraft {
        id: String::new(),
        title: title.into(),
        description: "Synthetic".into(),
        city: "Москва".into(),
        price,
        currency: "RUB".into(),
    }
}
#[test]
fn seller_lifecycle_ownership_and_stale_revisions() {
    let mut db = PersistentCatalog::open_in_memory().unwrap();
    let mut a = SellerDesk::new();
    let mut b = SellerDesk::new();
    let first = a
        .create(&mut db, draft("Велосипед", 100), None, 1000)
        .unwrap();
    assert_eq!(a.list(&db).unwrap().len(), 1);
    assert!(b.list(&db).unwrap().is_empty());
    assert!(matches!(
        b.edit(&mut db, &first.id.to_hex(), draft("Hijack", 1), None, 1000),
        Err(SellerError::NotOwned)
    ));
    let next = a
        .edit(
            &mut db,
            &first.id.to_hex(),
            draft("Велосипед", 200),
            None,
            1000,
        )
        .unwrap();
    assert_eq!(next.created_at.as_secs(), 1001);
    assert!(matches!(
        a.edit(&mut db, &first.id.to_hex(), draft("Stale", 1), None, 1000),
        Err(SellerError::NotOwned)
    ));
    assert!(db.active_by_id(&first.id.to_hex()).unwrap().is_none());
    assert_eq!(db.search("Велосипед", 10).unwrap()[0].id, next.id);
    let sold = a.mark_sold(&mut db, &next.id.to_hex(), 1001).unwrap();
    assert!(db.search("Велосипед", 10).unwrap().is_empty());
    assert_eq!(a.list(&db).unwrap()[0].id, sold.id);
    assert!(a.delete(&mut db, &sold.id.to_hex(), 1002).is_ok());
    assert!(a.list(&db).unwrap().is_empty());
    assert!(db.active_by_id(&sold.id.to_hex()).unwrap().is_none());
    assert_eq!(
        db.ingest(&first.as_json(), 1003).unwrap(),
        peoplemarket_core::StoreOutcome::Deleted
    );
}
#[test]
fn photo_survives_edit_and_is_bound_to_current_event() {
    let tmp = tempfile::tempdir().unwrap();
    let media = MirroredMedia::open(tmp.path().join("a"), tmp.path().join("b")).unwrap();
    let mut approved = ApprovedPhotos::default();
    let mut buf = Cursor::new(Vec::new());
    DynamicImage::ImageRgb8(RgbImage::new(80, 60))
        .write_to(&mut buf, ImageFormat::Png)
        .unwrap();
    let p = prepare_photo(&buf.into_inner()).unwrap();
    let m = media.store_photo(&p).unwrap();
    approved.approve(&p);
    let mut db = PersistentCatalog::open_in_memory().unwrap();
    let mut a = SellerDesk::new();
    let e = a
        .create(&mut db, draft("Bike", 10), Some(&m), 1000)
        .unwrap();
    let new = a
        .edit(&mut db, &e.id.to_hex(), draft("Bike", 20), None, 1001)
        .unwrap();
    let old_url = format!("/media/{}/{}", e.id.to_hex(), m.main.as_str());
    let new_url = format!("/media/{}/{}", new.id.to_hex(), m.main.as_str());
    let web = CatalogWeb::new(&db, &media, &approved);
    assert_eq!(web.get(&old_url).status, 404);
    assert_eq!(web.get(&new_url).body, p.main_bytes());
}
