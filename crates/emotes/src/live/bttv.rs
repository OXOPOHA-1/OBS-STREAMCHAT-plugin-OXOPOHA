//! The BetterTTV socket (`wss://sockets.betterttv.net/ws`), for the channel emotes of Twitch
//! channels.
//!
//! Messages are `{ "name": <event>, "data": <object> }` both ways. The client joins a channel
//! with `join_channel { name: "twitch:<room id>" }` and leaves it with `part_channel`; the
//! server then sends `emote_create { channel, emote: { id, code } }`,
//! `emote_update { channel, emote: { id, code } }` and `emote_delete { channel, emoteId }`.
//! There is no heartbeat and no resume: after any reconnect the followed channels are reloaded.

use std::collections::BTreeSet;
use std::sync::{Arc, Weak};

use serde_json::{Value, json};
use streamchat_core::net::{WsConn, WsDial, WsEvent};
use tokio::sync::watch;
use tokio::time::{Instant, sleep};

use super::{Backoff, CONNECT_TIMEOUT, Edit, MAX_MESSAGE, STABLE, printable};
use crate::map::{bttv_url, text};
use crate::sources::Service;
use crate::state::Inner;

pub(crate) const URL: &str = "wss://sockets.betterttv.net/ws";

/// The changes one event makes to a channel's BetterTTV list.
#[derive(Debug, PartialEq)]
pub(crate) struct Event {
    /// `twitch:<room id>`, which is also the set key.
    pub channel: String,
    pub edits: Vec<Edit>,
    /// `(added, removed, updated)`.
    pub counts: (usize, usize, usize),
}

pub(crate) fn parse(raw: &str) -> Option<Event> {
    let v: Value = serde_json::from_str(raw).ok()?;
    let name = v.get("name")?.as_str()?;
    let data = v.get("data")?;
    let channel = text(data, "channel")?.to_string();
    let emote = data.get("emote");
    let id = emote.and_then(|e| text(e, "id"));
    let code = emote.and_then(|e| text(e, "code"));
    let (edits, counts) = match name {
        "emote_create" => {
            let (code, url) = (code?, bttv_url(id?)?);
            (vec![Edit::Put { name: code.to_string(), url }], (1, 0, 0))
        }
        "emote_update" => {
            let (id, code) = (id?, code?);
            let url = bttv_url(id)?;
            (vec![Edit::RemoveId { id: id.to_string() }, Edit::Put { name: code.to_string(), url }], (0, 0, 1))
        }
        "emote_delete" => {
            let id = text(data, "emoteId")?;
            bttv_url(id)?;
            (vec![Edit::RemoveId { id: id.to_string() }], (0, 1, 0))
        }
        _ => return None,
    };
    Some(Event { channel, edits, counts })
}

fn channel_message(name: &str, channel: &str) -> String {
    json!({ "name": name, "data": { "name": channel } }).to_string()
}

impl Inner {
    /// The followed Twitch channels (their set keys are the socket's channel names).
    pub(crate) fn bttv_channels(&self) -> BTreeSet<String> {
        let now = self.now();
        let st = self.state.lock();
        st.set_spec
            .iter()
            .filter(|(key, spec)| {
                key.starts_with("twitch:")
                    && spec.sources.iter().any(|s| s.service == Service::Bttv)
                    && st.followed(key, now)
            })
            .map(|(key, _)| key.clone())
            .collect()
    }

    fn bttv_event(self: &Arc<Self>, event: Event) {
        if !self.bttv_channels().contains(&event.channel) {
            return;
        }
        self.apply_live(Service::Bttv, std::slice::from_ref(&event.channel), &event.edits);
        let (added, removed, updated) = event.counts;
        log::info!(target: "emotes", "bttv: {}: +{added} -{removed} ~{updated}", printable(&event.channel));
    }

    fn bttv_refresh(self: &Arc<Self>) {
        for key in self.bttv_channels() {
            self.reload_set(&key);
        }
    }
}

enum End {
    Dropped,
    Idle,
    Gone,
}

