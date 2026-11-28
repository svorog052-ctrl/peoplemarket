use nostr::prelude::*;
use peoplemarket_core::{verify_test_trade, SellerDesk};
#[test]
fn signed_trade_binds_actor_peer_thread_and_revision() {
    let a = SellerDesk::new();
    let b = SellerDesk::new();
    let c = SellerDesk::new();
    let revision = EventId::from_hex(&"01".repeat(32)).unwrap();
    let different = EventId::from_hex(&"02".repeat(32)).unwrap();
    let e = a.attest_test_trade(b.author(), 1, revision, 1000).unwrap();
    assert!(verify_test_trade(&e, a.author(), b.author(), 1, revision));
    assert!(!verify_test_trade(&e, c.author(), b.author(), 1, revision));
    assert!(!verify_test_trade(&e, a.author(), c.author(), 1, revision));
    assert!(!verify_test_trade(&e, a.author(), b.author(), 2, revision));
    assert!(!verify_test_trade(&e, a.author(), b.author(), 1, different));
    let mut bad = e;
    bad.content = "paid".into();
    assert!(!verify_test_trade(
        &bad,
        a.author(),
        b.author(),
        1,
        revision
    ));
}
