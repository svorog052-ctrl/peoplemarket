//! Private, bilateral laboratory attestations. No payment proof or reputation score.
use crate::{SellerDesk, SellerError};
use nostr::prelude::*;
const KIND: u16 = 28079;
const CLAIM: &str = "self-attested-test-completion";
fn tags(peer: PublicKey, thread: i64, revision: EventId) -> [Vec<String>; 3] {
    [
        vec!["p".into(), peer.to_hex()],
        vec!["pm-thread".into(), thread.to_string()],
        vec!["e".into(), revision.to_hex()],
    ]
}
impl SellerDesk {
    pub fn attest_test_trade(
        &self,
        peer: PublicKey,
        thread: i64,
        revision: EventId,
        now: u64,
    ) -> Result<Event, SellerError> {
        if thread <= 0 || peer == self.author() {
            return Err(SellerError::Invalid);
        }
        let tags = tags(peer, thread, revision)
            .into_iter()
            .map(Tag::parse)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| SellerError::Invalid)?;
        EventBuilder::new(Kind::from(KIND), CLAIM)
            .tags(tags)
            .custom_created_at(Timestamp::from_secs(now))
            .finalize(self.chat_keys())
            .map_err(|_| SellerError::Invalid)
    }
}
pub fn verify_test_trade(
    e: &Event,
    actor: PublicKey,
    peer: PublicKey,
    thread: i64,
    revision: EventId,
) -> bool {
    thread > 0
        && actor != peer
        && e.pubkey == actor
        && e.kind == Kind::from(KIND)
        && e.content == CLAIM
        && e.tags.len() == 3
        && tags(peer, thread, revision)
            .iter()
            .all(|expected| e.tags.iter().any(|t| t.as_slice() == expected.as_slice()))
        && e.verify().is_ok()
}
