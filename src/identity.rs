//! Experimental client-held proof of key possession. Private challenge events are not relay events.
use nostr::prelude::*;
use std::collections::HashMap;
use std::fmt;
const KIND: u16 = 28080;
const TTL: u64 = 60;
const MAX_PENDING: usize = 128;
const CONTENT: &str = "PeopleMarket laboratory authorization v1";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuthChallenge {
    pub audience: String,
    pub nonce: String,
    pub author: PublicKey,
    pub target: Option<EventId>,
    pub issued: u64,
    pub expires: u64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuthError {
    Invalid,
    Expired,
    Unknown,
    Limit,
}
impl fmt::Display for AuthError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "authorization: {self:?}")
    }
}
impl std::error::Error for AuthError {}
fn random_id() -> String {
    Keys::generate().public_key().to_hex()
}
fn canonical(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn tags(c: &AuthChallenge) -> Vec<Vec<String>> {
    vec![
        vec!["pm-audience".into(), c.audience.clone()],
        vec!["pm-nonce".into(), c.nonce.clone()],
        vec![
            "pm-purpose".into(),
            if c.target.is_some() {
                "publish"
            } else {
                "login"
            }
            .into(),
        ],
        vec![
            "pm-target".into(),
            c.target.map(|v| v.to_hex()).unwrap_or_default(),
        ],
    ]
}
impl AuthChallenge {
    pub fn sign(&self, keys: &Keys, now: u64) -> Result<Event, AuthError> {
        if self.author != keys.public_key()
            || !canonical(&self.audience)
            || !canonical(&self.nonce)
            || self.expires.checked_sub(self.issued) != Some(TTL)
            || now < self.issued
            || now > self.expires
        {
            return Err(AuthError::Invalid);
        }
        let tags = tags(self)
            .into_iter()
            .map(Tag::parse)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| AuthError::Invalid)?;
        EventBuilder::new(Kind::from(KIND), CONTENT)
            .tags(tags)
            .custom_created_at(Timestamp::from_secs(now))
            .finalize(keys)
            .map_err(|_| AuthError::Invalid)
    }
}
pub struct PortableAuth {
    audience: String,
    pending: HashMap<String, AuthChallenge>,
}
impl Default for PortableAuth {
    fn default() -> Self {
        Self::new()
    }
}
impl PortableAuth {
    pub fn new() -> Self {
        Self {
            audience: random_id(),
            pending: HashMap::new(),
        }
    }
    pub fn issue(
        &mut self,
        author: PublicKey,
        target: Option<EventId>,
        now: u64,
    ) -> Result<AuthChallenge, AuthError> {
        self.pending
            .retain(|_, c| c.issued <= now && now <= c.expires);
        if self.pending.len() >= MAX_PENDING
            || self.pending.values().filter(|c| c.author == author).count() >= 8
        {
            return Err(AuthError::Limit);
        }
        let c = AuthChallenge {
            audience: self.audience.clone(),
            nonce: random_id(),
            author,
            target,
            issued: now,
            expires: now.checked_add(TTL).ok_or(AuthError::Invalid)?,
        };
        if self.pending.contains_key(&c.nonce) {
            return Err(AuthError::Invalid);
        }
        self.pending.insert(c.nonce.clone(), c.clone());
        Ok(c)
    }
    /// Consumes the matching nonce only on valid proof. Returns the scoped public identity.
    pub fn consume(
        &mut self,
        raw: &str,
        now: u64,
    ) -> Result<(PublicKey, Option<EventId>), AuthError> {
        if raw.len() > 8192 {
            return Err(AuthError::Invalid);
        }
        let e = Event::from_json(raw).map_err(|_| AuthError::Invalid)?;
        if e.kind != Kind::from(KIND) || e.content != CONTENT || e.tags.len() != 4 {
            return Err(AuthError::Invalid);
        }
        let nonce = e
            .tags
            .iter()
            .find(|t| t.as_slice().first().is_some_and(|s| s == "pm-nonce"))
            .and_then(|t| t.as_slice().get(1))
            .ok_or(AuthError::Invalid)?;
        let c = self.pending.get(nonce).ok_or(AuthError::Unknown)?;
        if now < c.issued || now > c.expires {
            self.pending.remove(nonce);
            return Err(AuthError::Expired);
        }
        let at = e.created_at.as_secs();
        if e.pubkey != c.author
            || at < c.issued
            || at > c.expires
            || at > now.saturating_add(5)
            || !tags(c)
                .iter()
                .all(|tag| e.tags.iter().any(|t| t.as_slice() == tag.as_slice()))
            || e.verify().is_err()
        {
            return Err(AuthError::Invalid);
        }
        let result = (c.author, c.target);
        self.pending.remove(nonce);
        Ok(result)
    }
}
