//! Deterministic in-memory catalog; persistence, tombstones and limits are R1B.
use crate::ValidatedListing;
use nostr::prelude::PublicKey;
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InsertOutcome {
    Added,
    Replaced,
    Duplicate,
    Stale,
}

#[derive(Default)]
pub struct Catalog {
    listings: HashMap<(PublicKey, String), ValidatedListing>,
}

impl Catalog {
    pub fn len(&self) -> usize {
        self.listings.len()
    }
    pub fn is_empty(&self) -> bool {
        self.listings.is_empty()
    }
    pub fn get(&self, author: PublicKey, id: &str) -> Option<&ValidatedListing> {
        self.listings.get(&(author, id.to_owned()))
    }
    pub fn insert(&mut self, incoming: ValidatedListing) -> InsertOutcome {
        use std::collections::hash_map::Entry;
        let key = (incoming.event().pubkey, incoming.identifier().to_owned());
        match self.listings.entry(key) {
            Entry::Vacant(slot) => {
                slot.insert(incoming);
                InsertOutcome::Added
            }
            Entry::Occupied(mut slot) => {
                let current = slot.get().event();
                let next = incoming.event();
                if next.id == current.id {
                    return InsertOutcome::Duplicate;
                }
                if next.created_at > current.created_at
                    || (next.created_at == current.created_at
                        && next.id.as_bytes() < current.id.as_bytes())
                {
                    slot.insert(incoming);
                    InsertOutcome::Replaced
                } else {
                    InsertOutcome::Stale
                }
            }
        }
    }
}
