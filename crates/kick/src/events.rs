//! Turning Pusher frames from Kick into chat messages, events and moderation actions.
//!
//! A frame is `{"event": "App\\Events\\ChatMessageEvent", "channel": "...", "data": "<JSON text>"}`:
//! the payload is JSON encoded a second time, and the PHP namespace prefix is optional.
//!
//! Kick events without an id of their own get one built from their content, a 10-second time slot
//! and a repeat counter ([`KickChat::event_id`]). The same chat connected twice therefore produces
//! the same ids, which the hub deduplicates, while a viewer redeeming the same reward twice in a
//! row still gets two entries.

use std::time::Duration;

use serde_json::Value;
use streamchat_core::model::{
    Badge, EventInfo, Message, Part, Platform, Reason, ReasonKind, Selector, User, normalize_parts,
};
use streamchat_core::util::name_color;
use streamchat_core::{t, tn};

use crate::api::SubBadge;
use crate::chat::KickChat;
use crate::js::{self, OrderedJson};

/// A subscription from the channel feed waits this long for the chat-side copy, which knows months.
pub(crate) const SUB_WAIT: Duration = Duration::from_millis(3000);
/// A chat-side subscription seen this recently suppresses the channel-side one.
const SUB_RECENT_MS: u64 = 15_000;
const EVENT_SLOT_MS: u64 = 10_000;

/// What an event entry shows.
struct EventSpec {
    /// The id after `kk:ev:`.
    id: String,
    user: Option<String>,
    user_id: Option<String>,
    user_color: Option<String>,
    kind: &'static str,
    label: String,
    text: Option<String>,
    color: Option<String>,
    gift: bool,
}

impl EventSpec {
    fn new(id: String, user: Option<String>, kind: &'static str, label: String) -> EventSpec {
        EventSpec { id, user, user_id: None, user_color: None, kind, label, text: None, color: None, gift: false }
    }
}

/// `String(v)` for an optional id: `None` for absent and `null`.
fn id_text(v: Option<&Value>) -> Option<String> {
    v.filter(|x| !x.is_null()).map(|x| js::text(Some(x)))
}

/// Splits Kick's `[emote:<id>:<name>]` tokens out of the text.
pub(crate) fn kick_parts(content: &str) -> Vec<Part> {
    const OPEN: &str = "[emote:";
    let mut parts = Vec::new();
    let mut last = 0;
    let mut from = 0;
    while let Some(i) = content.get(from..).and_then(|r| r.find(OPEN)).map(|i| from + i) {
        let after = &content[i + OPEN.len()..];
        let id_len = after.find(|c: char| !c.is_ascii_digit()).unwrap_or(after.len());
        let token = (id_len > 0 && after[id_len..].starts_with(':'))
            .then(|| {
                let name_start = id_len + 1;
                after[name_start..]
                    .find(']')
                    .map(|end| (&after[..id_len], &after[name_start..name_start + end], name_start + end + 1))
            })
            .flatten();
        match token {
            Some((id, name, len)) => {
                if i > last {
                    parts.push(Part::text(&content[last..i]));
                }
                parts.push(Part::emote(name, format!("https://files.kick.com/emotes/{id}/fullsize")));
                last = i + OPEN.len() + len;
                from = last;
            }
            None => from = i + 1,
        }
    }
    if last < content.len() {
        parts.push(Part::text(&content[last..]));
    }
    parts
}

/// Why a user's messages disappear: a permanent ban, or a timeout of so many minutes.
/// Kick sends `{permanent: true}` or `{permanent: false, duration: <minutes>, expires_at}`.
pub(crate) fn ban_reason(d: &Value, now_ms: u64) -> Reason {
    if d.get("permanent") == Some(&Value::Bool(true)) {
        return Reason::BAN;
    }
    let mut minutes = js::number(d.get("duration"));
    if minutes.is_nan() || minutes <= 0.0 {
        let expires = js::str_of(d.get("expires_at")).and_then(js::parse_date_ms).unwrap_or(0);
        minutes = (expires as f64 - now_ms as f64) / 60_000.0;
    }
    if minutes > 0.0 {
        Reason::timeout(minutes)
    } else if d.get("permanent") == Some(&Value::Bool(false)) {
        Reason { kind: ReasonKind::Timeout, minutes: None }
    } else {
        Reason::BAN
    }
}

