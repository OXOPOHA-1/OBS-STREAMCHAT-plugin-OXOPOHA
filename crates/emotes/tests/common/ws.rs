//! A fake WebSocket dialer: every connection to a listened URL becomes a [`Peer`] the test
//! plays the server with.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use parking_lot::Mutex;
use serde_json::Value;
use streamchat_core::net::{BoxFuture, NetError, WsConn, WsDial, WsEvent};
use tokio::sync::mpsc;

/// Long enough for any back-off of the client; time is paused in these tests.
const WAIT: Duration = Duration::from_secs(900);

#[derive(Default)]
pub struct FakeWs {
    listeners: Mutex<HashMap<String, mpsc::UnboundedSender<Peer>>>,
    refuse: AtomicUsize,
    dials: Mutex<Vec<String>>,
}

impl FakeWs {
    pub fn new() -> Arc<FakeWs> {
        Arc::new(FakeWs::default())
    }

    /// Accepts connections to `url`. Connections to other URLs fail.
    pub fn listen(&self, url: &str) -> Listener {
        let (tx, rx) = mpsc::unbounded_channel();
        self.listeners.lock().insert(url.to_string(), tx);
        Listener(rx)
    }

    /// The next `n` connection attempts fail.
    pub fn refuse(&self, n: usize) {
        self.refuse.store(n, Ordering::SeqCst);
    }

    pub fn dials(&self, url: &str) -> usize {
        self.dials.lock().iter().filter(|u| *u == url).count()
    }
}

impl WsDial for FakeWs {
    fn connect<'a>(
        &'a self,
        url: &'a str,
        _headers: &'a [(String, String)],
        _timeout: Duration,
    ) -> BoxFuture<'a, Result<WsConn, NetError>> {
        Box::pin(async move {
            self.dials.lock().push(url.to_string());
            let refused = {
                let mut n = self.refuse.load(Ordering::SeqCst);
                loop {
                    if n == 0 {
                        break false;
                    }
                    match self.refuse.compare_exchange(n, n - 1, Ordering::SeqCst, Ordering::SeqCst) {
                        Ok(_) => break true,
                        Err(now) => n = now,
                    }
                }
            };
            if refused {
                return Err(NetError::Connect("fake: refused".into()));
            }
            let Some(listener) = self.listeners.lock().get(url).cloned() else {
                return Err(NetError::Connect("fake: nobody listens".into()));
            };
            let (to_client, incoming) = mpsc::channel(64);
            let (outgoing, from_client) = mpsc::channel(64);
            listener
                .send(Peer { to_client, from_client })
                .map_err(|_| NetError::Connect("fake: listener gone".into()))?;
            Ok(WsConn { incoming, outgoing })
        })
    }
}

pub struct Listener(mpsc::UnboundedReceiver<Peer>);

impl Listener {
    /// The next connection.
    pub async fn accept(&mut self) -> Peer {
        tokio::time::timeout(WAIT, self.0.recv()).await.expect("no connection came").expect("dialer gone")
    }

    /// A connection made without waiting, if any.
    pub fn try_accept(&mut self) -> Option<Peer> {
        self.0.try_recv().ok()
    }
}

/// The server side of one connection.
pub struct Peer {
    to_client: mpsc::Sender<WsEvent>,
    from_client: mpsc::Receiver<String>,
}

impl Peer {
    pub async fn send(&self, v: Value) {
        self.send_raw(v.to_string()).await;
    }

    pub async fn send_raw(&self, text: String) {
        let _ = self.to_client.send(WsEvent::Text(text)).await;
    }

    /// The next message from the client; `None` once the client closed the connection.
    pub async fn recv(&mut self) -> Option<Value> {
        let text = tokio::time::timeout(WAIT, self.from_client.recv()).await.expect("the client said nothing")?;
        Some(serde_json::from_str(&text).expect("the client sent JSON"))
    }

    pub async fn expect(&mut self) -> Value {
        self.recv().await.expect("the client closed the connection")
    }

    /// Messages already sent by the client, without waiting.
    pub fn pending(&mut self) -> Vec<Value> {
        let mut out = Vec::new();
        while let Ok(text) = self.from_client.try_recv() {
            out.extend(serde_json::from_str(&text).ok());
        }
        out
    }

    /// Waits until the client closes; returns what it sent before.
    pub async fn closed(&mut self) -> Vec<Value> {
        let mut out = Vec::new();
        while let Some(v) = self.recv().await {
            out.push(v);
        }
        out
    }

    /// The server drops the connection.
    pub async fn hang_up(self) {
        let _ = self.to_client.send(WsEvent::Closed("fake: hung up".into())).await;
    }
}
