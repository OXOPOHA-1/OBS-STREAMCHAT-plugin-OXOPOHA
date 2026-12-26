//! A chat drawn by the plugin, seen in a page: previews in the settings, and chats in a browser that is not
//! part of OBS. `GET /stage` is a WebSocket; `web/js/stage-view.js` does everything described here for a
//! page.
//!
//! One connection is one chat. The page says which one, how large it is and what is behind it, and whenever
//! it is ready for a picture. It gets the parts of it that have changed since the last one. A page that is
//! slow, hidden or silent gets none, and nothing piles up for it.
//!
//! The page says, one JSON object per message (only `do` is needed, and `what`, `at`, `part` and `size` where
//! they are the point of the message):
//!
//! | message | meaning |
//! |---|---|
//! | `{do:"open", view, size:[w,h], scale, zoom, parts, behind, samples, live, kind, pid}` | Comes first, and may come again: from then on everything begins anew. `view`: the id of a source, `style:<id>`, or nothing for the style in use. `size`: of the picture, in pixels; `scale`: how many of them one pixel of the design gets. `zoom`: size of the text in percent, without it as the view has it. `parts`: `all`, `chat`, `cards`. `samples`: sample messages stand there while there is nothing else; where messages fly past, they come one after another. `live:false`: nothing of the real chat, only samples. `kind:"overlay"`: this page is what viewers see |
//! | `{do:"size", size, scale}` `{do:"zoom", zoom}` `{do:"parts", parts}` | changes that; without `scale` it stays as it was |
//! | `{do:"behind", behind}` | `{color:"#rrggbb"}`, `{checker:true}`, `{picture:"day"}` (or `night`, `forest`, `arena`, `/img/…`), `{clear:true}`: nothing, the picture is transparent |
//! | `{do:"draft", design}` | this design in place of the one the view has; `null`: that one again |
//! | `{do:"options", options}` | keys of the settings that count for this page only, as in the address of `/overlay` |
//! | `{do:"samples", set}` | other sample messages: `chat`, `events`, `long`, `none` |
//! | `{do:"say", what}` | a sample comes as if somebody had written it: `message`, `emotes`, `emoteWords` (among words), `emoteAlone` (nothing else), `reply`, `subscription`, `donation`, `raid`, `reward`, `combo`, `spotlight`, `storm` |
//! | `{do:"stream", rate}` | samples keep coming as if people were writing all the time: `calm`, `busy`, `flood`; `off`: no more. Only in a preview |
//! | `{do:"hold", on}` | the chat stands still while somebody changes the design: nothing new comes, nothing leaves because its time is over, nothing flies on or moves by itself. Changes of the design show at once, and the message that is followed neither goes nor leaves its place. `false`: life goes on where it stopped, with what has come meanwhile. Only in a preview |
//! | `{do:"replay"}` | everybody arrives once more |
//! | `{do:"farewell"}` | everybody leaves and comes back |
//! | `{do:"mark", on}` | the following three will be asked; the answers are right from the next picture on |
//! | `{do:"hit", n, at:[x,y]}` | what is there? |
//! | `{do:"find", n, owner, part, alone}` | where is this part? If `owner` has none, or nobody is named: of the newest message that has one. `alone`: for emotes, only one of a message that has nothing but emotes, or only one among words |
//! | `{do:"follow", owner, part}` | the same with every picture; without `part`: no more |
//! | `{do:"next"}` | ready for one more picture |
//!
//! The page is told, as JSON:
//!
//! | message | meaning |
//! |---|---|
//! | `{hello:{build}}` | the first message: which version of the program this is |
//! | `{n, hit}` | the answer to `hit` and `find` with this `n`: `null` or `{owner, part, around:[left,top,right,bottom], special:[…], alone}`. `owner`: `m12` a message, `combo3`, `spot`, `layer0`, `panel`. `around` is the part itself, without its shadow and its glow. `alone:true`: an emote of a message with nothing but emotes, so its size is `card.emote.alone` and not `card.emote.size`; missing otherwise |
//! | `{follow}` | the same for `follow`, as it is in the picture that comes next |
//! | `{page}` | `true`: the style has CSS of its own, only the page of the first versions can show it; `false`: no longer |
//! | `{sorry}` | what cannot be done, for the person in front of the page |
//!
//! and, little endian, its pictures: `u8` 1, `u8` flags (1: the whole picture, whatever was there before;
//! 2: transparent, colours not multiplied by the alpha), `u16` number of tiles, `u16` width and `u16` height
//! of the picture, then for every tile `u16` left, top, width, height and its rows of RGBA.

