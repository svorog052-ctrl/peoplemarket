use image::{DynamicImage, ImageFormat, Rgb, RgbImage};
use nostr::prelude::*;
use peoplemarket_core::{
    prepare_photo, validate_received_json, ApprovedPhotos, CatalogWeb, ListingDraft, MirroredMedia,
    PersistentCatalog, PhotoRef,
};
use std::io::Cursor;

fn draft(title: &str) -> ListingDraft {
    ListingDraft {
        id: "demo".into(),
        title: title.into(),
        description: "Описание <script>alert(1)</script>".into(),
        city: "Москва".into(),
        price: 1200,
        currency: "RUB".into(),
    }
}
fn photo() -> peoplemarket_core::PreparedPhoto {
    let mut b = Cursor::new(Vec::new());
    DynamicImage::ImageRgb8(RgbImage::from_pixel(640, 480, Rgb([40, 90, 120])))
        .write_to(&mut b, ImageFormat::Png)
        .unwrap();
    prepare_photo(&b.into_inner()).unwrap()
}
#[test]
fn signed_photo_binding_validates_and_rejects_bad_tags() {
    let k = Keys::generate();
    let p = photo();
    let e = draft("Велосипед")
        .sign_with_photos(&k, &[p.manifest().clone()])
        .unwrap();
    let v = validate_received_json(&e.as_json(), e.created_at.as_secs()).unwrap();
    assert_eq!(
        v.photos(),
        &[PhotoRef {
            main: p.manifest().main.clone(),
            thumbnail: p.manifest().thumbnail.clone()
        }]
    );
    let e2 = EventBuilder::new(Kind::from(30402u16), "Test")
        .tags([
            Tag::parse(["d", "demo"]).unwrap(),
            Tag::parse(["title", "Bike"]).unwrap(),
            Tag::parse(["location", "City"]).unwrap(),
            Tag::parse(["price", "10", "RUB"]).unwrap(),
            Tag::parse(["pm-photo", "../file", p.manifest().thumbnail.as_str()]).unwrap(),
        ])
        .finalize(&k)
        .unwrap();
    assert!(validate_received_json(&e2.as_json(), e2.created_at.as_secs()).is_err());
    assert!(draft("Bike")
        .sign_with_photos(&k, &[p.manifest().clone(), p.manifest().clone()])
        .is_err());
    let mut e = e;
    e.content = "changed".into();
    assert!(validate_received_json(&e.as_json(), e.created_at.as_secs()).is_err());
}
#[test]
fn catalog_search_detail_and_media_failover_with_revocation() {
    let tmp = tempfile::tempdir().unwrap();
    let a = tmp.path().join("a");
    let b = tmp.path().join("b");
    let pair = MirroredMedia::open(&a, &b).unwrap();
    let p = photo();
    pair.store_photo(&p).unwrap();
    let k = Keys::generate();
    let e = draft("Велосипед <img src=x onerror=alert(1)>")
        .sign_with_photos(&k, &[p.manifest().clone()])
        .unwrap();
    let now = e.created_at.as_secs();
    let id = e.id.to_hex();
    let mut db = PersistentCatalog::open_in_memory().unwrap();
    db.ingest(&e.as_json(), now).unwrap();
    let empty = ApprovedPhotos::default();
    let url = format!("/media/{}/{}", id, p.manifest().thumbnail.as_str());
    assert_eq!(CatalogWeb::new(&db, &pair, &empty).get(&url).status, 404);
    let mut approved = ApprovedPhotos::default();
    approved.approve(&p);
    let web = CatalogWeb::new(&db, &pair, &approved);
    let page = web.get("/?q=%D0%92%D0%B5%D0%BB%D0%BE%D1%81%D0%B8%D0%BF%D0%B5%D0%B4");
    assert_eq!(page.status, 200);
    let html = String::from_utf8(page.body).unwrap();
    assert!(html.contains("Велосипед"));
    assert!(html.contains("&lt;img"));
    assert!(!html.contains("<img src=x"));
    assert!(html.contains(&url));
    let detail = String::from_utf8(web.get(&format!("/listing/{id}")).body).unwrap();
    assert!(detail.contains("&lt;script&gt;"));
    assert!(!detail.contains("<script>alert"));
    std::fs::remove_file(a.join(p.manifest().thumbnail.as_str())).unwrap();
    let image = web.get(&url);
    assert_eq!(image.status, 200);
    assert_eq!(image.body, p.thumbnail_bytes());
    assert_eq!(web.get("/media/../../secret").status, 404);
    assert_eq!(web.get("/?q=%00").status, 400);
    let unknown = format!("/media/{}/{}", id, "0".repeat(64));
    assert_eq!(web.get(&unknown).status, 404);
    let addr = format!("30402:{}:demo", k.public_key().to_hex());
    let d = EventBuilder::new(Kind::from(5u16), "")
        .tags([Tag::parse(["a", addr.as_str()]).unwrap()])
        .custom_created_at(Timestamp::from_secs(now + 1))
        .finalize(&k)
        .unwrap();
    db.ingest(&d.as_json(), now + 1).unwrap();
    let web = CatalogWeb::new(&db, &pair, &approved);
    assert_eq!(web.get(&url).status, 404);
    assert_eq!(web.get(&format!("/listing/{id}")).status, 404);
}
