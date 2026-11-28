use nostr::prelude::*;
use peoplemarket_core::ListingDraft;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let keys = Keys::generate(); // ephemeral, not printed or persisted
    let draft = ListingDraft {
        id: "demo-1".into(),
        title: "Test bicycle".into(),
        description: "Synthetic listing; not for sale".into(),
        city: "Example city".into(),
        price: 100,
        currency: "EUR".into(),
    };
    println!("{}", draft.sign(&keys)?.as_json());
    Ok(())
}
