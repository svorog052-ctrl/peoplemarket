use nostr::prelude::*;
use peoplemarket_core::{
    validate_chat_text, ApprovedPhotos, BlobId, PhotoManifest, PhotoRef, SellerDesk,
};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use std::error::Error;
use std::path::Path;
type Result<T> = std::result::Result<T, Box<dyn Error + Send + Sync>>;
pub struct ChatThread {
    pub id: i64,
    pub buyer: String,
    pub seller: String,
    pub ident: String,
    pub unread: i64,
}
impl ChatThread {
    pub fn peer<'a>(&'a self, owner: &str) -> &'a str {
        if self.buyer == owner {
            &self.seller
        } else {
            &self.buyer
        }
    }
}
fn insert_chat(
    tx: &rusqlite::Transaction<'_>,
    thread: i64,
    recipient: &str,
    e: &Event,
) -> Result<bool> {
    let n: i64 = tx.query_row(
        "SELECT count(*) FROM chat_messages WHERE thread=?1",
        [thread],
        |r| r.get(0),
    )?;
    let total: i64 = tx.query_row("SELECT count(*) FROM chat_messages", [], |r| r.get(0))?;
    if n >= 100 || total >= 6400 {
        return Ok(false);
    }
    tx.execute(
        "INSERT INTO chat_messages(thread,recipient,event_id,event) VALUES(?1,?2,?3,?4)",
        params![thread, recipient, e.id.to_hex(), e.as_json()],
    )?;
    Ok(true)
}
pub struct LabMeta {
    conn: Connection,
}
impl LabMeta {
    pub fn open(path: &Path) -> Result<Self> {
        let conn = Connection::open(path)?;
        conn.busy_timeout(std::time::Duration::from_secs(3))?;
        conn.execute_batch("PRAGMA synchronous=FULL; CREATE TABLE IF NOT EXISTS accounts (pubkey TEXT PRIMARY KEY); CREATE TABLE IF NOT EXISTS approvals (main TEXT NOT NULL, thumb TEXT NOT NULL, PRIMARY KEY(main,thumb)); CREATE TABLE IF NOT EXISTS settings (name TEXT PRIMARY KEY); CREATE TABLE IF NOT EXISTS favorites (id INTEGER PRIMARY KEY AUTOINCREMENT,owner TEXT NOT NULL,author TEXT NOT NULL,ident TEXT NOT NULL,UNIQUE(owner,author,ident)); CREATE TABLE IF NOT EXISTS chat_threads(id INTEGER PRIMARY KEY AUTOINCREMENT,buyer TEXT NOT NULL,seller TEXT NOT NULL,ident TEXT NOT NULL,UNIQUE(buyer,seller,ident)); CREATE TABLE IF NOT EXISTS chat_messages(id INTEGER PRIMARY KEY AUTOINCREMENT,thread INTEGER NOT NULL,recipient TEXT NOT NULL,event_id TEXT NOT NULL UNIQUE,event TEXT NOT NULL,is_read INTEGER NOT NULL DEFAULT 0); CREATE INDEX IF NOT EXISTS chat_thread_idx ON chat_messages(thread,id); CREATE INDEX IF NOT EXISTS chat_unread_idx ON chat_messages(recipient,is_read); CREATE TABLE IF NOT EXISTS reports(id INTEGER PRIMARY KEY AUTOINCREMENT,reporter TEXT NOT NULL,author TEXT NOT NULL,ident TEXT NOT NULL,event_id TEXT NOT NULL,reason TEXT NOT NULL,created INTEGER NOT NULL,event TEXT NOT NULL,status TEXT NOT NULL DEFAULT 'pending',UNIQUE(reporter,event_id)); CREATE TABLE IF NOT EXISTS local_hides(author TEXT NOT NULL,ident TEXT NOT NULL,hide_id INTEGER NOT NULL,PRIMARY KEY(author,ident)); CREATE TABLE IF NOT EXISTS appeals(id INTEGER PRIMARY KEY AUTOINCREMENT,author TEXT NOT NULL,ident TEXT NOT NULL,event_id TEXT NOT NULL,hide_id INTEGER NOT NULL,created INTEGER NOT NULL,status TEXT NOT NULL DEFAULT 'pending',UNIQUE(author,hide_id)); CREATE TABLE IF NOT EXISTS trade_claims(thread INTEGER NOT NULL,actor TEXT NOT NULL,revision TEXT NOT NULL,event TEXT NOT NULL,PRIMARY KEY(thread,actor)); CREATE TABLE IF NOT EXISTS moderation_log(id INTEGER PRIMARY KEY AUTOINCREMENT,target INTEGER NOT NULL,action TEXT NOT NULL,created INTEGER NOT NULL);")?;
        Ok(Self { conn })
    }
    pub fn register(&mut self, public: &str) -> Result<bool> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let n: i64 = tx.query_row("SELECT count(*) FROM accounts", [], |r| r.get(0))?;
        if n >= 32 {
            return Ok(false);
        }
        let changed = tx.execute(
            "INSERT OR IGNORE INTO accounts(pubkey) VALUES(?1)",
            [public],
        )?;
        tx.commit()?;
        Ok(changed == 1)
    }
    pub fn registered(&self, public: &str) -> Result<bool> {
        Ok(self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM accounts WHERE pubkey=?1)",
            [public],
            |r| r.get(0),
        )?)
    }
    pub fn record_photo(&mut self, p: &PhotoManifest) -> Result<()> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT OR IGNORE INTO approvals(main,thumb) VALUES(?1,?2)",
            params![p.main.as_str(), p.thumbnail.as_str()],
        )?;
        let n: i64 = tx.query_row("SELECT count(*) FROM approvals", [], |r| r.get(0))?;
        if n > 2000 {
            return Err("approval quota reached".into());
        }
        tx.commit()?;
        Ok(())
    }
    pub fn approvals(&self) -> Result<ApprovedPhotos> {
        let mut stmt = self
            .conn
            .prepare("SELECT main,thumb FROM approvals LIMIT 2001")?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        let mut a = ApprovedPhotos::default();
        for (i, row) in rows.enumerate() {
            if i >= 2000 {
                return Err("approval quota exceeded".into());
            }
            let (main, thumb) = row?;
            a.restore_approval(PhotoRef {
                main: BlobId::parse(&main)?,
                thumbnail: BlobId::parse(&thumb)?,
            });
        }
        Ok(a)
    }
    pub fn add_favorite(&mut self, owner: &str, author: &str, ident: &str) -> Result<bool> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT OR IGNORE INTO favorites(owner,author,ident) VALUES(?1,?2,?3)",
            params![owner, author, ident],
        )?;
        let n: i64 = tx.query_row(
            "SELECT count(*) FROM favorites WHERE owner=?1",
            [owner],
            |r| r.get(0),
        )?;
        if n > 100 {
            return Ok(false);
        }
        tx.commit()?;
        Ok(true)
    }
    pub fn remove_favorite(&self, owner: &str, id: i64) -> Result<bool> {
        Ok(self.conn.execute(
            "DELETE FROM favorites WHERE owner=?1 AND id=?2",
            params![owner, id],
        )? == 1)
    }
    pub fn favorites(&self, owner: &str) -> Result<Vec<(i64, String, String)>> {
        let mut stmt = self.conn.prepare(
            "SELECT id,author,ident FROM favorites WHERE owner=?1 ORDER BY id DESC LIMIT 100",
        )?;
        let rows = stmt.query_map([owner], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }
    pub fn threads(&self, owner: &str) -> Result<Vec<ChatThread>> {
        let mut stmt=self.conn.prepare("SELECT t.id,t.buyer,t.seller,t.ident,(SELECT count(*) FROM chat_messages m WHERE m.thread=t.id AND m.recipient=?1 AND m.is_read=0) FROM chat_threads t WHERE t.buyer=?1 OR t.seller=?1 ORDER BY (SELECT max(m.id) FROM chat_messages m WHERE m.thread=t.id) DESC LIMIT 256")?;
        let rows = stmt.query_map([owner], |r| {
            Ok(ChatThread {
                id: r.get(0)?,
                buyer: r.get(1)?,
                seller: r.get(2)?,
                ident: r.get(3)?,
                unread: r.get(4)?,
            })
        })?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }
    pub fn thread(&self, owner: &str, id: i64) -> Result<Option<ChatThread>> {
        Ok(self.conn.query_row("SELECT t.id,t.buyer,t.seller,t.ident,(SELECT count(*) FROM chat_messages m WHERE m.thread=t.id AND m.recipient=?1 AND m.is_read=0) FROM chat_threads t WHERE t.id=?2 AND (t.buyer=?1 OR t.seller=?1)",params![owner,id],|r|Ok(ChatThread{id:r.get(0)?,buyer:r.get(1)?,seller:r.get(2)?,ident:r.get(3)?,unread:r.get(4)?})).optional()?)
    }
    pub fn unread(&self, owner: &str) -> Result<i64> {
        Ok(self.conn.query_row(
            "SELECT count(*) FROM chat_messages WHERE recipient=?1 AND is_read=0",
            [owner],
            |r| r.get(0),
        )?)
    }
    pub fn start_chat(
        &mut self,
        desk: &SellerDesk,
        seller: PublicKey,
        ident: &str,
        text: &str,
        now: u64,
    ) -> Result<Option<i64>> {
        let buyer = desk.author().to_hex();
        let seller_hex = seller.to_hex();
        if buyer == seller_hex
            || !self.registered(&seller_hex)?
            || !self.registered(&buyer)?
            || !validate_chat_text(text)
        {
            return Ok(None);
        }
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT OR IGNORE INTO chat_threads(buyer,seller,ident) VALUES(?1,?2,?3)",
            params![buyer, seller_hex, ident],
        )?;
        let n: i64 = tx.query_row("SELECT count(*) FROM chat_threads", [], |r| r.get(0))?;
        if n > 256 {
            return Ok(None);
        }
        let id: i64 = tx.query_row(
            "SELECT id FROM chat_threads WHERE buyer=?1 AND seller=?2 AND ident=?3",
            params![buyer, seller_hex, ident],
            |r| r.get(0),
        )?;
        let e = desk.seal_message(seller, id, text, now)?;
        if !insert_chat(&tx, id, &seller_hex, &e)? {
            return Ok(None);
        }
        tx.commit()?;
        Ok(Some(id))
    }
    pub fn reply_chat(&mut self, desk: &SellerDesk, id: i64, text: &str, now: u64) -> Result<bool> {
        let owner = desk.author().to_hex();
        let Some(t) = self.thread(&owner, id)? else {
            return Ok(false);
        };
        let peer = PublicKey::parse(t.peer(&owner))?;
        let e = desk.seal_message(peer, id, text, now)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if !insert_chat(&tx, id, &peer.to_hex(), &e)? {
            return Ok(false);
        }
        tx.commit()?;
        Ok(true)
    }
    pub fn messages(&self, desk: &SellerDesk, id: i64) -> Result<Option<Vec<(bool, String)>>> {
        let owner = desk.author().to_hex();
        let Some(t) = self.thread(&owner, id)? else {
            return Ok(None);
        };
        let peer = PublicKey::parse(t.peer(&owner))?;
        let mut stmt = self
            .conn
            .prepare("SELECT event FROM chat_messages WHERE thread=?1 ORDER BY id ASC LIMIT 100")?;
        let rows = stmt.query_map([id], |r| r.get::<_, String>(0))?;
        let mut result = Vec::new();
        for row in rows {
            let e = Event::from_json(row?)?;
            let text = desk.open_message(&e, peer, id)?;
            result.push((e.pubkey == desk.author(), text));
        }
        Ok(Some(result))
    }
    pub fn mark_read(&self, owner: &str, id: i64) -> Result<bool> {
        if self.thread(owner, id)?.is_none() {
            return Ok(false);
        }
        self.conn.execute(
            "UPDATE chat_messages SET is_read=1 WHERE thread=?1 AND recipient=?2",
            params![id, owner],
        )?;
        Ok(true)
    }
    pub fn hidden(&self) -> Result<std::collections::HashSet<(String, String)>> {
        let mut stmt = self
            .conn
            .prepare("SELECT author,ident FROM local_hides LIMIT 1025")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        let mut out = std::collections::HashSet::new();
        for row in rows {
            out.insert(row?);
            if out.len() > 1024 {
                return Err("hide limit exceeded".into());
            }
        }
        Ok(out)
    }
    pub fn is_hidden(&self, e: &Event) -> Result<bool> {
        let ident = e
            .tags
            .iter()
            .find(|t| t.as_slice().first().is_some_and(|s| s == "d"))
            .and_then(|t| t.as_slice().get(1))
            .ok_or("missing address")?;
        Ok(self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM local_hides WHERE author=?1 AND ident=?2)",
            params![e.pubkey.to_hex(), ident],
            |r| r.get(0),
        )?)
    }
    pub fn report(&mut self, owner: &str, e: &Event, reason: &str, now: u64) -> Result<bool> {
        if !matches!(reason, "fraud" | "prohibited" | "spam" | "other")
            || owner == e.pubkey.to_hex()
            || !self.registered(owner)?
            || self.is_hidden(e)?
        {
            return Ok(false);
        }
        let ident = e
            .tags
            .iter()
            .find(|t| t.as_slice().first().is_some_and(|s| s == "d"))
            .and_then(|t| t.as_slice().get(1))
            .ok_or("missing address")?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let n: i64 = tx.query_row(
            "SELECT count(*) FROM reports WHERE reporter=?1",
            [owner],
            |r| r.get(0),
        )?;
        let total: i64 = tx.query_row("SELECT count(*) FROM reports", [], |r| r.get(0))?;
        if n >= 32 || total >= 1024 {
            return Ok(false);
        }
        let changed=tx.execute("INSERT OR IGNORE INTO reports(reporter,author,ident,event_id,reason,created,event) VALUES(?1,?2,?3,?4,?5,?6,?7)",params![owner,e.pubkey.to_hex(),ident,e.id.to_hex(),reason,now as i64,e.as_json()])?;
        tx.commit()?;
        Ok(changed == 1)
    }
    pub fn my_reports(&self, owner: &str) -> Result<Vec<(i64, String, String)>> {
        let mut stmt = self.conn.prepare(
            "SELECT id,reason,status FROM reports WHERE reporter=?1 ORDER BY id DESC LIMIT 32",
        )?;
        let rows = stmt.query_map([owner], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }
    pub fn appeal(&mut self, owner: &str, e: &Event, now: u64) -> Result<bool> {
        if owner != e.pubkey.to_hex() || !self.registered(owner)? || !self.is_hidden(e)? {
            return Ok(false);
        }
        let ident = e
            .tags
            .iter()
            .find(|t| t.as_slice().first().is_some_and(|s| s == "d"))
            .and_then(|t| t.as_slice().get(1))
            .ok_or("missing address")?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let n: i64 = tx.query_row(
            "SELECT count(*) FROM appeals WHERE author=?1",
            [owner],
            |r| r.get(0),
        )?;
        if n >= 32 {
            return Ok(false);
        }
        let changed = tx.execute(
            "INSERT OR IGNORE INTO appeals(author,ident,event_id,hide_id,created) SELECT ?1,?2,?3,hide_id,?4 FROM local_hides WHERE author=?1 AND ident=?2",
            params![owner, ident, e.id.to_hex(), now as i64],
        )?;
        tx.commit()?;
        Ok(changed == 1)
    }
    pub fn operator_list(&self) -> Result<()> {
        let mut stmt = self.conn.prepare(
            "SELECT id,author,event_id,reason,status FROM reports ORDER BY id DESC LIMIT 1024",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
            ))
        })?;
        for row in rows {
            let (id, author, event, reason, status) = row?;
            println!("report {id} author={author} event={event} reason={reason} status={status}");
        }
        let mut stmt = self
            .conn
            .prepare("SELECT id,author,event_id,status FROM appeals ORDER BY id DESC LIMIT 1024")?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
            ))
        })?;
        for row in rows {
            let (id, author, event, status) = row?;
            println!("appeal {id} author={author} event={event} status={status}");
        }
        Ok(())
    }
    pub fn operator_evidence(&self, id: i64) -> Result<()> {
        let json: String =
            self.conn
                .query_row("SELECT event FROM reports WHERE id=?1", [id], |r| r.get(0))?;
        let e = Event::from_json(&json)?;
        e.verify()?;
        // JSON escapes control characters. The operator must independently inspect the evidence.
        println!("{}", e.as_json());
        Ok(())
    }
    pub fn operator_decide(&mut self, id: i64, action: &str, now: u64) -> Result<bool> {
        if !matches!(action, "hide" | "dismiss" | "restore" | "deny-appeal") {
            return Ok(false);
        }
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if matches!(action, "hide" | "dismiss") {
            let row: Option<(String, String)> = tx
                .query_row(
                    "SELECT author,ident FROM reports WHERE id=?1 AND status='pending'",
                    [id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            let Some((author, ident)) = row else {
                return Ok(false);
            };
            if action == "hide" {
                tx.execute(
                    "INSERT OR IGNORE INTO local_hides(author,ident,hide_id) VALUES(?1,?2,?3)",
                    params![author, ident, id],
                )?;
            }
            tx.execute(
                "UPDATE reports SET status=?2 WHERE id=?1",
                params![id, action],
            )?;
        } else {
            let row: Option<(String, String)> = tx
                .query_row(
                    "SELECT author,ident FROM appeals WHERE id=?1 AND status='pending'",
                    [id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            let Some((author, ident)) = row else {
                return Ok(false);
            };
            if action == "restore" {
                tx.execute(
                    "DELETE FROM local_hides WHERE author=?1 AND ident=?2 AND hide_id=(SELECT hide_id FROM appeals WHERE id=?3)",
                    params![author, ident,id],
                )?;
            }
            tx.execute(
                "UPDATE appeals SET status=?2 WHERE id=?1",
                params![id, action],
            )?;
        }
        tx.execute(
            "INSERT INTO moderation_log(target,action,created) VALUES(?1,?2,?3)",
            params![id, action, now as i64],
        )?;
        tx.commit()?;
        Ok(true)
    }
    /// Each participant may update their own attestation until both agree on the same revision.
    pub fn trade_status(&self, t: &ChatThread) -> Result<(Option<String>, Option<String>)> {
        let mut stmt = self
            .conn
            .prepare("SELECT actor,revision,event FROM trade_claims WHERE thread=?1")?;
        let rows = stmt.query_map([t.id], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?;
        let mut buyer = None;
        let mut seller = None;
        for row in rows {
            let (actor, revision, json) = row?;
            let (slot, peer) = if actor == t.buyer {
                (&mut buyer, &t.seller)
            } else if actor == t.seller {
                (&mut seller, &t.buyer)
            } else {
                return Err("invalid claim actor".into());
            };
            let e = Event::from_json(&json)?;
            if !peoplemarket_core::verify_test_trade(
                &e,
                PublicKey::parse(&actor)?,
                PublicKey::parse(peer)?,
                t.id,
                EventId::from_hex(&revision)?,
            ) {
                return Err("invalid claim signature".into());
            }
            *slot = Some(revision);
        }
        Ok((buyer, seller))
    }
    pub fn confirm_trade(
        &mut self,
        desk: &SellerDesk,
        t: &ChatThread,
        revision: EventId,
        now: u64,
    ) -> Result<bool> {
        let actor = desk.author().to_hex();
        let Some(actual) = self.thread(&actor, t.id)? else {
            return Ok(false);
        };
        let (buyer, seller) = self.trade_status(&actual)?;
        if buyer.is_some() && buyer == seller {
            return Ok(buyer.as_deref() == Some(&revision.to_hex()));
        }
        let peer = PublicKey::parse(actual.peer(&actor))?;
        let event = desk.attest_test_trade(peer, t.id, revision, now)?;
        self.conn.execute("INSERT INTO trade_claims(thread,actor,revision,event) VALUES(?1,?2,?3,?4) ON CONFLICT(thread,actor) DO UPDATE SET revision=excluded.revision,event=excluded.event",params![t.id,actor,revision.to_hex(),event.as_json()])?;
        Ok(true)
    }
    pub fn seeded(&self) -> Result<bool> {
        Ok(self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM settings WHERE name='seeded')",
            [],
            |r| r.get(0),
        )?)
    }
    pub fn mark_seeded(&self) -> Result<()> {
        self.conn
            .execute("INSERT OR IGNORE INTO settings(name) VALUES('seeded')", [])?;
        Ok(())
    }
}
