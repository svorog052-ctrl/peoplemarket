//! Experimental NIP-99 listing signing. No networking or key storage.
use nostr::prelude::*;
use std::error::Error;

mod catalog;
mod validation;
pub use catalog::{Catalog, InsertOutcome};
pub use validation::{
    validate_received_json, PhotoRef, ValidatedListing, ValidationError, MAX_EVENT_BYTES,
};

#[derive(Clone, Debug)]
pub struct ListingDraft {
    pub id: String,
    pub title: String,
    pub description: String,
    pub city: String,
    pub price: u64,
    pub currency: String,
}

impl ListingDraft {
    pub fn sign(&self, keys: &Keys) -> Result<Event, Box<dyn Error>> {
        self.sign_with_photos(keys, &[])
    }
    pub fn sign_with_photos(
        &self,
        keys: &Keys,
        photos: &[PhotoManifest],
    ) -> Result<Event, Box<dyn Error>> {
        if photos.len() > 8 {
            return Err("too many photos".into());
        }
        if self.id.is_empty()
            || self.id.len() > 128
            || !self
                .id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err("invalid listing identifier".into());
        }
        if self.title.trim().is_empty()
            || self.title.chars().count() > 120
            || self.description.len() > 16_384
            || self.city.chars().count() > 120
        {
            return Err("invalid listing text".into());
        }
        if self.currency.len() != 3 || !self.currency.bytes().all(|b| b.is_ascii_uppercase()) {
            return Err("invalid currency code format".into());
        }
        let price = self.price.to_string();
        let mut tags = vec![
            Tag::parse(["d", self.id.as_str()])?,
            Tag::parse(["title", self.title.as_str()])?,
            Tag::parse(["location", self.city.as_str()])?,
            Tag::parse(["price", price.as_str(), self.currency.as_str()])?,
            Tag::parse(["status", "active"])?,
        ];
        for p in photos {
            tags.push(Tag::parse([
                "pm-photo",
                p.main.as_str(),
                p.thumbnail.as_str(),
            ])?);
        }
        let event = EventBuilder::new(Kind::from(30402u16), self.description.clone())
            .tags(tags)
            .finalize(keys)?;
        validate_received_json(&event.as_json(), event.created_at.as_secs())?;
        Ok(event)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn draft() -> ListingDraft {
        ListingDraft {
            id: "demo-1".into(),
            title: "Test bicycle".into(),
            description: "Synthetic listing".into(),
            city: "Example city".into(),
            price: 100,
            currency: "EUR".into(),
        }
    }
    #[test]
    fn signs_and_verifies() {
        let keys = Keys::generate();
        let event = draft().sign(&keys).unwrap();
        assert_eq!(event.kind, Kind::from(30402u16));
        assert_eq!(event.pubkey, keys.public_key());
        assert!(event.verify().is_ok());
    }
    #[test]
    fn tampered_content_fails() {
        let mut event = draft().sign(&Keys::generate()).unwrap();
        event.content = "Tampered".into();
        assert!(event.verify().is_err());
    }
    #[test]
    fn rejects_bad_identifier_and_currency() {
        let mut d = draft();
        d.id = " ".into();
        assert!(d.sign(&Keys::generate()).is_err());
        d.id = "ok".into();
        d.currency = "usd".into();
        assert!(d.sign(&Keys::generate()).is_err());
    }
    #[test]
    fn rejects_blank_title() {
        let mut d = draft();
        d.title = " ".into();
        assert!(d.sign(&Keys::generate()).is_err());
    }
}

mod store;
pub use store::{PersistentCatalog, StoreError, StoreOutcome};

mod relay;
pub use relay::serve_local_connection;

mod sync;
pub use sync::{pull_peer, PullReport};

mod media;
pub use media::{prepare_photo, BlobId, MediaError, MirroredMedia, PhotoManifest, PreparedPhoto};

mod web;
pub use web::{ApprovedPhotos, CatalogWeb, WebResponse};

mod seller;
pub use seller::{SellerDesk, SellerError};

mod filter;
pub use filter::{CatalogFilter, Category, SortOrder};

mod chat;
pub use chat::validate_chat_text;

mod trust;
pub use trust::verify_test_trade;

mod federation;
pub use federation::FederationCatalog;

mod identity;
pub use identity::{AuthChallenge, AuthError, PortableAuth};

mod client_vault;
pub use client_vault::{create_client_vault, unlock_client_vault};
