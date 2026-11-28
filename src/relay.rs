//! Loopback-only, bounded NIP-01 snapshot experiment. Not a production relay.
use crate::{PersistentCatalog, StoreOutcome, MAX_EVENT_BYTES};
use serde_json::{json, Value};
use std::{error::Error, net::TcpStream, time::Duration};
use tungstenite::{accept_with_config, protocol::WebSocketConfig, Message};

type RelayResult = Result<(), Box<dyn Error + Send + Sync>>;

/// Handles a single loopback connection with bounded messages and timeouts.
/// Only EVENT and a single kind/limit REQ are supported; no live subscriptions.
pub fn serve_local_connection(
    stream: TcpStream,
    store: &mut PersistentCatalog,
    now: u64,
) -> RelayResult {
    if !stream.peer_addr()?.ip().is_loopback() || !stream.local_addr()?.ip().is_loopback() {
        return Err("loopback only".into());
    }
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;
    let config = WebSocketConfig::default()
        .max_message_size(Some(MAX_EVENT_BYTES + 1024))
        .max_frame_size(Some(MAX_EVENT_BYTES + 1024));
    let mut ws = accept_with_config(stream, Some(config)).map_err(|e| e.to_string())?;
    for _ in 0..128 {
        let msg = match ws.read() {
            Ok(msg) => msg,
            Err(tungstenite::Error::ConnectionClosed | tungstenite::Error::AlreadyClosed) => {
                return Ok(())
            }
            Err(e) => return Err(e.into()),
        };
        let text = match msg {
            Message::Text(s) => s,
            Message::Close(_) => {
                let _ = ws.flush();
                return Ok(());
            }
            Message::Ping(_) | Message::Pong(_) => {
                ws.flush()?;
                continue;
            }
            _ => {
                ws.send(Message::Text(
                    json!(["NOTICE", "unsupported: text only"])
                        .to_string()
                        .into(),
                ))?;
                continue;
            }
        };
        let mut send = |v: Value| -> RelayResult {
            ws.send(Message::Text(v.to_string().into()))?;
            Ok(())
        };
        let Ok(value) = serde_json::from_str::<Value>(&text) else {
            send(json!(["NOTICE", "invalid: JSON"]))?;
            continue;
        };
        let Some(parts) = value.as_array() else {
            send(json!(["NOTICE", "invalid: array required"]))?;
            continue;
        };
        match parts.first().and_then(Value::as_str) {
            Some("EVENT") if parts.len() == 2 => {
                let raw = &parts[1];
                let id = raw
                    .get("id")
                    .and_then(Value::as_str)
                    .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
                    .unwrap_or("");
                match store.ingest(&raw.to_string(), now) {
                    Ok(
                        StoreOutcome::Added
                        | StoreOutcome::Replaced
                        | StoreOutcome::DeletionRecorded,
                    ) => send(json!(["OK", id, true, ""]))?,
                    Ok(StoreOutcome::Duplicate) => {
                        send(json!(["OK", id, true, "duplicate: already stored"]))?
                    }
                    Ok(StoreOutcome::Stale | StoreOutcome::Deleted) => {
                        send(json!(["OK", id, false, "blocked: stale or deleted event"]))?
                    }
                    Err(_) => send(json!(["OK", id, false, "invalid: event or local policy"]))?,
                }
            }
            Some("REQ") if parts.len() == 3 => {
                let Some(sub) = parts[1].as_str().filter(|s| !s.is_empty() && s.len() <= 64) else {
                    send(json!(["NOTICE", "invalid: subscription id"]))?;
                    continue;
                };
                let filter = &parts[2];
                let allowed = filter
                    .as_object()
                    .is_some_and(|o| o.keys().all(|k| k == "kinds" || k == "limit"));
                let kinds = filter.get("kinds").and_then(Value::as_array);
                let limit = filter.get("limit").and_then(Value::as_u64).unwrap_or(100);
                if !allowed
                    || limit == 0
                    || limit > 100
                    || !kinds.is_some_and(|a| {
                        !a.is_empty()
                            && a.len() <= 2
                            && a.iter().all(|v| matches!(v.as_u64(), Some(5 | 30402)))
                    })
                    || filter.get("limit").is_some_and(|v| v.as_u64().is_none())
                {
                    send(json!([
                        "CLOSED",
                        sub,
                        "restricted: kind and limit snapshot only"
                    ]))?;
                    continue;
                }
                let kinds = kinds.unwrap();
                let listings = kinds.iter().any(|k| k.as_u64() == Some(30402));
                let deletes = kinds.iter().any(|k| k.as_u64() == Some(5));
                for e in store.recent_snapshot(listings, deletes, limit as usize)? {
                    send(json!([
                        "EVENT",
                        sub,
                        serde_json::from_str::<Value>(&e.as_json())?
                    ]))?;
                }
                send(json!(["EOSE", sub]))?;
                send(json!([
                    "CLOSED",
                    sub,
                    "restricted: snapshot complete; no live subscription"
                ]))?;
            }
            Some("CLOSE") if parts.len() == 2 => {}
            _ => send(json!(["NOTICE", "unsupported: local experiment"]))?,
        }
    }
    ws.close(None)?;
    Ok(())
}