/// Kick's chat badges. A subscriber gets the channel's own badge image: the one for the longest
/// subscription not longer than theirs.
pub(crate) fn kick_badges(list: Option<&Value>, sub_badges: &[SubBadge]) -> Vec<Badge> {
    let mut out = Vec::new();
    for b in list.and_then(Value::as_array).into_iter().flatten() {
        let kind = js::str_of(b.get("type")).unwrap_or("");
        if kind == "subscriber" {
            let n = js::number_or_zero(b.get("count"));
            let url = sub_badges.iter().rfind(|sb| sb.months <= n.max(1.0)).map(|sb| sb.url.clone());
            let title =
                if n >= 1.0 { tn!("Kick.Badge.SubscriberMonths", n as u64) } else { t!("Kick.Badge.Subscriber") };
            out.push(Badge { kind: "subscriber".into(), title, url });
            continue;
        }
        let (kind, key) = match kind {
            "broadcaster" => ("broadcaster", "Kick.Badge.Broadcaster"),
            "moderator" => ("moderator", "Kick.Badge.Moderator"),
            "vip" => ("vip", "Kick.Badge.Vip"),
            "og" => ("og", "Kick.Badge.Og"),
            "founder" => ("founder", "Kick.Badge.Founder"),
            "verified" => ("verified", "Kick.Badge.Verified"),
            "staff" => ("staff", "Kick.Badge.Staff"),
            "sub_gifter" => ("gifter", "Kick.Badge.Gifter"),
            "bot" => ("bot", "Kick.Badge.Bot"),
            _ => continue,
        };
        out.push(Badge::new(kind, t!(key)));
    }
    out
}

/// The `chunk_details` of a gifted-subscriptions frame exactly as Kick wrote it (key order matters
/// for the id), or `None` when it is absent or empty.
fn chunk_details(frame: &str) -> Option<String> {
    let f: OrderedJson = serde_json::from_str(frame).ok()?;
    let data = f.get("data")?;
    let parsed;
    let data = match data {
        OrderedJson::String(s) => {
            parsed = serde_json::from_str::<OrderedJson>(s).ok()?;
            &parsed
        }
        other => other,
    };
    data.get("chunk_details").filter(|c| c.truthy()).map(OrderedJson::stringify)
}

impl KickChat {
    /// Handles one Pusher frame (not a `pusher:*` control frame).
    pub(crate) fn handle_frame(&self, text: &str) {
        let Ok(m) = serde_json::from_str::<Value>(text) else { return };
        let event = js::truthy_text(m.get("event")).unwrap_or_default();
        let data = match m.get("data") {
            Some(Value::String(s)) => serde_json::from_str(s).unwrap_or_else(|_| Value::String(s.clone())),
            Some(other) => other.clone(),
            None => Value::Null,
        };
        self.on_event(&event, &data, Some(text));
    }

