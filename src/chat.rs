//! Private, server-mediated lab messages. Never export these events to public relays.
use crate::{SellerDesk, SellerError};
use nostr::{nips::nip44, prelude::*};
const KIND: u16 = 28078;
fn tag(e: &Event, name: &str) -> Option<String> {
    let mut tags = e
        .tags
        .iter()
        .filter(|t| t.as_slice().first().is_some_and(|s| s == name));
    let p = tags.next()?.as_slice();
    if p.len() != 2 || tags.next().is_some() {
        return None;
    }
    Some(p[1].clone())
}
pub fn validate_chat_text(text: &str) -> bool {
    !text.trim().is_empty()
        && text.len() <= 4096
        && text.chars().count() <= 1000
        && !text
            .chars()
            .any(|c| c.is_control() && c != '\n' && c != '\t')
}
pub(crate) fn seal(
    keys: &Keys,
    peer: PublicKey,
    thread: i64,
    text: &str,
    now: u64,
) -> Result<Event, SellerError> {
    if thread <= 0 || peer == keys.public_key() || !validate_chat_text(text) {
        return Err(SellerError::Invalid);
    }
    let ciphertext = nip44::encrypt(keys.secret_key(), &peer, text, nip44::Version::V2)
        .map_err(|_| SellerError::Invalid)?;
    let tags = [
        Tag::parse(["p", peer.to_hex().as_str()]),
        Tag::parse(["pm-thread", thread.to_string().as_str()]),
    ]
    .into_iter()
    .collect::<Result<Vec<_>, _>>()
    .map_err(|_| SellerError::Invalid)?;
    EventBuilder::new(Kind::from(KIND), ciphertext)
        .tags(tags)
        .custom_created_at(Timestamp::from_secs(now))
        .finalize(keys)
        .map_err(|_| SellerError::Invalid)
}
pub(crate) fn open(
    keys: &Keys,
    e: &Event,
    peer: PublicKey,
    thread: i64,
) -> Result<String, SellerError> {
    if thread <= 0
        || e.kind != Kind::from(KIND)
        || e.content.len() > 12000
        || e.tags.len() != 2
        || e.verify().is_err()
        || tag(e, "pm-thread").as_deref() != Some(&thread.to_string())
    {
        return Err(SellerError::Invalid);
    }
    let receiver = tag(e, "p").ok_or(SellerError::Invalid)?;
    let me = keys.public_key();
    if !((e.pubkey == me && receiver == peer.to_hex())
        || (e.pubkey == peer && receiver == me.to_hex()))
        || me == peer
    {
        return Err(SellerError::NotOwned);
    }
    let text =
        nip44::decrypt(keys.secret_key(), &peer, &e.content).map_err(|_| SellerError::Invalid)?;
    if !validate_chat_text(&text) {
        return Err(SellerError::Invalid);
    }
    Ok(text)
}
impl SellerDesk {
    pub fn seal_message(
        &self,
        peer: PublicKey,
        thread: i64,
        text: &str,
        now: u64,
    ) -> Result<Event, SellerError> {
        seal(self.chat_keys(), peer, thread, text, now)
    }
    pub fn open_message(
        &self,
        e: &Event,
        peer: PublicKey,
        thread: i64,
    ) -> Result<String, SellerError> {
        open(self.chat_keys(), e, peer, thread)
    }
}
