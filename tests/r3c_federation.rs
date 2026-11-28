use image::{DynamicImage, ImageFormat, RgbImage};
use nostr::prelude::*;
use peoplemarket_core::{
    prepare_photo, FederationCatalog, ListingDraft, MirroredMedia, StoreOutcome,
};
use std::collections::HashSet;
use std::io::Cursor;

#[test]
fn deletion_before_listing_and_profile_restrictions() {
    let root = tempfile::tempdir().unwrap();
    let owner = Keys::generate();
    let stranger = Keys::generate();
    let authors = HashSet::from([owner.public_key()]);
    let draft = ListingDraft {
        id: "bike".into(),
        title: "Synthetic bicycle".into(),
        description: "Test".into(),
        city: "Test city".into(),
        price: 100,
        currency: "RUB".into(),
    };
    let e = draft.sign(&owner).unwrap();
    let t = e.created_at.as_secs();
    let addr = format!("30402:{}:bike", owner.public_key().to_hex());
    let deletion = EventBuilder::new(Kind::from(5u16), "")
        .tags([Tag::parse(["a", addr.as_str()]).unwrap()])
        .custom_created_at(Timestamp::from_secs(t))
        .finalize(&owner)
        .unwrap();
    let path = root.path().join("federation.db");
    {
        let mut node = FederationCatalog::open(&path, authors.clone()).unwrap();
        assert_eq!(
            node.ingest(&deletion.as_json(), t).unwrap(),
            StoreOutcome::DeletionRecorded
        );
        assert_eq!(node.ingest(&e.as_json(), t).unwrap(), StoreOutcome::Deleted);
        assert!(node.active().unwrap().is_empty());
        let unauthorized = draft.sign(&stranger).unwrap();
        assert!(node.ingest(&unauthorized.as_json(), t).is_err());
        let mut buf = Cursor::new(Vec::new());
        DynamicImage::ImageRgb8(RgbImage::new(10, 10))
            .write_to(&mut buf, ImageFormat::Png)
            .unwrap();
        let p = prepare_photo(&buf.into_inner()).unwrap();
        let media = MirroredMedia::open(root.path().join("a"), root.path().join("b")).unwrap();
        let m = media.store_photo(&p).unwrap();
        let with_photo = draft.sign_with_photos(&owner, &[m]).unwrap();
        assert!(node.ingest(&with_photo.as_json(), t).is_err());
        let other_kind = EventBuilder::new(Kind::from(28078u16), "not for federation")
            .finalize(&owner)
            .unwrap();
        assert!(node.ingest(&other_kind.as_json(), t).is_err());
    }
    let mut node = FederationCatalog::open(&path, authors).unwrap();
    assert_eq!(node.snapshot().unwrap().len(), 1);
    assert_eq!(node.ingest(&e.as_json(), t).unwrap(), StoreOutcome::Deleted);
    assert!(node.active().unwrap().is_empty());
}
