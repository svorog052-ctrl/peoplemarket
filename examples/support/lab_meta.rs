use peoplemarket_core::{ApprovedPhotos, BlobId, PhotoManifest, PhotoRef};
use rusqlite::{params, Connection, TransactionBehavior};
use std::error::Error;
use std::path::Path;
type Result<T> = std::result::Result<T, Box<dyn Error + Send + Sync>>;
pub struct LabMeta {
    conn: Connection,
}
impl LabMeta {
    pub fn open(path: &Path) -> Result<Self> {
        let conn = Connection::open(path)?;
        conn.busy_timeout(std::time::Duration::from_secs(3))?;
        conn.execute_batch("PRAGMA synchronous=FULL; CREATE TABLE IF NOT EXISTS accounts (pubkey TEXT PRIMARY KEY); CREATE TABLE IF NOT EXISTS approvals (main TEXT NOT NULL, thumb TEXT NOT NULL, PRIMARY KEY(main,thumb)); CREATE TABLE IF NOT EXISTS settings (name TEXT PRIMARY KEY); CREATE TABLE IF NOT EXISTS favorites (id INTEGER PRIMARY KEY AUTOINCREMENT,owner TEXT NOT NULL,author TEXT NOT NULL,ident TEXT NOT NULL,UNIQUE(owner,author,ident));")?;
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
