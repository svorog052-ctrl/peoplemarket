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
        conn.execute_batch("PRAGMA synchronous=FULL; CREATE TABLE IF NOT EXISTS accounts (pubkey TEXT PRIMARY KEY); CREATE TABLE IF NOT EXISTS approvals (main TEXT NOT NULL, thumb TEXT NOT NULL, PRIMARY KEY(main,thumb)); CREATE TABLE IF NOT EXISTS settings (name TEXT PRIMARY KEY); CREATE TABLE IF NOT EXISTS favorites (id INTEGER PRIMARY KEY AUTOINCREMENT,owner TEXT NOT NULL,author TEXT NOT NULL,ident TEXT NOT NULL,UNIQUE(owner,author,ident)); CREATE TABLE IF NOT EXISTS chat_threads(id INTEGER PRIMARY KEY AUTOINCREMENT,buyer TEXT NOT NULL,seller TEXT NOT NULL,ident TEXT NOT NULL,UNIQUE(buyer,seller,ident)); CREATE TABLE IF NOT EXISTS chat_messages(id INTEGER PRIMARY KEY AUTOINCREMENT,thread INTEGER NOT NULL,recipient TEXT NOT NULL,event_id TEXT NOT NULL UNIQUE,event TEXT NOT NULL,is_read INTEGER NOT NULL DEFAULT 0); CREATE INDEX IF NOT EXISTS chat_thread_idx ON chat_messages(thread,id); CREATE INDEX IF NOT EXISTS chat_unread_idx ON chat_messages(recipient,is_read);")?;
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
