//! Experimental durable local catalog. No network listener or public-user support.
use crate::{validate_received_json, ValidationError, MAX_EVENT_BYTES};
use nostr::prelude::*;
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use std::{fmt, path::Path};

#[derive(Debug)]
pub enum StoreError {
    Validation(ValidationError),
    Database(rusqlite::Error),
    InvalidDeletion,
    InvalidSearch,
    Limit,
    Schema,
}
impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "catalog: {self:?}")
    }
}
impl std::error::Error for StoreError {}
impl From<rusqlite::Error> for StoreError {
    fn from(e: rusqlite::Error) -> Self {
        Self::Database(e)
    }
}
impl From<ValidationError> for StoreError {
    fn from(e: ValidationError) -> Self {
        Self::Validation(e)
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoreOutcome {
    Added,
    Replaced,
    Duplicate,
    Stale,
    Deleted,
    DeletionRecorded,
}

pub struct PersistentCatalog {
    conn: Connection,
}
const SCHEMA: &str = "
CREATE TABLE heads (
  author TEXT NOT NULL, ident TEXT NOT NULL, event_id TEXT NOT NULL,
  created INTEGER NOT NULL, json TEXT, active INTEGER NOT NULL,
  title TEXT NOT NULL, city TEXT NOT NULL, description TEXT NOT NULL,
  PRIMARY KEY(author,ident)
);
CREATE UNIQUE INDEX heads_event ON heads(author,event_id);
CREATE TABLE address_deletions (
  author TEXT NOT NULL, ident TEXT NOT NULL, cutoff INTEGER NOT NULL,
  PRIMARY KEY(author,ident)
);
CREATE TABLE exact_deletions (
  author TEXT NOT NULL, event_id TEXT NOT NULL,
  PRIMARY KEY(author,event_id)
);
CREATE TABLE deletion_events (
  event_id TEXT PRIMARY KEY, author TEXT NOT NULL, created INTEGER NOT NULL, json TEXT NOT NULL
);
CREATE INDEX deletion_events_author ON deletion_events(author);
CREATE VIRTUAL TABLE search_index USING fts5(title, city, description, tokenize='unicode61');
CREATE TRIGGER heads_insert AFTER INSERT ON heads WHEN NEW.active=1 BEGIN
  INSERT INTO search_index(rowid,title,city,description) VALUES(NEW.rowid,NEW.title,NEW.city,NEW.description);
END;
CREATE TRIGGER heads_update AFTER UPDATE ON heads BEGIN
  DELETE FROM search_index WHERE rowid=OLD.rowid;
  INSERT INTO search_index(rowid,title,city,description) SELECT NEW.rowid,NEW.title,NEW.city,NEW.description WHERE NEW.active=1;
END;
CREATE TABLE sync_cursors (peer TEXT PRIMARY KEY, cursor TEXT NOT NULL); PRAGMA user_version=2;
";
fn i64_time(t: u64) -> Result<i64, StoreError> {
    i64::try_from(t).map_err(|_| StoreError::Limit)
}
fn clean_id(s: &str) -> bool {
    !s.is_empty() && s.len()<=128 && s.trim()==s && !s.chars().any(|c| c.is_control() || matches!(c,'\u{061c}'|'\u{200e}'|'\u{200f}'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
}
fn hex_id(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

impl PersistentCatalog {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, StoreError> {
        Self::init(Connection::open(path)?)
    }
    pub fn open_in_memory() -> Result<Self, StoreError> {
        Self::init(Connection::open_in_memory()?)
    }
    fn init(mut conn: Connection) -> Result<Self, StoreError> {
        conn.busy_timeout(std::time::Duration::from_secs(3))?;
        conn.execute_batch("PRAGMA secure_delete=ON; PRAGMA synchronous=FULL;")?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let version: i64 = tx.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        match version {
            0 => tx.execute_batch(SCHEMA)?,
            1 => tx.execute_batch("CREATE TABLE sync_cursors (peer TEXT PRIMARY KEY, cursor TEXT NOT NULL); PRAGMA user_version=2;")?,
            2 => {}
            _ => return Err(StoreError::Schema),
        }
        tx.commit()?;
        Ok(Self { conn })
    }
    /// Ingest listing or NIP-09 deletion. Caller must supply trusted current time.
    pub fn ingest(&mut self, json: &str, now: u64) -> Result<StoreOutcome, StoreError> {
        if json.len() > MAX_EVENT_BYTES {
            return Err(ValidationError::TooLarge.into());
        }
        let event = Event::from_json(json).map_err(|_| ValidationError::MalformedJson)?;
        if event.kind == Kind::from(5u16) {
            return self.delete(event, now);
        }
        let listing = validate_received_json(json, now)?;
        let e = listing.event();
        let author = e.pubkey.to_hex();
        let ident = listing.identifier();
        let id = e.id.to_hex();
        let time = i64_time(e.created_at.as_secs())?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let cutoff: Option<i64> = tx
            .query_row(
                "SELECT cutoff FROM address_deletions WHERE author=?1 AND ident=?2",
                params![author, ident],
                |r| r.get(0),
            )
            .optional()?;
        if cutoff.is_some_and(|c| time <= c) {
            return Ok(StoreOutcome::Deleted);
        }
        let exact: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM exact_deletions WHERE author=?1 AND event_id=?2)",
            params![author, id],
            |r| r.get(0),
        )?;
        let current: Option<(String, i64)> = tx
            .query_row(
                "SELECT event_id,created FROM heads WHERE author=?1 AND ident=?2",
                params![author, ident],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        if let Some((old, at)) = &current {
            if old == &id {
                return Ok(if exact {
                    StoreOutcome::Deleted
                } else {
                    StoreOutcome::Duplicate
                });
            }
            if *at > time || (*at == time && old < &id) {
                return Ok(if exact {
                    StoreOutcome::Deleted
                } else {
                    StoreOutcome::Stale
                });
            }
        } else {
            let author_count: i64 = tx.query_row(
                "SELECT count(*) FROM heads WHERE author=?1",
                [&author],
                |r| r.get(0),
            )?;
            let total: i64 = tx.query_row("SELECT count(*) FROM heads", [], |r| r.get(0))?;
            if author_count >= 1000 || total >= 100_000 {
                return Err(StoreError::Limit);
            }
        }
        let tag = |name: &str| {
            e.tags
                .iter()
                .find(|t| t.as_slice().first().is_some_and(|v| v == name))
                .and_then(|t| t.as_slice().get(1))
                .map(String::as_str)
                .unwrap_or("")
        };
        let active = !exact && tag("status") != "sold";
        let stored = if exact { None } else { Some(e.as_json()) };
        let (title, city, desc) = if exact {
            ("", "", "")
        } else {
            (tag("title"), tag("location"), e.content.as_str())
        };
        tx.execute("INSERT INTO heads(author,ident,event_id,created,json,active,title,city,description) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9) ON CONFLICT(author,ident) DO UPDATE SET event_id=excluded.event_id,created=excluded.created,json=excluded.json,active=excluded.active,title=excluded.title,city=excluded.city,description=excluded.description",params![author,ident,id,time,stored,active,title,city,desc])?;
        tx.commit()?;
        Ok(if exact {
            StoreOutcome::Deleted
        } else if current.is_some() {
            StoreOutcome::Replaced
        } else {
            StoreOutcome::Added
        })
    }
    fn delete(&mut self, e: Event, now: u64) -> Result<StoreOutcome, StoreError> {
        if e.created_at.as_secs() > now.saturating_add(300)
            || e.tags.len() > 64
            || e.content.len() > 16384
        {
            return Err(StoreError::InvalidDeletion);
        }
        e.verify().map_err(|_| ValidationError::BadSignature)?;
        let author = e.pubkey.to_hex();
        let time = i64_time(e.created_at.as_secs())?;
        let mut targets = std::collections::BTreeSet::new();
        for t in e.tags.iter() {
            let p = t.as_slice();
            if p.is_empty() || p.len() > 8 || p.iter().any(|v| v.len() > 2048) {
                return Err(StoreError::InvalidDeletion);
            }
            match p[0].as_str() {
                "e" => {
                    if p.len() < 2 || !hex_id(&p[1]) {
                        return Err(StoreError::InvalidDeletion);
                    }
                    targets.insert(("e", p[1].clone()));
                }
                "a" => {
                    let mut parts = p.get(1).ok_or(StoreError::InvalidDeletion)?.splitn(3, ':');
                    if parts.next() != Some("30402") || parts.next() != Some(author.as_str()) {
                        return Err(StoreError::InvalidDeletion);
                    }
                    let ident = parts
                        .next()
                        .filter(|v| clean_id(v))
                        .ok_or(StoreError::InvalidDeletion)?;
                    targets.insert(("a", ident.to_owned()));
                }
                _ => {}
            }
        }
        if targets.is_empty() {
            return Err(StoreError::InvalidDeletion);
        }
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let deletion_id = e.id.to_hex();
        let exists: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM deletion_events WHERE event_id=?1)",
            [&deletion_id],
            |r| r.get(0),
        )?;
        if exists {
            return Ok(StoreOutcome::Duplicate);
        }
        let count: i64 = tx.query_row(
            "SELECT count(*) FROM deletion_events WHERE author=?1",
            [&author],
            |r| r.get(0),
        )?;
        let total: i64 = tx.query_row("SELECT count(*) FROM deletion_events", [], |r| r.get(0))?;
        if count >= 2000 || total >= 200_000 {
            return Err(StoreError::Limit);
        }
        tx.execute(
            "INSERT INTO deletion_events(event_id,author,created,json) VALUES(?1,?2,?3,?4)",
            params![deletion_id, author, time, e.as_json()],
        )?;
        for (kind, target) in targets {
            if kind == "e" {
                tx.execute(
                    "INSERT OR IGNORE INTO exact_deletions(author,event_id) VALUES(?1,?2)",
                    params![author, target],
                )?;
                tx.execute("UPDATE heads SET json=NULL,active=0,title='',city='',description='' WHERE author=?1 AND event_id=?2",params![author,target])?;
            } else {
                tx.execute("INSERT INTO address_deletions(author,ident,cutoff) VALUES(?1,?2,?3) ON CONFLICT(author,ident) DO UPDATE SET cutoff=max(cutoff,excluded.cutoff)",params![author,target,time])?;
                tx.execute("UPDATE heads SET json=NULL,active=0,title='',city='',description='' WHERE author=?1 AND ident=?2 AND created<=?3",params![author,target,time])?;
            }
        }
        let count:i64=tx.query_row("SELECT (SELECT count(*) FROM exact_deletions WHERE author=?1)+(SELECT count(*) FROM address_deletions WHERE author=?1)",[&author],|r|r.get(0))?;
        let total:i64=tx.query_row("SELECT (SELECT count(*) FROM exact_deletions)+(SELECT count(*) FROM address_deletions)",[],|r|r.get(0))?;
        if count > 2000 || total > 200_000 {
            return Err(StoreError::Limit);
        }
        tx.commit()?;
        Ok(StoreOutcome::DeletionRecorded)
    }
    pub(crate) fn sync_cursor(&self, peer: &str) -> Result<Option<String>, StoreError> {
        Ok(self
            .conn
            .query_row(
                "SELECT cursor FROM sync_cursors WHERE peer=?1",
                [peer],
                |r| r.get(0),
            )
            .optional()?)
    }
    pub(crate) fn set_sync_cursor(
        &mut self,
        peer: &str,
        cursor: Option<&str>,
    ) -> Result<(), StoreError> {
        if let Some(cursor) = cursor {
            if !hex_id(cursor) || peer.len() > 128 {
                return Err(StoreError::Limit);
            }
            let tx = self
                .conn
                .transaction_with_behavior(TransactionBehavior::Immediate)?;
            tx.execute("INSERT INTO sync_cursors(peer,cursor) VALUES(?1,?2) ON CONFLICT(peer) DO UPDATE SET cursor=excluded.cursor",params![peer,cursor])?;
            let n: i64 = tx.query_row("SELECT count(*) FROM sync_cursors", [], |r| r.get(0))?;
            if n > 64 {
                return Err(StoreError::Limit);
            }
            tx.commit()?;
        } else {
            self.conn
                .execute("DELETE FROM sync_cursors WHERE peer=?1", [peer])?;
        }
        Ok(())
    }
    /// Page through signed visible/sold heads and deletion requests, ordered by event ID.
    /// This is a live export, not a transactionally consistent multi-page snapshot.
    pub fn export_page(&self, after: Option<&str>, limit: usize) -> Result<Vec<Event>, StoreError> {
        if limit == 0 || limit > 100 || after.is_some_and(|id| !hex_id(id)) {
            return Err(StoreError::Limit);
        }
        let mut stmt=self.conn.prepare("SELECT json FROM (SELECT event_id,json FROM heads WHERE json IS NOT NULL UNION ALL SELECT event_id,json FROM deletion_events) WHERE event_id>?1 ORDER BY event_id LIMIT ?2")?;
        let rows = stmt.query_map(params![after.unwrap_or(""), limit as i64], |r| {
            r.get::<_, String>(0)
        })?;
        let mut result = Vec::new();
        for row in rows {
            let event = Event::from_json(row?).map_err(|_| StoreError::Schema)?;
            event.verify().map_err(|_| StoreError::Schema)?;
            result.push(event);
        }
        Ok(result)
    }
    pub(crate) fn recent_snapshot(
        &self,
        listings: bool,
        deletes: bool,
        limit: usize,
    ) -> Result<Vec<Event>, StoreError> {
        let mut stmt=self.conn.prepare("SELECT json FROM (SELECT event_id,created,json FROM heads WHERE json IS NOT NULL AND ?1 UNION ALL SELECT event_id,created,json FROM deletion_events WHERE ?2) ORDER BY created DESC,event_id ASC LIMIT ?3")?;
        let rows = stmt.query_map(params![listings, deletes, limit as i64], |r| {
            r.get::<_, String>(0)
        })?;
        let mut result = Vec::new();
        for row in rows {
            let event = Event::from_json(row?).map_err(|_| StoreError::Schema)?;
            event.verify().map_err(|_| StoreError::Schema)?;
            result.push(event);
        }
        Ok(result)
    }
    /// Complete bounded active view for a trusted private replica; no private rows or tombstones.
    pub fn public_snapshot(&self) -> Result<Vec<Event>, StoreError> {
        let mut stmt = self
            .conn
            .prepare("SELECT json FROM heads WHERE active=1 ORDER BY event_id ASC LIMIT 1025")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        let mut out = Vec::new();
        for row in rows {
            if out.len() >= 1024 {
                return Err(StoreError::Limit);
            }
            let raw = row?;
            let e = Event::from_json(raw).map_err(|_| StoreError::Schema)?;
            e.verify().map_err(|_| StoreError::Schema)?;
            out.push(e);
        }
        Ok(out)
    }
    /// Recent active listings only; bounded, with signed-event verification.
    pub fn active_list(&self, limit: usize) -> Result<Vec<Event>, StoreError> {
        if limit == 0 || limit > 100 {
            return Err(StoreError::InvalidSearch);
        }
        let mut stmt = self.conn.prepare(
            "SELECT json FROM heads WHERE active=1 ORDER BY created DESC,event_id ASC LIMIT ?1",
        )?;
        let rows = stmt.query_map([limit as i64], |r| r.get::<_, String>(0))?;
        let mut out = Vec::new();
        for row in rows {
            let e = Event::from_json(row?).map_err(|_| StoreError::Schema)?;
            e.verify().map_err(|_| StoreError::Schema)?;
            out.push(e);
        }
        Ok(out)
    }
    pub fn active_by_id(&self, id: &str) -> Result<Option<Event>, StoreError> {
        if !hex_id(id) {
            return Ok(None);
        }
        let json: Option<String> = self
            .conn
            .query_row(
                "SELECT json FROM heads WHERE event_id=?1 AND active=1",
                [id],
                |r| r.get(0),
            )
            .optional()?;
        match json {
            Some(json) => {
                let e = Event::from_json(json).map_err(|_| StoreError::Schema)?;
                e.verify().map_err(|_| StoreError::Schema)?;
                Ok(Some(e))
            }
            None => Ok(None),
        }
    }
    pub(crate) fn owned_identity_count(&self, author: PublicKey) -> Result<usize, StoreError> {
        let n: i64 = self.conn.query_row(
            "SELECT count(*) FROM heads WHERE author=?1",
            [author.to_hex()],
            |r| r.get(0),
        )?;
        usize::try_from(n).map_err(|_| StoreError::Schema)
    }
    pub(crate) fn owned_heads(
        &self,
        author: PublicKey,
        limit: usize,
    ) -> Result<Vec<Event>, StoreError> {
        if limit == 0 || limit > 100 {
            return Err(StoreError::Limit);
        }
        let mut stmt=self.conn.prepare("SELECT json FROM heads WHERE author=?1 AND json IS NOT NULL ORDER BY created DESC,event_id ASC LIMIT ?2")?;
        let rows = stmt.query_map(params![author.to_hex(), limit as i64], |r| {
            r.get::<_, String>(0)
        })?;
        let mut out = Vec::new();
        for row in rows {
            let e = Event::from_json(row?).map_err(|_| StoreError::Schema)?;
            e.verify().map_err(|_| StoreError::Schema)?;
            out.push(e);
        }
        Ok(out)
    }
    pub(crate) fn owned_head(
        &self,
        author: PublicKey,
        id: &str,
    ) -> Result<Option<Event>, StoreError> {
        if !hex_id(id) {
            return Ok(None);
        }
        let json: Option<String> = self
            .conn
            .query_row(
                "SELECT json FROM heads WHERE author=?1 AND event_id=?2 AND json IS NOT NULL",
                params![author.to_hex(), id],
                |r| r.get(0),
            )
            .optional()?;
        match json {
            Some(json) => {
                let e = Event::from_json(json).map_err(|_| StoreError::Schema)?;
                e.verify().map_err(|_| StoreError::Schema)?;
                Ok(Some(e))
            }
            None => Ok(None),
        }
    }
    pub fn active_by_address(
        &self,
        author: PublicKey,
        ident: &str,
    ) -> Result<Option<Event>, StoreError> {
        if !clean_id(ident) {
            return Ok(None);
        }
        let json: Option<String> = self
            .conn
            .query_row(
                "SELECT json FROM heads WHERE author=?1 AND ident=?2 AND active=1",
                params![author.to_hex(), ident],
                |r| r.get(0),
            )
            .optional()?;
        json.map(|j| {
            let e = Event::from_json(j).map_err(|_| StoreError::Schema)?;
            e.verify().map_err(|_| StoreError::Schema)?;
            Ok(e)
        })
        .transpose()
    }
    /// Filter before limiting results. Integer bounds compare exact decimal strings; price sorting requires a currency.
    pub fn filtered(
        &self,
        f: &crate::CatalogFilter,
        limit: usize,
    ) -> Result<Vec<Event>, StoreError> {
        self.filtered_visible(f, limit, &std::collections::HashSet::new())
    }
    pub fn filtered_visible(
        &self,
        f: &crate::CatalogFilter,
        limit: usize,
        hidden: &std::collections::HashSet<(String, String)>,
    ) -> Result<Vec<Event>, StoreError> {
        use crate::SortOrder;
        if hidden.len() > 1024 {
            return Err(StoreError::Limit);
        }
        if limit == 0
            || limit > 100
            || f.min_price.is_some_and(|v| v > 999999999999)
            || f.max_price.is_some_and(|v| v > 999999999999)
            || matches!((f.min_price,f.max_price),(Some(a),Some(b)) if a>b)
        {
            return Err(StoreError::InvalidSearch);
        }
        let currency = f.currency.as_deref();
        if currency.is_some_and(|c| c.len() != 3 || !c.bytes().all(|b| b.is_ascii_uppercase()))
            || (currency.is_none()
                && (f.min_price.is_some()
                    || f.max_price.is_some()
                    || matches!(f.sort, SortOrder::PriceAsc | SortOrder::PriceDesc)))
        {
            return Err(StoreError::InvalidSearch);
        }
        let expr = |q: &str| -> Result<String, StoreError> {
            if q.len() > 256 || q.chars().any(char::is_control) {
                return Err(StoreError::InvalidSearch);
            }
            let tokens: Vec<_> = q.split_whitespace().collect();
            if tokens.len() > 12 || tokens.iter().any(|t| !t.chars().any(char::is_alphanumeric)) {
                return Err(StoreError::InvalidSearch);
            }
            Ok(tokens
                .iter()
                .map(|t| format!("\"{}\"", t.replace('"', "\"\"")))
                .collect::<Vec<_>>()
                .join(" AND "))
        };
        let q = expr(&f.query)?;
        let city = expr(&f.city)?;
        let expression = match (q.is_empty(), city.is_empty()) {
            (true, true) => String::new(),
            (false, true) => q,
            (true, false) => format!("city : ({city})"),
            (false, false) => format!("({q}) AND city : ({city})"),
        };
        let (from, search, rank) = if expression.is_empty() {
            ("heads", "?1 IS NOT NULL", "heads.created DESC")
        } else {
            (
                "search_index JOIN heads ON heads.rowid=search_index.rowid",
                "search_index MATCH ?1",
                "bm25(search_index),heads.created DESC",
            )
        };
        let price="(SELECT json_extract(value,'$[1]') FROM json_each(heads.json,'$.tags') WHERE json_extract(value,'$[0]')='price' LIMIT 1)";
        let curr="(SELECT json_extract(value,'$[2]') FROM json_each(heads.json,'$.tags') WHERE json_extract(value,'$[0]')='price' LIMIT 1)";
        let category="coalesce((SELECT json_extract(value,'$[1]') FROM json_each(heads.json,'$.tags') WHERE json_extract(value,'$[0]')='pm-category' LIMIT 1),'other')";
        let exact=format!("(printf('%012d',CAST({price} AS INTEGER)) || substr((CASE WHEN instr({price},'.')>0 THEN substr({price},instr({price},'.')+1) ELSE '' END)||'00000000',1,8))");
        let order = match f.sort {
            SortOrder::Relevance => rank.to_owned(),
            SortOrder::Newest => "heads.created DESC".into(),
            SortOrder::PriceAsc => format!("{exact} ASC,heads.created DESC"),
            SortOrder::PriceDesc => format!("{exact} DESC,heads.created DESC"),
        };
        let sql=format!("SELECT heads.json FROM {from} WHERE heads.active=1 AND {search} AND NOT EXISTS (SELECT 1 FROM json_each(?7) h WHERE json_extract(h.value,'$[0]')=heads.author AND json_extract(h.value,'$[1]')=heads.ident) AND (?2 IS NULL OR {category}=?2) AND (?3 IS NULL OR {curr}=?3) AND (?4 IS NULL OR {exact}>=?4) AND (?5 IS NULL OR {exact}<=?5) ORDER BY {order},heads.event_id ASC LIMIT ?6");
        let bound = |n: u64| format!("{n:012}00000000");
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(
            params![
                expression,
                f.category.map(|c| c.code()),
                currency,
                f.min_price.map(bound),
                f.max_price.map(bound),
                limit as i64,
                serde_json::to_string(&hidden.iter().collect::<Vec<_>>())
                    .map_err(|_| StoreError::Schema)?
            ],
            |r| r.get::<_, String>(0),
        )?;
        let mut out = Vec::new();
        for row in rows {
            let e = Event::from_json(row?).map_err(|_| StoreError::Schema)?;
            e.verify().map_err(|_| StoreError::Schema)?;
            out.push(e);
        }
        Ok(out)
    }
    /// Literal token search, not arbitrary FTS query syntax. Returns active signed claims only.
    pub fn search(&self, query: &str, limit: usize) -> Result<Vec<Event>, StoreError> {
        if query.len() > 256 || limit == 0 || limit > 100 {
            return Err(StoreError::InvalidSearch);
        }
        let tokens: Vec<&str> = query.split_whitespace().collect();
        if tokens.is_empty()
            || tokens.len() > 12
            || tokens.iter().any(|t| !t.chars().any(char::is_alphanumeric))
        {
            return Err(StoreError::InvalidSearch);
        }
        let expression = tokens
            .iter()
            .map(|t| format!("\"{}\"", t.replace('"', "\"\"")))
            .collect::<Vec<_>>()
            .join(" AND ");
        let mut stmt=self.conn.prepare("SELECT heads.json FROM search_index JOIN heads ON heads.rowid=search_index.rowid WHERE search_index MATCH ?1 AND heads.active=1 ORDER BY bm25(search_index),heads.created DESC,heads.event_id ASC LIMIT ?2")?;
        let rows = stmt.query_map(params![expression, limit as i64], |r| r.get::<_, String>(0))?;
        let mut result = Vec::new();
        for row in rows {
            let json = row?;
            let event = Event::from_json(&json).map_err(|_| StoreError::Schema)?;
            event.verify().map_err(|_| StoreError::Schema)?;
            result.push(event);
        }
        Ok(result)
    }
}