mod ask;
mod behind;
mod easel;
mod own;
mod passing;
#[cfg(test)]
pub mod tests;
mod viewer;

use std::sync::Arc;
use std::time::Duration;

use axum::body::{Body, Bytes};
use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::http::header::USER_AGENT;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Extension, Router};
use futures_util::{SinkExt, StreamExt};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use streamchat_core::t;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::time::{Instant, MissedTickBehavior, interval, timeout};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::handshake::server::create_response_with_body;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use tokio_tungstenite::tungstenite::protocol::{CloseFrame, Role, WebSocketConfig};
use tokio_tungstenite::tungstenite::{self, Message, Utf8Bytes};

pub use self::ask::fit;
pub use self::behind::{Behind, Wish, rgb};
pub use self::passing::at_rest;

use self::ask::{Ask, Open};
use self::easel::News;
use self::viewer::{Silence, Viewer};
use crate::app::Shared;

/// So many chats are shown at once at most. Each of them needs a thread and some megabytes.
const CHATS: usize = 16;
const PING_EVERY: Duration = Duration::from_secs(15);
/// A page that answers no ping, or takes nothing, for this long is gone.
const SILENCE_LIMIT: Duration = Duration::from_secs(45);
/// Time given to the closing handshake.
const CLOSE_WAIT: Duration = Duration::from_secs(1);
/// Room for a design, and nothing a page says is longer.
const MAX_INCOMING: usize = 1 << 20;
/// Most of what a page says is short.
const READING: usize = 4096;
/// The size of the picture when a page does not say.
const USUAL: [f64; 2] = [400.0, 600.0];

/// What all connections have in common.
struct Stages {
    seats: Arc<Semaphore>,
    silence: Silence,
}

/// A page that is connected.
struct Guest {
    shared: Arc<Shared>,
    stages: Arc<Stages>,
    user_agent: String,
}

impl Guest {
    async fn behind(&self, wish: Option<Wish>) -> Option<Behind> {
        Behind::find(&wish.unwrap_or_default(), &self.shared.paths.images).await
    }
}

pub fn routes() -> Router<Arc<Shared>> {
    let stages = Stages { seats: Arc::new(Semaphore::new(CHATS)), silence: Silence::default() };
    Router::new().route("/stage", get(stage)).layer(Extension(Arc::new(stages)))
}

async fn stage(
    State(shared): State<Arc<Shared>>,
    Extension(stages): Extension<Arc<Stages>>,
    mut req: Request,
) -> Response {
    let Ok(response) = create_response_with_body(&req, Body::empty) else {
        return (StatusCode::BAD_REQUEST, "Bad request").into_response();
    };
    let user_agent = req.headers().get(USER_AGENT).and_then(|v| v.to_str().ok()).unwrap_or_default().to_string();
    let guest = Guest { shared, stages, user_agent };
    let upgrade = hyper::upgrade::on(&mut req);
    tokio::spawn(async move {
        match upgrade.await {
            Ok(io) => serve(TokioIo::new(io), &guest).await,
            Err(e) => log::debug!(target: "app", "a page left during the WebSocket handshake: {e}"),
        }
    });
    response
}

