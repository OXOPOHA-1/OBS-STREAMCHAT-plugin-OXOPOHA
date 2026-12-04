//! WebSockets over the same connection pipeline as HTTP (route, proxy, hello splitting, TLS).
//!
//! Each socket gets one pump task that moves frames between the network and the channels of a
//! [`WsConn`]. The incoming channel is bounded: when the reader falls behind, the pump stops
//! reading from the network instead of buffering without limit.

use std::future::Future;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use streamchat_core::net::{BoxFuture, NetError, WsConn, WsDial, WsEvent};
use tokio::sync::mpsc;
use tokio::time::timeout;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::{HeaderName, HeaderValue};
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::tungstenite::{self, Message};

use crate::client::{NetClient, Progress, Target, parse_url};
use crate::stream::BoxIo;

/// Largest accepted message and frame.
const MAX_MESSAGE: usize = 1 << 20;
/// Events buffered for a slow reader before the pump stops reading.
const INCOMING_QUEUE: usize = 256;
/// Text frames buffered for sending.
const OUTGOING_QUEUE: usize = 64;
/// Time given to the closing handshake when we close.
const CLOSE_WAIT: Duration = Duration::from_secs(2);

impl NetClient {
    async fn open_ws(&self, url: &str, headers: &[(String, String)], limit: Duration) -> Result<WsConn, NetError> {
        let target = Target::parse(&parse_url(url)?, true)?;
        let mut request = url.into_client_request().map_err(|e| NetError::BadUrl(e.to_string()))?;
        for (name, value) in headers {
            let name = HeaderName::from_bytes(name.as_bytes());
            let value = HeaderValue::from_str(value);
            let (Ok(name), Ok(value)) = (name, value) else {
                return Err(NetError::Protocol("invalid WebSocket request header".into()));
            };
            request.headers_mut().append(name, value);
        }
        let path = self.path_for(&target.host);
        let progress = Progress::default();
        let config = WebSocketConfig::default().max_message_size(Some(MAX_MESSAGE)).max_frame_size(Some(MAX_MESSAGE));
        let opening = async {
            let opened = self.inner.dialer.open(&path, &target.host, target.port, target.tls).await?;
            progress.watch(&opened.read);
            let (ws, _) = tokio_tungstenite::client_async_with_config(request, opened.io, Some(config))
                .await
                .map_err(ws_error)?;
            Ok::<_, NetError>(ws)
        };
        let ws = match timeout(limit, opening).await {
            Ok(ws) => ws?,
            Err(_) => return Err(NetError::Timeout { received: progress.received() }),
        };
        let (in_tx, in_rx) = mpsc::channel(INCOMING_QUEUE);
        let (out_tx, out_rx) = mpsc::channel(OUTGOING_QUEUE);
        let client = self.clone();
        let route_changed = async move { client.path_changed(&target.host, &path).await };
        tokio::spawn(pump(ws, out_rx, in_tx, route_changed));
        Ok(WsConn { incoming: in_rx, outgoing: out_tx })
    }
}

impl WsDial for NetClient {
    fn connect<'a>(
        &'a self,
        url: &'a str,
        headers: &'a [(String, String)],
        timeout: Duration,
    ) -> BoxFuture<'a, Result<WsConn, NetError>> {
        Box::pin(self.open_ws(url, headers, timeout))
    }
}

fn ws_error(e: tungstenite::Error) -> NetError {
    match e {
        tungstenite::Error::Http(response) => {
            NetError::Protocol(format!("WebSocket handshake answered HTTP {}", response.status().as_u16()))
        }
        tungstenite::Error::Io(e) => NetError::Connect(e.to_string()),
        tungstenite::Error::Tls(e) => NetError::Tls(e.to_string()),
        other => NetError::Protocol(other.to_string()),
    }
}

/// Moves frames until the connection ends, then reports why with a final `Closed`.
async fn pump(
    mut ws: WebSocketStream<BoxIo>,
    mut outgoing: mpsc::Receiver<String>,
    incoming: mpsc::Sender<WsEvent>,
    route_changed: impl Future<Output = ()>,
) {
    tokio::pin!(route_changed);
    let mut server_close: Option<String> = None;
    // The owner may keep reading after dropping its sender: only a dropped reader closes the socket.
    let mut can_send = true;
    let reason = loop {
        tokio::select! {
            frame = ws.next() => {
                let text = match frame {
                    Some(Ok(Message::Text(text))) => text.as_str().to_owned(),
                    Some(Ok(Message::Binary(data))) => String::from_utf8_lossy(&data).into_owned(),
                    Some(Ok(Message::Ping(_))) => {
                        // the pong is queued by the protocol layer; this sends it
                        if let Err(e) = ws.flush().await {
                            break server_close.take().unwrap_or_else(|| ws_error(e).to_string());
                        }
                        continue;
                    }
                    Some(Ok(Message::Close(frame))) => {
                        server_close = Some(match frame {
                            Some(f) => format!("closed by the server ({} {})", u16::from(f.code), f.reason.as_str()),
                            None => "closed by the server".to_string(),
                        });
                        continue;
                    }
                    Some(Ok(_)) => continue,
                    Some(Err(e)) => break server_close.take().unwrap_or_else(|| ws_error(e).to_string()),
                    None => break server_close.take().unwrap_or_else(|| "connection closed".to_string()),
                };
                if incoming.send(WsEvent::Text(text)).await.is_err() {
                    close(&mut ws).await;
                    return;
                }
            }
            text = outgoing.recv(), if can_send => match text {
                Some(text) => {
                    if let Err(e) = ws.send(Message::text(text)).await {
                        break server_close.take().unwrap_or_else(|| ws_error(e).to_string());
                    }
                }
                None => can_send = false,
            },
            () = incoming.closed() => {
                close(&mut ws).await;
                return;
            }
            () = &mut route_changed => {
                close(&mut ws).await;
                break "the route changed".to_string();
            }
        }
    };
    let _ = incoming.send(WsEvent::Closed(reason)).await;
}

async fn close(ws: &mut WebSocketStream<BoxIo>) {
    let _ = timeout(CLOSE_WAIT, ws.close(None)).await;
}
