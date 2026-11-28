use peoplemarket_core::SellerDesk;
#[test]
fn signed_encrypted_chat_isolation_and_binding() {
    let a = SellerDesk::new();
    let b = SellerDesk::new();
    let c = SellerDesk::new();
    let msg = "Private synthetic marker";
    let e = a.seal_message(b.author(), 1, msg, 1000).unwrap();
    assert!(!e.as_json().contains(msg));
    assert_eq!(a.open_message(&e, b.author(), 1).unwrap(), msg);
    assert_eq!(b.open_message(&e, a.author(), 1).unwrap(), msg);
    assert!(c.open_message(&e, a.author(), 1).is_err());
    assert!(b.open_message(&e, a.author(), 2).is_err());
    assert!(a.seal_message(a.author(), 1, msg, 1000).is_err());
    assert!(a.seal_message(b.author(), 1, "", 1000).is_err());
    let mut bad = e.clone();
    bad.content.push('X');
    assert!(b.open_message(&bad, a.author(), 1).is_err());
}
