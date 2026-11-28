//! Explicit, bounded pull of signed pages from a local experimental peer.
//! PM_PAGE is a PeopleMarket lab extension, not a Nostr NIP.
use crate::{PersistentCatalog, StoreOutcome, MAX_EVENT_BYTES};
use nostr::prelude::*;
use serde_json::{json, value::RawValue};
use std::{
    error::Error,
    net::{SocketAddr, TcpStream},
    time::Duration,
};
use tungstenite::{client::client_with_config, protocol::WebSocketConfig, Message, WebSocket};
type SyncResult<T> = Result<T, Box<dyn Error + Send + Sync>>;

#[derive(Debug, Default, PartialEq, Eq)]
pub struct PullReport {
    pub received: usize,
    pub changed: usize,
    pub pages: usize,
    pub complete: bool,
}

fn read_frame(ws: &mut WebSocket<TcpStream>) -> SyncResult<Vec<Box<RawValue>>> {
    // At most eight control frames between application frames.
    for _ in 0..8 {
        match ws.read()? {
            Message::Text(s) => return Ok(serde_json::from_str(&s)?),
            Message::Ping(_) | Message::Pong(_) => ws.flush()?,
            _ => return Err("unexpected frame".into()),
        }
    }
    Err("too many control frames".into())
}
fn text(v: &RawValue) -> SyncResult<String> {
    Ok(serde_json::from_str(v.get())?)
}

/// Resume from the last fully processed page. If interrupted mid-page, the next call
/// replays it safely. A completed scan clears the cursor so future scans see new IDs.
/// The peer's export is live; eventual convergence requires subsequent stable scans.
pub fn pull_peer(
    store: &mut PersistentCatalog,
    addr: SocketAddr,
    page_size: usize,
    max_pages: usize,
    now: u64,
) -> SyncResult<PullReport> {
    if !addr.ip().is_loopback()
        || page_size == 0
        || page_size > 100
        || max_pages == 0
        || max_pages > 64
    {
        return Err("loopback only; invalid page budget".into());
    }
    let peer = addr.to_string();
    let mut cursor = store.sync_cursor(&peer)?;
    let tcp = TcpStream::connect_timeout(&addr, Duration::from_secs(2))?;
    tcp.set_read_timeout(Some(Duration::from_secs(5)))?;
    tcp.set_write_timeout(Some(Duration::from_secs(5)))?;
    let cfg = WebSocketConfig::default()
        .max_message_size(Some(MAX_EVENT_BYTES + 1024))
        .max_frame_size(Some(MAX_EVENT_BYTES + 1024));
    let (mut ws, _) =
        client_with_config(format!("ws://{addr}/"), tcp, Some(cfg)).map_err(|e| e.to_string())?;
    let mut report = PullReport::default();
    for _ in 0..max_pages {
        ws.send(Message::Text(
            json!(["PM_PAGE", cursor, page_size]).to_string().into(),
        ))?;
        let mut last = cursor.clone();
        let mut n = 0;
        loop {
            let frame = read_frame(&mut ws)?;
            let command = frame.first().ok_or("empty frame").and_then(|v| {
                serde_json::from_str::<String>(v.get()).map_err(|_| "invalid command")
            })?;
            match command.as_str() {
                "PM_EVENT" if frame.len() == 2 => {
                    if n >= page_size {
                        return Err("page exceeded requested size".into());
                    }
                    let raw = frame[1].get();
                    if raw.len() > MAX_EVENT_BYTES {
                        return Err("event exceeds limit".into());
                    }
                    let event = Event::from_json(raw)?;
                    let id = event.id.to_hex();
                    if last.as_ref().is_some_and(|x| x >= &id) {
                        return Err("non-increasing event ID".into());
                    }
                    let outcome = store.ingest(raw, now)?;
                    if matches!(
                        outcome,
                        StoreOutcome::Added
                            | StoreOutcome::Replaced
                            | StoreOutcome::DeletionRecorded
                    ) {
                        report.changed += 1;
                    }
                    last = Some(id);
                    n += 1;
                    report.received += 1;
                }
                "PM_DONE" if frame.len() == 3 => {
                    let count: usize = serde_json::from_str(frame[1].get())?;
                    let next: Option<String> = serde_json::from_str(frame[2].get())?;
                    if count != n || next != last {
                        return Err("page acknowledgement mismatch".into());
                    }
                    report.pages += 1;
                    if n < page_size {
                        store.set_sync_cursor(&peer, None)?;
                        report.complete = true;
                    } else {
                        store.set_sync_cursor(&peer, last.as_deref())?;
                        cursor = last;
                    }
                    break;
                }
                "PM_ERROR" if frame.len() == 2 => {
                    return Err(format!("peer rejected request: {}", text(&frame[1])?).into())
                }
                _ => return Err("unexpected page response".into()),
            }
        }
        if report.complete {
            break;
        }
    }
    ws.close(None)?;
    Ok(report)
}
