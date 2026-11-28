//! Owner-scoped seller operations for the closed local lab.
//! Keys are supplied by the caller; no key storage or public authentication.
use crate::{
    validate_received_json, ListingDraft, PersistentCatalog, PhotoManifest, PhotoRef, StoreError,
    StoreOutcome,
};
use nostr::prelude::*;
use std::fmt;
#[derive(Debug)]
pub enum SellerError {
    NotOwned,
    Invalid,
    Limit,
    Clock,
    Conflict,
    Store(StoreError),
}
impl fmt::Display for SellerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "seller: {self:?}")
    }
}
impl std::error::Error for SellerError {}
impl From<StoreError> for SellerError {
    fn from(e: StoreError) -> Self {
        Self::Store(e)
    }
}

pub struct SellerDesk {
    keys: Keys,
    created: usize,
}
impl Default for SellerDesk {
    fn default() -> Self {
        Self::new()
    }
}
fn tag<'a>(e: &'a Event, name: &str, index: usize) -> &'a str {
    e.tags
        .iter()
        .find(|t| t.as_slice().first().is_some_and(|s| s == name))
        .and_then(|t| t.as_slice().get(index))
        .map(String::as_str)
        .unwrap_or("")
}
fn refs(p: &[PhotoManifest]) -> Vec<PhotoRef> {
    p.iter()
        .map(|p| PhotoRef {
            main: p.main.clone(),
            thumbnail: p.thumbnail.clone(),
        })
        .collect()
}
fn revision_time(e: &Event, now: u64) -> Result<u64, SellerError> {
    let next = now.max(
        e.created_at
            .as_secs()
            .checked_add(1)
            .ok_or(SellerError::Clock)?,
    );
    if next > now.saturating_add(300) {
        return Err(SellerError::Clock);
    }
    Ok(next)
}
fn draft_from(e: &Event) -> Result<ListingDraft, SellerError> {
    Ok(ListingDraft {
        id: tag(e, "d", 1).into(),
        title: tag(e, "title", 1).into(),
        description: e.content.clone(),
        city: tag(e, "location", 1).into(),
        price: tag(e, "price", 1)
            .parse()
            .map_err(|_| SellerError::Invalid)?,
        currency: tag(e, "price", 2).into(),
    })
}
struct Revision<'a> {
    draft: ListingDraft,
    photos: &'a [PhotoRef],
    status: &'a str,
    category: crate::Category,
    published: u64,
    time: u64,
    now: u64,
}
impl SellerDesk {
    pub fn new() -> Self {
        Self {
            keys: Keys::generate(),
            created: 0,
        }
    }
    /// Restore a desk from a caller-owned key. This does not persist the secret.
    pub fn from_keys(keys: Keys) -> Self {
        Self { keys, created: 0 }
    }
    pub(crate) fn chat_keys(&self) -> &Keys {
        &self.keys
    }
    pub fn author(&self) -> PublicKey {
        self.keys.public_key()
    }
    pub fn list(&self, db: &PersistentCatalog) -> Result<Vec<Event>, SellerError> {
        Ok(db.owned_heads(self.author(), 100)?)
    }
    pub fn get(&self, db: &PersistentCatalog, id: &str) -> Result<Event, SellerError> {
        db.owned_head(self.author(), id)?
            .ok_or(SellerError::NotOwned)
    }
    fn sign(&self, r: Revision<'_>) -> Result<Event, SellerError> {
        let d = r.draft;
        let price = d.price.to_string();
        let published = r.published.to_string();
        let mut tags = vec![
            Tag::parse(["d", d.id.as_str()]),
            Tag::parse(["title", d.title.as_str()]),
            Tag::parse(["location", d.city.as_str()]),
            Tag::parse(["price", price.as_str(), d.currency.as_str()]),
            Tag::parse(["status", r.status]),
            Tag::parse(["pm-category", r.category.code()]),
            Tag::parse(["published_at", published.as_str()]),
        ]
        .into_iter()
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| SellerError::Invalid)?;
        for p in r.photos {
            tags.push(
                Tag::parse(["pm-photo", p.main.as_str(), p.thumbnail.as_str()])
                    .map_err(|_| SellerError::Invalid)?,
            );
        }
        let e = EventBuilder::new(Kind::from(30402u16), d.description)
            .tags(tags)
            .custom_created_at(Timestamp::from_secs(r.time))
            .finalize(&self.keys)
            .map_err(|_| SellerError::Invalid)?;
        validate_received_json(&e.as_json(), r.now).map_err(|_| SellerError::Invalid)?;
        Ok(e)
    }
    pub fn create(
        &mut self,
        db: &mut PersistentCatalog,
        draft: ListingDraft,
        photo: Option<&PhotoManifest>,
        now: u64,
    ) -> Result<Event, SellerError> {
        self.create_categorized(db, draft, photo, crate::Category::Other, now)
    }
    pub fn create_categorized(
        &mut self,
        db: &mut PersistentCatalog,
        draft: ListingDraft,
        photo: Option<&PhotoManifest>,
        category: crate::Category,
        now: u64,
    ) -> Result<Event, SellerError> {
        self.create_gallery(
            db,
            draft,
            photo.map(std::slice::from_ref).unwrap_or(&[]),
            category,
            now,
        )
    }
    pub fn create_gallery(
        &mut self,
        db: &mut PersistentCatalog,
        mut draft: ListingDraft,
        photo: &[PhotoManifest],
        category: crate::Category,
        now: u64,
    ) -> Result<Event, SellerError> {
        if self.created >= 20 || db.owned_identity_count(self.author())? >= 20 {
            return Err(SellerError::Limit);
        }
        draft.id = Keys::generate().public_key().to_hex();
        let photos = refs(photo);
        let e = self.sign(Revision {
            draft,
            photos: &photos,
            status: "active",
            category,
            published: now,
            time: now,
            now,
        })?;
        if db.ingest(&e.as_json(), now)? != StoreOutcome::Added {
            return Err(SellerError::Conflict);
        }
        self.created += 1;
        Ok(e)
    }
    pub fn edit(
        &mut self,
        db: &mut PersistentCatalog,
        id: &str,
        draft: ListingDraft,
        photo: Option<&PhotoManifest>,
        now: u64,
    ) -> Result<Event, SellerError> {
        self.edit_categorized(db, id, draft, photo, None, now)
    }
    pub fn edit_categorized(
        &mut self,
        db: &mut PersistentCatalog,
        id: &str,
        draft: ListingDraft,
        photo: Option<&PhotoManifest>,
        category: Option<crate::Category>,
        now: u64,
    ) -> Result<Event, SellerError> {
        self.edit_gallery(
            db,
            id,
            draft,
            photo.map(std::slice::from_ref),
            category,
            now,
        )
    }
    pub fn edit_gallery(
        &mut self,
        db: &mut PersistentCatalog,
        id: &str,
        mut draft: ListingDraft,
        photo: Option<&[PhotoManifest]>,
        category: Option<crate::Category>,
        now: u64,
    ) -> Result<Event, SellerError> {
        let old = self.get(db, id)?;
        if tag(&old, "status", 1) == "sold" {
            return Err(SellerError::Conflict);
        }
        draft.id = tag(&old, "d", 1).into();
        let v = validate_received_json(&old.as_json(), now).map_err(|_| SellerError::Invalid)?;
        let replacement = refs(photo.unwrap_or(&[]));
        let photos = if photo.is_some() {
            &replacement[..]
        } else {
            v.photos()
        };
        let published = tag(&old, "published_at", 1)
            .parse()
            .unwrap_or(old.created_at.as_secs());
        let e = self.sign(Revision {
            draft,
            photos,
            category: category.unwrap_or(v.category()),
            status: "active",
            published,
            time: revision_time(&old, now)?,
            now,
        })?;
        if db.ingest(&e.as_json(), now)? != StoreOutcome::Replaced {
            return Err(SellerError::Conflict);
        }
        Ok(e)
    }
    pub fn mark_sold(
        &mut self,
        db: &mut PersistentCatalog,
        id: &str,
        now: u64,
    ) -> Result<Event, SellerError> {
        let old = self.get(db, id)?;
        if tag(&old, "status", 1) == "sold" {
            return Err(SellerError::Conflict);
        }
        let v = validate_received_json(&old.as_json(), now).map_err(|_| SellerError::Invalid)?;
        let published = tag(&old, "published_at", 1)
            .parse()
            .unwrap_or(old.created_at.as_secs());
        let e = self.sign(Revision {
            draft: draft_from(&old)?,
            photos: v.photos(),
            category: v.category(),
            status: "sold",
            published,
            time: revision_time(&old, now)?,
            now,
        })?;
        if db.ingest(&e.as_json(), now)? != StoreOutcome::Replaced {
            return Err(SellerError::Conflict);
        }
        Ok(e)
    }
    pub fn delete(
        &mut self,
        db: &mut PersistentCatalog,
        id: &str,
        now: u64,
    ) -> Result<Event, SellerError> {
        let old = self.get(db, id)?;
        let address = format!("30402:{}:{}", self.author().to_hex(), tag(&old, "d", 1));
        let e = EventBuilder::new(Kind::from(5u16), "")
            .tags([Tag::parse(["a", address.as_str()]).map_err(|_| SellerError::Invalid)?])
            .custom_created_at(Timestamp::from_secs(revision_time(&old, now)?))
            .finalize(&self.keys)
            .map_err(|_| SellerError::Invalid)?;
        if db.ingest(&e.as_json(), now)? != StoreOutcome::DeletionRecorded {
            return Err(SellerError::Conflict);
        }
        Ok(e)
    }
}