/// Talks to a page until one of the two leaves.
async fn serve<S: AsyncRead + AsyncWrite + Unpin>(io: S, guest: &Guest) {
    let config = WebSocketConfig::default()
        .read_buffer_size(READING)
        .max_message_size(Some(MAX_INCOMING))
        .max_frame_size(Some(MAX_INCOMING));
    let mut line = Line(WebSocketStream::from_raw_socket(io, Role::Server, Some(config)).await);
    let code = match guest.stages.seats.clone().try_acquire_owned() {
        Ok(seat) => {
            let mut talk = Talk { guest, seat: Some(seat), viewer: None, scale: None };
            // Whoever has left does not have to be told anything.
            let _ = talk.go_on(&mut line).await;
            talk.end().await;
            CloseCode::Normal
        }
        Err(_) => {
            let _ = line.send(vec![sorry(t!("Stage.Sorry.TooMany"))]).await;
            CloseCode::Again
        }
    };
    line.close(code).await;
}

fn json(value: Value) -> Message {
    Message::text(value.to_string())
}

fn sorry(text: String) -> Message {
    json(json!({ "sorry": text }))
}

/// The page has left, or nothing gets through to it.
struct Gone;

struct Line<S>(WebSocketStream<S>);

impl<S: AsyncRead + AsyncWrite + Unpin> Line<S> {
    /// While a page takes what it is sent, nothing else is done for it.
    async fn send(&mut self, all: Vec<Message>) -> Result<(), Gone> {
        let send = async {
            for message in all {
                self.0.feed(message).await?;
            }
            self.0.flush().await
        };
        timeout(SILENCE_LIMIT, send).await.map_err(|_| Gone)?.map_err(|_| Gone)
    }

    /// Says goodbye and waits for the answer: until then the page has read everything it was sent.
    async fn close(mut self, code: CloseCode) {
        let goodbye = async {
            self.0.close(Some(CloseFrame { code, reason: Utf8Bytes::default() })).await?;
            while let Some(said) = self.0.next().await {
                said?;
            }
            Ok::<_, tungstenite::Error>(())
        };
        let _ = timeout(CLOSE_WAIT, goodbye).await;
    }
}

struct Talk<'a> {
    guest: &'a Guest,
    /// With the viewer while there is one.
    seat: Option<OwnedSemaphorePermit>,
    viewer: Option<Viewer>,
    /// As the page has said it last. A picture that would be too large has a smaller one.
    scale: Option<f64>,
}

