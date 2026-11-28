//! Strict experimental PeopleMarket ingress profile; not a full NIP-99 parser.
use nostr::prelude::*;
use std::collections::HashMap;
use std::fmt;

pub const MAX_EVENT_BYTES: usize = 65_536;
const MAX_TAGS: usize = 64;
const MAX_TAG_FIELDS: usize = 8;
const MAX_FIELD_BYTES: usize = 2048;
const MAX_FUTURE_SECONDS: u64 = 300;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ValidationError {
    TooLarge,
    MalformedJson,
    WrongKind,
    FutureTimestamp,
    InvalidTags,
    MissingField(&'static str),
    DuplicateField(&'static str),
    InvalidField(&'static str),
    BadSignature,
}

impl fmt::Display for ValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "invalid PeopleMarket event: {self:?}")
    }
}
impl std::error::Error for ValidationError {}

/// Only constructed by the validated ingress path; signed data is not mutable.
#[derive(Clone, Debug)]
pub struct ValidatedListing {
    event: Event,
    identifier: String,
    photos: Vec<PhotoRef>,
    category: crate::Category,
}

impl ValidatedListing {
    pub fn event(&self) -> &Event {
        &self.event
    }
    pub fn category(&self) -> crate::Category {
        self.category
    }
    pub fn photos(&self) -> &[PhotoRef] {
        &self.photos
    }
    pub fn identifier(&self) -> &str {
        &self.identifier
    }
}

/// A PeopleMarket experimental signed media tag: ["pm-photo", main SHA-256, thumbnail SHA-256].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PhotoRef {
    pub main: crate::BlobId,
    pub thumbnail: crate::BlobId,
}

fn parse_photos(event: &Event) -> Result<Vec<PhotoRef>, ValidationError> {
    let mut photos = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for t in event.tags.iter() {
        let p = t.as_slice();
        if p.first().is_none_or(|v| v != "pm-photo") {
            continue;
        }
        if p.len() != 3 || photos.len() >= 8 {
            return Err(ValidationError::InvalidField("pm-photo"));
        }
        let main =
            crate::BlobId::parse(&p[1]).map_err(|_| ValidationError::InvalidField("pm-photo"))?;
        let thumbnail =
            crate::BlobId::parse(&p[2]).map_err(|_| ValidationError::InvalidField("pm-photo"))?;
        if !seen.insert(main.clone()) {
            return Err(ValidationError::DuplicateField("pm-photo"));
        }
        photos.push(PhotoRef { main, thumbnail });
    }
    Ok(photos)
}
fn prohibited_char(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

fn short_text(value: &str) -> bool {
    !value.is_empty()
        && value.trim() == value
        && value.len() <= 480
        && value.chars().count() <= 120
        && !value.chars().any(prohibited_char)
}

fn valid_money(value: &str, currency: &str) -> bool {
    let (whole, fraction) = match value.split_once('.') {
        Some((w, f)) => (w, Some(f)),
        None => (value, None),
    };
    let digits = |s: &str, max: usize| {
        !s.is_empty() && s.len() <= max && s.bytes().all(|b| b.is_ascii_digit())
    };
    digits(whole, 12)
        && fraction.is_none_or(|f| digits(f, 8))
        && ((currency.len() == 3 && currency.bytes().all(|b| b.is_ascii_uppercase()))
            || matches!(currency, "btc" | "eth" | "sats"))
}

fn singleton(name: &str) -> Option<&'static str> {
    match name {
        "d" => Some("d"),
        "title" => Some("title"),
        "location" => Some("location"),
        "status" => Some("status"),
        "price" => Some("price"),
        "published_at" => Some("published_at"),
        "summary" => Some("summary"),
        "pm-category" => Some("pm-category"),
        _ => None,
    }
}

/// Validate untrusted JSON without normalizing signed bytes or accepting unsigned claims.
/// The caller provides a trusted current time; this does not implement rate limiting.
pub fn validate_received_json(
    json: &str,
    now_secs: u64,
) -> Result<ValidatedListing, ValidationError> {
    use ValidationError::*;
    if json.len() > MAX_EVENT_BYTES {
        return Err(TooLarge);
    }
    let event = Event::from_json(json).map_err(|_| MalformedJson)?;
    if event.kind != Kind::from(30402u16) {
        return Err(WrongKind);
    }
    if event.created_at.as_secs() > now_secs.saturating_add(MAX_FUTURE_SECONDS) {
        return Err(FutureTimestamp);
    }
    if event.content.len() > 16_384
        || event
            .content
            .chars()
            .any(|c| prohibited_char(c) && c != '\n' && c != '\t')
    {
        return Err(InvalidField("content"));
    }
    if event.tags.len() > MAX_TAGS {
        return Err(InvalidTags);
    }

    let mut fields: HashMap<&'static str, &[String]> = HashMap::new();
    for tag in event.tags.iter() {
        let data = tag.as_slice();
        if data.is_empty()
            || data.len() > MAX_TAG_FIELDS
            || data[0].is_empty()
            || data
                .iter()
                .any(|v| v.len() > MAX_FIELD_BYTES || v.chars().any(prohibited_char))
        {
            return Err(InvalidTags);
        }
        if let Some(name) = singleton(&data[0]) {
            if fields.insert(name, data).is_some() {
                return Err(DuplicateField(name));
            }
        }
    }

    let get = |name: &'static str| fields.get(name).copied().ok_or(MissingField(name));
    let identifier = get("d")?;
    if identifier.len() != 2
        || identifier[1].is_empty()
        || identifier[1].len() > 128
        || identifier[1].trim() != identifier[1]
    {
        return Err(InvalidField("d"));
    }
    for name in ["title", "location"] {
        let v = get(name)?;
        if v.len() != 2 || !short_text(&v[1]) {
            return Err(InvalidField(name));
        }
    }
    let price = get("price")?;
    if price.len() != 3 || !valid_money(&price[1], &price[2]) {
        return Err(InvalidField("price"));
    }
    if let Some(status) = fields.get("status") {
        if status.len() != 2 || !matches!(status[1].as_str(), "active" | "sold") {
            return Err(InvalidField("status"));
        }
    }
    if let Some(date) = fields.get("published_at") {
        if date.len() != 2
            || !date[1].bytes().all(|b| b.is_ascii_digit())
            || !date[1]
                .parse::<u64>()
                .is_ok_and(|t| t > 0 && t <= event.created_at.as_secs())
        {
            return Err(InvalidField("published_at"));
        }
    }
    if let Some(summary) = fields.get("summary") {
        if summary.len() != 2 || summary[1].trim().is_empty() {
            return Err(InvalidField("summary"));
        }
    }

    let category = match fields.get("pm-category") {
        None => crate::Category::Other,
        Some(v) if v.len() == 2 => {
            crate::Category::parse(&v[1]).ok_or(InvalidField("pm-category"))?
        }
        _ => return Err(InvalidField("pm-category")),
    };
    event.verify().map_err(|_| BadSignature)?;
    let identifier = identifier[1].clone();
    let photos = parse_photos(&event)?;
    Ok(ValidatedListing {
        event,
        identifier,
        photos,
        category,
    })
}