    fn on_event(&self, event: &str, d: &Value, frame: Option<&str>) {
        let ev = event.strip_prefix("App\\Events\\").unwrap_or(event);
        let room = self.room_text();
        match ev {
            "ChatMessageEvent" => self.on_chat(d),
            // Removed by a moderator or by Kick's AI moderation (aiModerated, violatedRules).
            "MessageDeletedEvent" => {
                if let Some(id) = js::truthy_text(d.get("message").and_then(|m| m.get("id"))) {
                    let ai = matches!(d.get("aiModerated"), Some(Value::Bool(true)))
                        || js::str_of(d.get("aiModerated")) == Some("true");
                    self.sink.remove(
                        &Selector::Id { id: format!("kk:{id}") },
                        if ai { Reason::AI } else { Reason::DELETED },
                    );
                }
            }
            "UserBannedEvent" => {
                if let Some(user_id) = js::truthy_text(d.get("user").and_then(|u| u.get("id"))) {
                    let sel =
                        Selector::User { platform: Platform::Kick, channel: Some(self.slug().to_string()), user_id };
                    self.sink.remove(&sel, ban_reason(d, self.now()));
                }
            }
            "ChatroomClearEvent" => self.sink.clear(Platform::Kick, self.slug()),
            // A Kicks gift was refunded: take it off the screen too.
            "KicksGiftedDeleted" => {
                let id =
                    d.get("gifted_transaction_id").filter(|v| !v.is_null()).or_else(|| d.get("gift_transaction_id"));
                if matches!(id, Some(Value::String(_) | Value::Number(_))) {
                    let id = js::text(id);
                    if !id.is_empty() {
                        self.sink.remove(&Selector::Id { id: format!("kk:ev:kicks:{id}") }, Reason::DELETED);
                    }
                }
            }
            "SubscriptionEvent" => {
                let Some(name) = js::str_of(d.get("username")).filter(|s| !s.is_empty()) else { return };
                let k = name.to_lowercase();
                let months = js::number_or_zero(d.get("months"));
                self.sub_seen(&k);
                let id = self.event_id(&format!("sub:{room}:{k}:{}", js::number_text(months)));
                let label =
                    if months > 1.0 { tn!("Kick.Event.SubMonths", months as u64) } else { t!("Kick.Event.Sub") };
                self.push_event(EventSpec::new(id, Some(name.to_string()), "sub", label));
            }
            // The same subscription seen from the channel: sometimes alone, sometimes next to SubscriptionEvent.
            "ChannelSubscriptionEvent" => self.channel_sub(d.get("username")),
            "NewActivityFeedEvent" => {
                if js::str_of(d.get("type")) == Some("new_subscriber") {
                    self.channel_sub(d.get("username"));
                }
            }
            "GiftedSubscriptionsEvent" => self.on_gifted_subs(d, frame, &room),
            "StreamHostEvent" => {
                let n = js::number_or_zero(d.get("number_viewers"));
                let host = d.get("host_username");
                let id = self.event_id(&format!("raid:{room}:{}", js::text(host).to_lowercase()));
                let label = tn!("Kick.Event.Raid", n.max(0.0) as u64);
                self.push_event(EventSpec::new(id, js::truthy_text(host), "raid", label));
            }
            // A channel-points reward, with the viewer's text when the reward asks for one.
            "RewardRedeemedEvent" => {
                if !js::truthy(d.get("reward_title")) {
                    return;
                }
                let title = js::text(d.get("reward_title"));
                let user = js::truthy_text(d.get("username")).unwrap_or_default();
                let input = js::truthy_text(d.get("user_input")).unwrap_or_default();
                let hash = js::hash36(&format!("{title}\n{input}"));
                let id = self.event_id(&format!("reward:{room}:{}:{hash}", user.to_lowercase()));
                let mut spec = EventSpec::new(id, Some(user), "reward", t!("Kick.Event.Reward", title = title));
                spec.user_id = id_text(d.get("user_id"));
                spec.text = js::truthy_text(d.get("user_input"));
                spec.color =
                    js::is_color(d.get("reward_background_color")).then(|| js::text(d.get("reward_background_color")));
                self.push_event(spec);
            }
            _ => self.on_kicks(ev, d, &room),
        }
    }

    fn on_gifted_subs(&self, d: &Value, frame: Option<&str>, room: &str) {
        let names = d.get("gifted_usernames").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
        // Gifted subscriptions arrive one by one as well; they must not show up as new subscribers.
        for name in names.iter().filter_map(Value::as_str) {
            self.sub_seen(&name.to_lowercase());
        }
        let total = js::number_or_zero(d.get("gifted_total"));
        let n = if !names.is_empty() {
            names.len() as u64
        } else if total >= 1.0 {
            total as u64
        } else {
            1
        };
        let gifter = d.get("gifter_username");
        let id = match js::truthy_text(d.get("correlation_id")) {
            Some(corr) => {
                let chunk = if js::truthy(d.get("chunk_details")) {
                    frame
                        .and_then(chunk_details)
                        .or_else(|| d.get("chunk_details").map(Value::to_string))
                        .map(|c| format!(":{}", js::hash36(&c)))
                        .unwrap_or_default()
                } else {
                    String::new()
                };
                format!("gift:{corr}{chunk}")
            }
            None => self.event_id(&format!("gift:{room}:{}:{n}", js::text(gifter).to_lowercase())),
        };
        let spec = EventSpec::new(id, js::truthy_text(gifter), "sub", tn!("Kick.Event.GiftSubs", n));
        self.push_event(EventSpec { gift: true, ..spec });
    }

