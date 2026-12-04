//! A fake network serving small hand-written answers shaped like the real APIs.
#![allow(dead_code)]

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use streamchat_core::net::{BoxFuture, Http, Method, NetError, Request, Response};

#[derive(Clone, Debug)]
pub enum Reply {
    Json(String),
    Status(u16),
    /// No connection.
    Fail,
    /// Never answers.
    Hang,
    /// Answers after a delay.
    After(Duration, Box<Reply>),
}

impl Reply {
    pub fn json(s: impl Into<String>) -> Reply {
        Reply::Json(s.into())
    }
}

#[derive(Default)]
pub struct FakeHttp {
    routes: Mutex<HashMap<String, Reply>>,
    /// Answers to POSTs, in order; the last one repeats.
    posts: Mutex<VecDeque<Reply>>,
    hits: Mutex<Vec<String>>,
    bodies: Mutex<Vec<String>>,
}

impl FakeHttp {
    pub fn new() -> Arc<FakeHttp> {
        Arc::new(FakeHttp::default())
    }

    pub fn route(&self, url: &str, reply: Reply) {
        self.routes.lock().insert(url.to_string(), reply);
    }

    pub fn clear(&self) {
        self.routes.lock().clear();
    }

    pub fn queue_post(&self, reply: Reply) {
        self.posts.lock().push_back(reply);
    }

    /// How many requests asked for exactly this URL.
    pub fn count(&self, url: &str) -> usize {
        self.hits.lock().iter().filter(|u| *u == url).count()
    }

    pub fn total(&self) -> usize {
        self.hits.lock().len()
    }

    /// Bodies of the POSTs received.
    pub fn bodies(&self) -> Vec<serde_json::Value> {
        self.bodies.lock().iter().filter_map(|b| serde_json::from_str(b).ok()).collect()
    }
}

async fn answer(reply: Reply, url: String) -> Result<Response, NetError> {
    let mut reply = reply;
    loop {
        match reply {
            Reply::After(d, next) => {
                tokio::time::sleep(d).await;
                reply = *next;
            }
            Reply::Json(body) => {
                return Ok(Response { status: 200, body: body.into_bytes(), url, ..Response::default() });
            }
            Reply::Status(status) => return Ok(Response { status, url, ..Response::default() }),
            Reply::Fail => return Err(NetError::Connect("fake: no route".into())),
            Reply::Hang => std::future::pending::<()>().await,
        }
    }
}

impl Http for FakeHttp {
    fn send(&self, req: Request) -> BoxFuture<'_, Result<Response, NetError>> {
        self.hits.lock().push(req.url.clone());
        let reply = if req.method == Method::Post {
            if let Some(body) = &req.body {
                self.bodies.lock().push(String::from_utf8_lossy(body).into_owned());
            }
            let mut posts = self.posts.lock();
            let next = if posts.len() > 1 { posts.pop_front() } else { posts.front().cloned() };
            next.unwrap_or(Reply::Fail)
        } else {
            self.routes.lock().get(&req.url).cloned().unwrap_or(Reply::Fail)
        };
        Box::pin(answer(reply, req.url))
    }
}

// ---- answer builders ---------------------------------------------------------------------

/// A 7TV emote entry; the emote id doubles as the CDN folder.
fn stv_entry(name: &str, id: &str) -> String {
    format!(
        r#"{{"id":"{id}","name":"{name}","data":{{"host":{{"url":"//cdn.7tv.app/emote/{id}","files":[{{"name":"1x.webp"}},{{"name":"2x.webp"}},{{"name":"4x.webp"}}]}}}}}}"#
    )
}

fn list(entries: impl Iterator<Item = String>) -> String {
    entries.collect::<Vec<_>>().join(",")
}