impl Talk<'_> {
    async fn go_on<S: AsyncRead + AsyncWrite + Unpin>(&mut self, line: &mut Line<S>) -> Result<(), Gone> {
        line.send(vec![json(json!({ "hello": { "build": self.guest.shared.build } }))]).await?;
        let mut tick = interval(PING_EVERY);
        tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
        // The first tick is immediate, and a page that just connected needs no ping.
        tick.reset();
        let mut heard = Instant::now();
        loop {
            let (out, over) = tokio::select! {
                // What the page said comes first: after a slow send its answer may already be here, and it
                // must count before the silence is measured.
                biased;
                said = line.0.next() => {
                    heard = Instant::now();
                    match said {
                        Some(Ok(Message::Text(text))) => (self.answer(text.as_str()).await, false),
                        Some(Ok(Message::Close(_)) | Err(_)) | None => return Err(Gone),
                        // Reading a ping queues the answer; sending nothing at all sends it.
                        Some(Ok(_)) => (Vec::new(), false),
                    }
                }
                _ = tick.tick() => {
                    // Whoever has not said by now what it wants to see will not say it any more.
                    if self.viewer.is_none() || heard.elapsed() >= SILENCE_LIMIT {
                        return Err(Gone);
                    }
                    (vec![Message::Ping(Bytes::new())], false)
                }
                news = news(&mut self.viewer) => {
                    let over = news.over;
                    (pass_on(news), over)
                }
            };
            line.send(out).await?;
            if over {
                return Ok(());
            }
        }
    }

    /// Ends the show before the connection is given up, so that nobody who comes next finds no room.
    async fn end(self) {
        if let Some(viewer) = self.viewer {
            drop(viewer.close().await);
        }
    }

    /// Does what the page asks for.
    async fn answer(&mut self, text: &str) -> Vec<Message> {
        let ask = match serde_json::from_str::<Ask>(text) {
            Ok(ask) => ask,
            Err(e) => {
                log::debug!(target: "app", "a page said something nobody understands: {e}");
                return vec![sorry(t!("Stage.Sorry.Unknown"))];
            }
        };
        match (ask, &mut self.viewer) {
            (Ask::Open(open), _) => return self.open(*open).await,
            (_, None) => return vec![sorry(t!("Stage.Sorry.Unknown"))],
            (Ask::Next, Some(chat)) => chat.ready(),
            (Ask::Size { size, scale }, Some(chat)) => {
                let scale = scale.or(self.scale);
                let Some(size) = ask::fit(size, scale) else { return vec![sorry(t!("Stage.Sorry.Unknown"))] };
                self.scale = scale;
                chat.set_size(size);
            }
            (Ask::Zoom { zoom }, Some(chat)) => chat.set_zoom(zoom),
            (Ask::Parts { parts }, Some(chat)) => chat.set_parts(parts),
            (Ask::Behind { behind }, Some(chat)) => match self.guest.behind(behind).await {
                Some(behind) => chat.put_behind(behind),
                None => return vec![sorry(t!("Stage.Sorry.Behind"))],
            },
            (Ask::Draft { design }, Some(chat)) => chat.set_design(design),
            (Ask::Options { options }, Some(chat)) => chat.set_options(options),
            (Ask::Samples { set }, Some(chat)) => chat.set_samples(set),
            (Ask::Say { what }, Some(chat)) => chat.say(&what),
            (Ask::Stream { rate }, Some(chat)) => chat.set_stream(rate),
            (Ask::Hold { on }, Some(chat)) => chat.set_hold(on),
            (Ask::Replay, Some(chat)) => chat.replay(),
            (Ask::Farewell, Some(chat)) => chat.farewell(),
            (Ask::Mark { on }, Some(chat)) => chat.set_marking(on),
            (Ask::Hit { n, at }, Some(chat)) => {
                return vec![json(json!({ "n": n, "hit": chat.hit(at).await }))];
            }
            (Ask::Find { n, owner, part, alone }, Some(chat)) => {
                return vec![json(json!({ "n": n, "hit": chat.find(owner.as_deref(), &part, alone).await }))];
            }
            (Ask::Follow { owner, part }, Some(chat)) => chat.set_follow(owner.as_deref(), part.as_deref()),
        }
        Vec::new()
    }

    async fn open(&mut self, open: Open) -> Vec<Message> {
        let Some(size) = ask::fit(open.size.unwrap_or(USUAL), open.scale) else {
            return vec![sorry(t!("Stage.Sorry.Unknown"))];
        };
        self.scale = open.scale;
        let mut out = Vec::new();
        let behind = self.guest.behind(open.behind.clone()).await;
        if behind.is_none() {
            out.push(sorry(t!("Stage.Sorry.Behind")));
        }
        if let Some(viewer) = self.viewer.take() {
            self.seat = Some(viewer.close().await);
        }
        if let Some(seat) = self.seat.take() {
            self.viewer = Some(Viewer::open(self.guest, seat, open, size, behind.unwrap_or_default()));
        }
        out
    }
}

/// What the page has to be told, in the order it has to hear it.
fn pass_on(news: News) -> Vec<Message> {
    let mut out = Vec::new();
    if let Some(needed) = news.page {
        out.push(json(json!({ "page": needed })));
    }
    if let Some(place) = news.follow {
        out.push(json(json!({ "follow": place })));
    }
    if let Some(picture) = news.picture {
        out.push(Message::binary(picture));
    }
    if news.over {
        out.push(sorry(t!("Stage.Sorry.Stopped")));
    }
    out
}

/// Waits for something to tell the page. While it has not said what it wants to see there is nothing.
async fn news(viewer: &mut Option<Viewer>) -> News {
    match viewer {
        Some(viewer) => viewer.news().await,
        None => std::future::pending().await,
    }
}