/// Keeps one socket open while any Twitch channel is followed.
pub(crate) async fn run(inner: Weak<Inner>, dial: Arc<dyn WsDial>, url: String) {
    let Some(mut wake) = inner.upgrade().map(|i| i.live_wake.subscribe()) else { return };
    let mut backoff = Backoff::default();
    let mut lost = false;
    loop {
        let Some(wanted) = inner.upgrade().map(|i| i.bttv_channels()) else { return };
        if wanted.is_empty() {
            lost = false;
            if wake.changed().await.is_err() {
                return;
            }
            continue;
        }
        let conn = match dial.connect(&url, &[], CONNECT_TIMEOUT).await {
            Ok(conn) => conn,
            Err(e) => {
                log::debug!(target: "emotes", "bttv: cannot connect: {e}");
                sleep(backoff.delay()).await;
                continue;
            }
        };
        if std::mem::take(&mut lost) {
            // Nothing said while disconnected is replayed.
            match inner.upgrade() {
                Some(this) => this.bttv_refresh(),
                None => return,
            }
        }
        let opened = Instant::now();
        let end = session(&inner, conn, &mut wake).await;
        if opened.elapsed() >= STABLE {
            backoff.reset();
        }
        match end {
            End::Gone => return,
            End::Idle => {}
            End::Dropped => {
                lost = true;
                sleep(backoff.delay()).await;
            }
        }
    }
}

async fn session(inner: &Weak<Inner>, mut conn: WsConn, wake: &mut watch::Receiver<u64>) -> End {
    let mut joined = BTreeSet::new();
    loop {
        let Some(this) = inner.upgrade() else { return End::Gone };
        let wanted = this.bttv_channels();
        for channel in joined.difference(&wanted).cloned().collect::<Vec<_>>() {
            if !conn.send(channel_message("part_channel", &channel)).await {
                return End::Dropped;
            }
            joined.remove(&channel);
        }
        for channel in wanted.difference(&joined).cloned().collect::<Vec<_>>() {
            if !conn.send(channel_message("join_channel", &channel)).await {
                return End::Dropped;
            }
            joined.insert(channel);
        }
        if joined.is_empty() {
            log::debug!(target: "emotes", "bttv: nothing to follow, closing");
            return End::Idle;
        }
        drop(this);
        loop {
            tokio::select! {
                event = conn.next() => match event {
                    WsEvent::Text(raw) => {
                        if raw.len() > MAX_MESSAGE {
                            log::debug!(target: "emotes", "bttv: skipping a {} byte message", raw.len());
                            continue;
                        }
                        let Some(this) = inner.upgrade() else { return End::Gone };
                        if let Some(event) = parse(&raw) {
                            this.bttv_event(event);
                        }
                    }
                    WsEvent::Closed(why) => {
                        log::debug!(target: "emotes", "bttv: connection closed: {}", printable(&why));
                        return End::Dropped;
                    }
                },
                changed = wake.changed() => match changed {
                    Ok(()) => break,
                    Err(_) => return End::Gone,
                },
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_three_emote_events() {
        let create = r#"{"name":"emote_create","data":{"channel":"twitch:100","emote":{"id":"5a","code":"Hype","imageType":"png","animated":false,"user":{"id":"u"}}}}"#;
        let e = parse(create).unwrap();
        assert_eq!(e.channel, "twitch:100");
        assert_eq!(e.edits, [Edit::Put { name: "Hype".into(), url: "https://cdn.betterttv.net/emote/5a/2x".into() }]);
        assert_eq!(e.counts, (1, 0, 0));

        let update = r#"{"name":"emote_update","data":{"channel":"twitch:100","emote":{"id":"5a","code":"Hyped"}}}"#;
        let e = parse(update).unwrap();
        assert_eq!(e.edits[0], Edit::RemoveId { id: "5a".into() });
        assert_eq!(e.counts, (0, 0, 1));

        let delete = r#"{"name":"emote_delete","data":{"channel":"twitch:100","emoteId":"5a"}}"#;
        assert_eq!(parse(delete).unwrap().edits, [Edit::RemoveId { id: "5a".into() }]);

        for junk in [
            r#"{"name":"lookup_user","data":{"channel":"twitch:100"}}"#,
            r#"{"name":"emote_delete","data":{"channel":"twitch:100","emoteId":"../x"}}"#,
            r#"{"name":"emote_create","data":{"emote":{"id":"5a","code":"x"}}}"#,
            "[]",
        ] {
            assert_eq!(parse(junk), None, "{junk}");
        }
    }

    #[test]
    fn join_messages_name_the_channel() {
        let v: Value = serde_json::from_str(&channel_message("join_channel", "twitch:100")).unwrap();
        assert_eq!(v, json!({ "name": "join_channel", "data": { "name": "twitch:100" } }));
    }
}