/// `/emote-sets/<id>` and `/emote-sets/global`.
pub fn stv_set(emotes: &[(&str, &str)]) -> Reply {
    Reply::json(format!(r#"{{"id":"x","emotes":[{}]}}"#, list(emotes.iter().map(|(n, i)| stv_entry(n, i)))))
}

/// `/users/twitch/<id>` and `/users/kick/<id>`.
pub fn stv_user(emotes: &[(&str, &str)]) -> Reply {
    Reply::json(format!(
        r#"{{"id":"u","emote_set":{{"id":"x","emotes":[{}]}}}}"#,
        list(emotes.iter().map(|(n, i)| stv_entry(n, i)))
    ))
}

/// A 7TV profile with `(platform, set id)` connections.
pub fn stv_profile(connections: &[(&str, &str)]) -> Reply {
    let c = list(connections.iter().map(|(p, s)| format!(r#"{{"platform":"{p}","emote_set_id":"{s}"}}"#)));
    Reply::json(format!(r#"{{"id":"u","connections":[{c}]}}"#))
}

pub fn ffz(emotes: &[(&str, &str)]) -> Reply {
    Reply::json(format!(
        "[{}]",
        list(emotes.iter().map(|(code, id)| format!(
            r#"{{"id":1,"code":"{code}","images":{{"1x":"https://cdn.frankerfacez.com/emote/{id}/1","2x":"https://cdn.frankerfacez.com/emote/{id}/2"}}}}"#
        )))
    ))
}

pub fn bttv_global(emotes: &[(&str, &str)]) -> Reply {
    Reply::json(format!(
        "[{}]",
        list(emotes.iter().map(|(code, id)| format!(r#"{{"id":"{id}","code":"{code}","imageType":"png"}}"#)))
    ))
}

pub fn bttv_channel(own: &[(&str, &str)], shared: &[(&str, &str)]) -> Reply {
    let f = |l: &[(&str, &str)]| list(l.iter().map(|(code, id)| format!(r#"{{"id":"{id}","code":"{code}"}}"#)));
    Reply::json(format!(r#"{{"id":"c","channelEmotes":[{}],"sharedEmotes":[{}]}}"#, f(own), f(shared)))
}

pub fn stv_url(id: &str) -> String {
    format!("https://cdn.7tv.app/emote/{id}/2x.webp")
}

pub fn bttv_url(id: &str) -> String {
    format!("https://cdn.betterttv.net/emote/{id}/2x")
}

pub fn ffz_url(id: &str) -> String {
    format!("https://cdn.frankerfacez.com/emote/{id}/2")
}

pub const FFZ_GLOBAL: &str = "https://api.betterttv.net/3/cached/frankerfacez/emotes/global";
pub const BTTV_GLOBAL: &str = "https://api.betterttv.net/3/cached/emotes/global";
pub const STV_GLOBAL: &str = "https://7tv.io/v3/emote-sets/global";

pub fn twitch_ffz(room: &str) -> String {
    format!("https://api.betterttv.net/3/cached/frankerfacez/users/twitch/{room}")
}
pub fn twitch_bttv(room: &str) -> String {
    format!("https://api.betterttv.net/3/cached/users/twitch/{room}")
}
pub fn twitch_stv(room: &str) -> String {
    format!("https://7tv.io/v3/users/twitch/{room}")
}
pub fn kick_stv(user: &str) -> String {
    format!("https://7tv.io/v3/users/kick/{user}")
}
pub fn set_url(id: &str) -> String {
    format!("https://7tv.io/v3/emote-sets/{id}")
}
pub fn profile_url(id: &str) -> String {
    format!("https://7tv.io/v3/users/{id}")
}

pub mod ws;

/// A 7TV emote entry as the API and the EventAPI write it.
pub fn stv_emote_json(name: &str, id: &str) -> String {
    stv_entry(name, id)
}

/// `/users/twitch/<id>` and `/users/kick/<id>` with real-looking set and user ids.
pub fn stv_user_with(set: &str, user: &str, set_name: &str, emotes: &[(&str, &str)]) -> Reply {
    Reply::json(format!(
        r#"{{"id":"1","platform":"KICK","emote_set_id":"{set}","emote_set":{{"id":"{set}","name":"{set_name}","emotes":[{}]}},"user":{{"id":"{user}"}}}}"#,
        list(emotes.iter().map(|(n, i)| stv_entry(n, i)))
    ))
}

/// `/emote-sets/<id>` with its real id.
pub fn stv_set_with(set: &str, emotes: &[(&str, &str)]) -> Reply {
    Reply::json(format!(
        r#"{{"id":"{set}","name":"Linked","emotes":[{}]}}"#,
        list(emotes.iter().map(|(n, i)| stv_entry(n, i)))
    ))
}
