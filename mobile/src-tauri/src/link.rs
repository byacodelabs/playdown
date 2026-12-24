//! The live connection to a paired computer. The page opens it by computer id;
//! Rust adds the device token and speaks WebSocket (a WebView WebSocket cannot
//! reach plain `ws://` on a release Android build, and the page must not hold
//! the token anyway). Messages go to the page through a Channel.

use crate::pair::allowed_host;
use crate::store::{access_from_hello, Computer, Store};
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc::{unbounded_channel, UnboundedSender};
use tokio_tungstenite::tungstenite::{self, Message};

enum Out {
    Text(String),
    Close,
}

#[derive(Default)]
pub struct Links {
    next: AtomicU32,
    open: Mutex<HashMap<u32, UnboundedSender<Out>>>,
}

pub struct Opened {
    pub handle: u32,
    pub addr: String,
}

impl Links {
    pub fn send(&self, handle: u32, text: String) -> Result<(), String> {
        let l = self.open.lock().unwrap();
        l.get(&handle).ok_or("not connected")?.send(Out::Text(text)).map_err(|_| "not connected".to_string())
    }

    pub fn close(&self, handle: u32) {
        if let Some(tx) = self.open.lock().unwrap().remove(&handle) {
            let _ = tx.send(Out::Close);
        }
    }

    /// Connect to computer `id`, trying its addresses in order (Tailscale first
    /// as paired). `emit` receives `{t:"text",d}` for each frame and one final
    /// `{t:"closed"}`. Err: "unknown", "revoked", or "unreachable:<addrs tried>".
    pub async fn open(
        &self,
        store: &Arc<Store>,
        id: &str,
        emit: impl Fn(Value) + Send + 'static,
    ) -> Result<Opened, String> {
        let c = store.get(id).ok_or("unknown")?;
        let (ws, addr) = connect(&c).await?;
        let handle = self.next.fetch_add(1, Ordering::Relaxed) + 1;
        let (tx, mut rx) = unbounded_channel::<Out>();
        self.open.lock().unwrap().insert(handle, tx);
        let (mut w, mut r) = ws.split();
        let (store, cid) = (store.clone(), c.id.clone());
        tauri::async_runtime::spawn(async move {
            loop {
                tokio::select! {
                    m = r.next() => match m {
                        Some(Ok(Message::Text(t))) => {
                            // The computer says what this device may do on every connect.
                            if t.as_str().contains("\"ev\":\"hello\"") {
                                if let Some(a) = serde_json::from_str::<Value>(t.as_str()).ok().as_ref().and_then(access_from_hello) {
                                    store.set_access(&cid, a);
                                }
                            }
                            emit(json!({ "t": "text", "d": t.as_str() }))
                        }
                        Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                        Some(Ok(_)) => {}
                    },
                    o = rx.recv() => match o {
                        Some(Out::Text(s)) => { if w.send(Message::text(s)).await.is_err() { break } }
                        Some(Out::Close) | None => { let _ = w.close().await; break }
                    },
                }
            }
            emit(json!({ "t": "closed" }));
        });
        Ok(Opened { handle, addr })
    }
}

pub type Ws = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// Open the WebSocket to a computer, trying its addresses in order.
pub async fn connect(c: &Computer) -> Result<(Ws, String), String> {
    let mut tried = Vec::new();
    for a in c.addrs.iter().filter(|a| allowed_host(&a.addr)) {
        let url = format!("ws://{}/ws?dt={}", a.addr, c.token);
        match tokio::time::timeout(Duration::from_secs(4), tokio_tungstenite::connect_async(url)).await {
            Ok(Ok((ws, _))) => return Ok((ws, a.addr.clone())),
            // The computer answered and said no: this device was revoked.
            Ok(Err(tungstenite::Error::Http(resp))) if resp.status() == 401 => return Err("revoked".into()),
            _ => tried.push(a.addr.clone()),
        }
    }
    Err(format!("unreachable:{}", tried.join(",")))
}