    /// Kicks: paid gifts (`KicksGifted`). Leaderboards and goals are not shown.
    fn on_kicks(&self, ev: &str, d: &Value, room: &str) {
        let lower = ev.to_ascii_lowercase();
        let is_kicks = lower.starts_with("kicksgift") || lower.starts_with("kickgift");
        let sender = d.get("sender");
        let Some(sender_name) = js::truthy_text(sender.and_then(|s| s.get("username"))) else { return };
        if !is_kicks {
            return;
        }
        let gift = d.get("gift");
        // `gift.amount ?? amount`: a top-level `null` stays `null` (it is part of the fallback id).
        let amount = gift.and_then(|g| g.get("amount")).filter(|v| !v.is_null()).or_else(|| d.get("amount"));
        let shown = |v: Option<&Value>| v.filter(|x| !x.is_null() && x.as_str() != Some("")).map(|x| js::text(Some(x)));
        let label: Vec<String> = [Some(t!("Kick.Event.Kicks")), shown(gift.and_then(|g| g.get("name"))), shown(amount)]
            .into_iter()
            .flatten()
            .collect();
        let id = match js::truthy_text(d.get("gift_transaction_id")) {
            Some(tx) => format!("kicks:{tx}"),
            None => self.event_id(&format!("kicks:{room}:{}:{}", sender_name.to_lowercase(), js::text(amount))),
        };
        let color = sender.and_then(|s| s.get("username_color"));
        let mut spec = EventSpec::new(id, Some(sender_name), "superchat", label.join(" · "));
        spec.user_id = id_text(sender.and_then(|s| s.get("id")));
        spec.user_color = js::is_color(color).then(|| js::text(color));
        spec.text = js::truthy_text(d.get("message"));
        self.push_event(spec);
    }

    /// A chat message (live, or loaded after a reconnect).
    pub(crate) fn on_chat(&self, d: &Value) {
        let Some(id) = js::truthy_text(d.get("id")) else { return };
        let (sub_badges, emote_key) = {
            let mut st = self.state();
            if !st.seen.insert(&id) {
                return;
            }
            let at = js::str_of(d.get("created_at")).and_then(js::parse_date_ms).unwrap_or(0);
            st.last_at = st.last_at.max(at);
            (st.info.as_ref().and_then(|i| i.sub_badges.clone()).unwrap_or_default(), st.emote_key())
        };
        let sender = d.get("sender").filter(|s| js::truthy(Some(s)));
        let field = |k: &str| sender.and_then(|s| s.get(k));
        let identity = field("identity");
        let raw_name = js::truthy_text(field("username")).unwrap_or_else(|| "???".into());
        let name = js::strip_at(&raw_name).to_string();
        // A subscription renewal the viewer shared in chat, with their message.
        let event = (js::str_of(d.get("type")) == Some("celebration"))
            .then(|| d.get("metadata").and_then(|m| m.get("celebration")))
            .flatten()
            .filter(|c| js::truthy(Some(c)))
            .filter(|c| js::truthy_text(c.get("type")).is_some_and(|t| t.to_lowercase().contains("subscri")))
            .map(|c| {
                let n = js::number_or_zero(c.get("total_months"));
                let label = if n >= 1.0 { tn!("Kick.Event.SubMonths", n as u64) } else { t!("Kick.Event.Sub") };
                EventInfo { kind: "sub".into(), label, ..Default::default() }
            });
        let color = js::truthy_text(identity.and_then(|i| i.get("color"))).unwrap_or_else(|| name_color(&name));
        let user = User {
            id: Some(id_text(field("id")).unwrap_or_default()),
            badges: kick_badges(identity.and_then(|i| i.get("badges")), &sub_badges),
            name,
            color,
            avatar: None,
        };
        let content = js::truthy_text(d.get("content")).unwrap_or_default();
        let parts = self.parts(&content, emote_key.as_deref());
        let mut msg = Message::new(format!("kk:{id}"), Platform::Kick, self.slug(), user, parts);
        if js::str_of(d.get("type")) == Some("reply") {
            msg.reply =
                js::str_of(d.get("metadata").and_then(|m| m.get("original_sender")).and_then(|s| s.get("username")))
                    .map(|n| js::strip_at(n).to_string());
        }
        msg.event = event;
        self.push(msg);
    }

