use nostr::prelude::*;
use peoplemarket_core::{AuthError, ListingDraft, PortableAuth};
#[test]
fn same_client_two_nodes_scope_and_replay() {
    let key = Keys::generate();
    let mut a = PortableAuth::new();
    let mut b = PortableAuth::new();
    let ca = a.issue(key.public_key(), None, 100).unwrap();
    let cb = b.issue(key.public_key(), None, 100).unwrap();
    let pa = ca.sign(&key, 101).unwrap();
    assert!(b.consume(&pa.as_json(), 101).is_err());
    assert_eq!(
        a.consume(&pa.as_json(), 101).unwrap(),
        (key.public_key(), None)
    );
    assert_eq!(a.consume(&pa.as_json(), 101), Err(AuthError::Unknown));
    assert_eq!(
        b.consume(&cb.sign(&key, 101).unwrap().as_json(), 101)
            .unwrap()
            .0,
        key.public_key()
    );
    let listing = ListingDraft {
        id: "synthetic".into(),
        title: "Synthetic".into(),
        description: "Test".into(),
        city: "Test city".into(),
        price: 100,
        currency: "RUB".into(),
    }
    .sign(&key)
    .unwrap();
    let c = a.issue(key.public_key(), Some(listing.id), 102).unwrap();
    assert_eq!(
        a.consume(&c.sign(&key, 102).unwrap().as_json(), 102)
            .unwrap(),
        (key.public_key(), Some(listing.id))
    );
}
#[test]
fn bad_proof_expiry_restart_and_pending_bounds() {
    let key = Keys::generate();
    let other = Keys::generate();
    let mut a = PortableAuth::new();
    let c = a.issue(key.public_key(), None, 100).unwrap();
    assert!(c.sign(&other, 101).is_err());
    let mut bad = c.sign(&key, 101).unwrap();
    bad.content.push('X');
    assert!(a.consume(&bad.as_json(), 101).is_err());
    let p = c.sign(&key, 101).unwrap();
    assert!(PortableAuth::new().consume(&p.as_json(), 101).is_err());
    assert_eq!(a.consume(&p.as_json(), 161), Err(AuthError::Expired));
    for _ in 0..8 {
        a.issue(key.public_key(), None, 200).unwrap();
    }
    assert_eq!(a.issue(key.public_key(), None, 200), Err(AuthError::Limit));
    assert!(a.issue(key.public_key(), None, 261).is_ok());
    let c = a.issue(other.public_key(), None, 300).unwrap();
    assert_eq!(
        a.consume(&c.sign(&other, 300).unwrap().as_json(), 299),
        Err(AuthError::Expired)
    );
}
