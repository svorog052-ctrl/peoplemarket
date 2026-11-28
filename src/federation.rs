//! Restricted signed federation laboratory profile. Not a public Nostr relay.
use crate::{validate_received_json, PersistentCatalog, StoreError, StoreOutcome, MAX_EVENT_BYTES};
use nostr::prelude::*;
use std::collections::HashSet;

pub struct FederationCatalog {
    store: PersistentCatalog,
    authors: HashSet<PublicKey>,
}
impl FederationCatalog {
    pub fn open(
        path: impl AsRef<std::path::Path>,
        authors: HashSet<PublicKey>,
    ) -> Result<Self, StoreError> {
        if authors.is_empty() || authors.len() > 32 {
            return Err(StoreError::Limit);
        }
        Ok(Self {
            store: PersistentCatalog::open(path)?,
            authors,
        })
    }
    pub fn ingest(&mut self, raw: &str, now: u64) -> Result<StoreOutcome, StoreError> {
        if raw.len() > MAX_EVENT_BYTES {
            return Err(StoreError::Limit);
        }
        let e = Event::from_json(raw).map_err(|_| StoreError::Schema)?;
        if !self.authors.contains(&e.pubkey) {
            return Err(StoreError::Schema);
        }
        match e.kind.as_u16() {
            30402 => {
                let v = validate_received_json(raw, now)?;
                // Media federation will require a separate verified transport.
                if !v.photos().is_empty() {
                    return Err(StoreError::Schema);
                }
            }
            5 => {
                // Only an author's single address tombstone; exact-ID deletion
                // has incomplete historical mapping and is excluded in this profile.
                if !e.content.is_empty()
                    || e.tags.len() != 1
                    || !e.tags.iter().all(|t| {
                        let p = t.as_slice();
                        p.len() == 2
                            && p[0] == "a"
                            && p[1].starts_with(&format!("30402:{}:", e.pubkey.to_hex()))
                    })
                {
                    return Err(StoreError::InvalidDeletion);
                }
            }
            _ => return Err(StoreError::Schema),
        }
        self.store.ingest(raw, now)
    }
    pub fn snapshot(&self) -> Result<Vec<Event>, StoreError> {
        let mut out = Vec::new();
        let mut cursor = None;
        let mut bytes = 0usize;
        loop {
            let page = self.store.export_page(cursor.as_deref(), 100)?;
            let n = page.len();
            for e in page {
                if !self.authors.contains(&e.pubkey) {
                    return Err(StoreError::Schema);
                }
                bytes = bytes
                    .checked_add(e.as_json().len())
                    .ok_or(StoreError::Limit)?;
                if bytes > 8 * 1024 * 1024 || out.len() >= 1024 {
                    return Err(StoreError::Limit);
                }
                cursor = Some(e.id.to_hex());
                out.push(e);
            }
            if n < 100 {
                return Ok(out);
            }
        }
    }
    pub fn active(&self) -> Result<Vec<Event>, StoreError> {
        Ok(self
            .snapshot()?
            .into_iter()
            .filter(|e| {
                e.kind == Kind::from(30402u16)
                    && !e.tags.iter().any(|t| {
                        t.as_slice().first().is_some_and(|s| s == "status")
                            && t.as_slice().get(1).is_some_and(|s| s == "sold")
                    })
            })
            .collect())
    }
}