    fn parts(&self, content: &str, emote_key: Option<&str>) -> Vec<Part> {
        normalize_parts(self.services.emotes.apply(kick_parts(content), emote_key))
    }

    fn push_event(&self, spec: EventSpec) {
        let raw_name = spec.user.filter(|u| !u.is_empty()).unwrap_or_else(|| "Kick".into());
        let name = js::strip_at(&raw_name).to_string();
        let color = spec.user_color.unwrap_or_else(|| name_color(&name));
        let parts = match spec.text.filter(|t| !t.is_empty()) {
            Some(text) => {
                let key = self.state().emote_key();
                self.parts(&text, key.as_deref())
            }
            None => Vec::new(),
        };
        let user = User { id: spec.user_id, name, color, badges: Vec::new(), avatar: None };
        let mut msg = Message::new(format!("kk:ev:{}", spec.id), Platform::Kick, self.slug(), user, parts);
        msg.event = Some(EventInfo { kind: spec.kind.into(), label: spec.label, color: spec.color, gift: spec.gift });
        self.push(msg);
    }

    /// An id for an event that has none: content + 10-second slot + how many times it was seen
    /// in that slot.
    pub(crate) fn event_id(&self, base: &str) -> String {
        let slot = self.now() / EVENT_SLOT_MS;
        let key = format!("{base}:{slot}");
        let mut st = self.state();
        let n = st.event_counts.get(&key).copied().unwrap_or(0);
        st.event_counts.insert(key.clone(), n + 1);
        if st.event_counts.len() > 300 {
            st.event_counts
                .retain(|k, _| k.rsplit(':').next().and_then(|s| s.parse::<u64>().ok()).is_some_and(|s| s + 1 >= slot));
        }
        if n > 0 { format!("{key}:{n}") } else { key }
    }

    fn sub_seen(&self, name: &str) {
        let now = self.now();
        let mut st = self.state();
        st.subs.insert(name.to_string(), now);
        if st.subs.len() > 200 {
            st.subs.retain(|_, at| now.saturating_sub(*at) <= 60_000);
        }
    }

    fn recent_sub(&self, name: &str) -> bool {
        let now = self.now();
        self.state().subs.get(name).is_some_and(|at| now.saturating_sub(*at) < SUB_RECENT_MS)
    }

    /// A subscription from the channel feed: wait a moment, and show it only if the chat did not
    /// report the same subscription (with its months) in the meantime.
    fn channel_sub(&self, name: Option<&Value>) {
        let Some(name) = js::str_of(name).filter(|n| !n.is_empty()) else { return };
        let k = name.to_lowercase();
        if self.recent_sub(&k) || !self.state().pending.insert(k.clone()) {
            return;
        }
        let id = self.event_id(&format!("sub:{}:{k}:0", self.room_text()));
        let Some(me) = self.this() else { return };
        let name = name.to_string();
        self.spawn(async move {
            tokio::time::sleep(SUB_WAIT).await;
            me.state().pending.remove(&k);
            if me.is_stopped() || me.recent_sub(&k) {
                return;
            }
            me.sub_seen(&k);
            me.push_event(EventSpec::new(id, Some(name), "sub", t!("Kick.Event.Sub")));
        });
    }

    /// `String(chatroomId)` as it appears inside event ids.
    fn room_text(&self) -> String {
        self.state().room.map_or_else(|| "null".into(), |r| r.to_string())
    }
}
