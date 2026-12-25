//! YouTube chat renderers → [`Message`].

use serde_json::Value;
use streamchat_core::model::{Badge, Emote, EventInfo, Message, Part, Platform, User, normalize_parts};
use streamchat_core::services::EmoteBook;
use streamchat_core::t;
use streamchat_core::util::name_color;

use crate::context::YT;
use crate::web::{at, is_http_url, query_param, split_url, text_of, truthy, truthy_text};

/// The author's picture: the smallest thumbnail that is still sharp at chat size (YouTube lists
/// 32 and 64 px), on YouTube's image host.
fn author_photo(r: &Value) -> Option<String> {
    let thumbs = r.get("authorPhoto")?.get("thumbnails")?.as_array()?;
    let url = thumbs.iter().rev().find_map(|t| t.get("url")?.as_str())?;
    let url = if url.starts_with("//") { format!("https:{url}") } else { url.to_string() };
    url.starts_with("https://").then_some(url)
}

/// Builds the message for one chat item (`{ "<renderer>": { … } }`). `None` for items that are not
/// shown: placeholders of held messages, "welcome" notices, unknown renderers, items without an id.
pub(crate) fn to_message(item: &Value, channel: &str, emotes: &dyn EmoteBook) -> Option<Message> {
    let (kind, r) = renderer(item)?;
    let id = truthy_text(r.get("id"))?;
    let author = runs_text(r.get("authorName"));
    let channel_id = || r.get("authorExternalChannelId").and_then(Value::as_str).map(String::from);
    let base = |name: String, user_id: Option<String>, badges: Option<&Value>, parts: Vec<Part>, event: EventInfo| {
        let user =
            User { id: user_id, color: name_color(&name), name, badges: yt_badges(badges), avatar: author_photo(r) };
        let mut m = Message::new(format!("yt:{id}"), Platform::Youtube, channel, user, parts);
        m.event = Some(event);
        m
    };
    let event =
        |kind: &str, label: String, color: Option<String>| EventInfo { kind: kind.into(), label, color, gift: false };
    let msg = match kind {
        "liveChatTextMessageRenderer" => {
            let user = User {
                id: channel_id(),
                color: name_color(&author),
                name: author,
                badges: yt_badges(r.get("authorBadges")),
                avatar: author_photo(r),
            };
            return Some(Message::new(
                format!("yt:{id}"),
                Platform::Youtube,
                channel,
                user,
                parts(r.get("message"), emotes),
            ));
        }
        "liveChatPaidMessageRenderer" => {
            let amount = runs_text(r.get("purchaseAmountText"));
            let ev =
                event("superchat", t!("YouTube.Event.SuperChat", amount = amount), argb(r.get("bodyBackgroundColor")));
            base(author, channel_id(), r.get("authorBadges"), parts(r.get("message"), emotes), ev)
        }
        "liveChatPaidStickerRenderer" => {
            let url = best_thumb(at(r, &["sticker", "thumbnails"]));
            let amount = runs_text(r.get("purchaseAmountText"));
            let color = if truthy(r.get("backgroundColor")) {
                r.get("backgroundColor")
            } else {
                r.get("moneyChipBackgroundColor")
            };
            let ev = event("superchat", t!("YouTube.Event.SuperSticker", amount = amount), argb(color));
            base(author, channel_id(), r.get("authorBadges"), url.map(|u| big("sticker", u)).into_iter().collect(), ev)
        }
        "liveChatMembershipItemRenderer" => {
            let label = Some(runs_text(r.get("headerPrimaryText")))
                .filter(|s| !s.is_empty())
                .or_else(|| Some(runs_text(r.get("headerSubtext"))).filter(|s| !s.is_empty()))
                .unwrap_or_else(|| t!("YouTube.Event.NewMember"));
            base(
                author,
                channel_id(),
                r.get("authorBadges"),
                parts(r.get("message"), emotes),
                event("member", label, None),
            )
        }
        // Paid gifts ("Star", "Heart"…): a newer kind of item, without the author's channel id.
        "giftMessageViewModel" => {
            let name = js_trim(&truthy_text(at(r, &["authorName", "content"])).unwrap_or_default()).to_string();
            let name = [name, author].into_iter().find(|n| !n.is_empty()).unwrap_or_else(|| t!("YouTube.Gift.Viewer"));
            let url = best_thumb(at(r, &["giftImage", "sources"]));
            let a11y = truthy_text(r.get("giftImageA11yLabel"));
            let label = truthy_text(at(r, &["text", "content"]))
                .or_else(|| a11y.clone())
                .unwrap_or_else(|| t!("YouTube.Gift.Label"));
            let label = capitalize(js_trim(&label));
            let emote_name = a11y.unwrap_or_else(|| t!("YouTube.Gift.Name"));
            let user_id = format!("name:{name}");
            let parts = url.map(|u| big(&emote_name, u)).into_iter().collect();
            base(name, Some(user_id), None, parts, event("superchat", label, None))
        }
        // "Is now a member: a gift from @…"
        "liveChatSponsorshipsGiftRedemptionAnnouncementRenderer" => base(
            author,
            channel_id(),
            r.get("authorBadges"),
            parts(r.get("message"), emotes),
            event("member", t!("YouTube.Event.GiftRedeemed"), None),
        ),
        "liveChatSponsorshipsGiftPurchaseAnnouncementRenderer" => {
            let h = at(r, &["header", "liveChatSponsorshipsHeaderRenderer"]);
            let field = |k: &str| h.and_then(|h| h.get(k));
            let name = Some(runs_text(field("authorName"))).filter(|n| !n.is_empty()).unwrap_or(author);
            let label = Some(runs_text(field("primaryText")))
                .filter(|l| !l.is_empty())
                .unwrap_or_else(|| t!("YouTube.Event.GiftPurchase"));
            let event = EventInfo { gift: true, ..event("member", label, None) };
            base(name, channel_id(), field("authorBadges"), Vec::new(), event)
        }
        // liveChatPlaceholderItemRenderer (a held message; its replacement comes later) and
        // liveChatViewerEngagementMessageRenderer (a "welcome" notice) are not shown.
        _ => return None,
    };
    Some(msg)
}

/// Renderers that become messages.
const SHOWN_RENDERERS: [&str; 7] = [
    "liveChatTextMessageRenderer",
    "liveChatPaidMessageRenderer",
    "liveChatPaidStickerRenderer",
    "liveChatMembershipItemRenderer",
    "giftMessageViewModel",
    "liveChatSponsorshipsGiftRedemptionAnnouncementRenderer",
    "liveChatSponsorshipsGiftPurchaseAnnouncementRenderer",
];

/// The renderer of a chat item, `{ "<renderer>": { … } }`. An item has a single key; should YouTube
/// ever add a sibling field, the known renderer still wins (parsed JSON objects do not keep the
/// order of their keys, so "the first key" would be the alphabetically first one).
fn renderer(item: &Value) -> Option<(&str, &Value)> {
    let map = item.as_object()?;
    SHOWN_RENDERERS
        .iter()
        .find_map(|k| map.get_key_value(*k))
        .or_else(|| map.iter().next())
        .map(|(k, v)| (k.as_str(), v))
}

/// The item's own time in ms (`timestampUsec`), or 0 when it has none (gifts).
pub(crate) fn item_ts(item: &Value) -> i64 {
    let Some((_, r)) = renderer(item) else { return 0 };
    let usec = match r.get("timestampUsec") {
        Some(Value::String(s)) => s.trim().parse::<f64>().ok(),
        Some(Value::Number(n)) => n.as_f64(),
        _ => None,
    };
    usec.filter(|u| u.is_finite()).map_or(0, |u| (u / 1000.0).round() as i64)
}

fn big(name: &str, url: String) -> Part {
    Part::Emote(Emote { name: name.into(), url, emoji: None, char: None, big: true })
}

/// Text and emoji. Every YouTube emoji (standard ones, YouTube's own like `:eyes-purple-crying:`
/// and channel emoji) comes with an image.
fn parts(message: Option<&Value>, emotes: &dyn EmoteBook) -> Vec<Part> {
    let mut out = Vec::new();
    let runs = message.and_then(|m| m.get("runs")).and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    for run in runs {
        if let Some(e) = run.get("emoji").filter(|e| truthy(Some(e))) {
            let emoji_id = truthy_text(e.get("emojiId"));
            let name = truthy_text(at(e, &["shortcuts", "0"])).or_else(|| emoji_id.clone()).unwrap_or_default();
            let custom = truthy(e.get("isCustomEmoji"));
            match best_thumb(at(e, &["image", "thumbnails"])) {
                Some(url) => {
                    // A standard emoji (😂, 🏳️‍🌈) arrives as an image: keep the character too, so
                    // replacement rules written with the character work on YouTube as well.
                    let char = match e.get("emojiId") {
                        Some(Value::String(s)) if !custom && !s.contains('/') => Some(s.clone()),
                        _ => None,
                    };
                    if custom {
                        let shortcuts =
                            e.get("shortcuts").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
                        for sc in shortcuts.iter().filter_map(Value::as_str) {
                            emotes.learn_youtube(sc, &url);
                        }
                    }
                    out.push(Part::Emote(Emote { name, url, emoji: Some(!custom), char, big: false }));
                }
                None => out.push(Part::text(emoji_id.unwrap_or(name))),
            }
        } else if let Some(text) = run.get("text").filter(|t| !t.is_null()) {
            let text = text_of(Some(text)).unwrap_or_default();
            out.push(Part::text(full_link(run, &text).unwrap_or(text)));
        }
    }
    if out.is_empty()
        && let Some(simple) = truthy_text(message.and_then(|m| m.get("simpleText")))
    {
        out.push(Part::text(simple));
    }
    normalize_parts(emotes.apply_youtube(emotes.apply_youtube_shortcodes(out)))
}

/// YouTube shortens long links in chat ("https://7tv.app/emotes/01GB..."); the real address is in
/// the run's link (often wrapped as youtube.com/redirect?q=…). Returns the full address, only for
/// runs whose visible text is such a shortened link.
fn full_link(run: &Value, text: &str) -> Option<String> {
    let raw = truthy_text(at(run, &["navigationEndpoint", "urlEndpoint", "url"]))?;
    let trimmed = text.trim_end();
    if !(trimmed.ends_with("...") || trimmed.ends_with('…')) || !is_http_url(text) {
        return None;
    }
    let absolute = resolve(&raw);
    let u = split_url(&absolute)?;
    let is_youtube = u.host == "youtube.com" || u.host.ends_with(".youtube.com");
    let real = if is_youtube && u.path == "/redirect" { query_param(u.query, "q")? } else { absolute.clone() };
    is_http_url(&real).then_some(real)
}

/// A link of a chat run made absolute against youtube.com, like a browser resolves it.
fn resolve(raw: &str) -> String {
    if let Some(rest) = raw.strip_prefix("//") {
        return format!("https://{rest}");
    }
    if raw.starts_with('/') {
        return format!("{YT}{raw}");
    }
    // `scheme:` (letters, digits, `+`, `-`, `.`, starting with a letter) makes a link absolute.
    let scheme = raw.split_once(':').map(|(s, _)| s).filter(|s| {
        s.starts_with(|c: char| c.is_ascii_alphabetic())
            && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
    });
    if scheme.is_some() { raw.to_string() } else { format!("{YT}/{raw}") }
}

/// Continuation data of any of the kinds YouTube uses.
pub(crate) fn cont_of(c: Option<&Value>) -> Option<&Value> {
    let c = c?;
    ["invalidationContinuationData", "timedContinuationData", "reloadContinuationData"]
        .into_iter()
        .find_map(|k| c.get(k).filter(|v| truthy(Some(v))))
}

/// The plain text of a `{simpleText}` or `{runs: […]}` value (emoji written as their shortcut).
pub(crate) fn runs_text(x: Option<&Value>) -> String {
    let Some(x) = x.filter(|x| truthy(Some(x))) else { return String::new() };
    if let Some(simple) = x.get("simpleText").filter(|v| !v.is_null()) {
        return text_of(Some(simple)).unwrap_or_default();
    }
    let runs = x.get("runs").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    runs.iter()
        .map(|r| {
            let pick = |v: Option<&Value>| v.filter(|v| !v.is_null()).and_then(|v| text_of(Some(v)));
            pick(r.get("text"))
                .or_else(|| pick(at(r, &["emoji", "shortcuts", "0"])))
                .or_else(|| pick(at(r, &["emoji", "emojiId"])))
                .unwrap_or_default()
        })
        .collect()
}

/// The URL of the widest image in a list of `{url, width}`, made absolute.
fn best_thumb(list: Option<&Value>) -> Option<String> {
    let list = list?.as_array()?;
    let width = |v: &Value| v.get("width").and_then(Value::as_f64).filter(|w| !w.is_nan()).unwrap_or(0.0);
    // The first of the widest, like a stable sort by width.
    let best = list.iter().fold(None::<&Value>, |best, v| match best {
        Some(b) if width(v) <= width(b) => Some(b),
        _ => Some(v),
    })?;
    let url = truthy_text(best.get("url"))?;
    Some(match url.strip_prefix("//") {
        Some(rest) => format!("https://{rest}"),
        None => url,
    })
}

/// An ARGB colour number → `#rrggbb`.
fn argb(n: Option<&Value>) -> Option<String> {
    let n = n?.as_f64()?;
    let bits = if n.is_finite() { n.trunc() as i64 as u64 } else { 0 };
    Some(format!("#{:06x}", bits & 0xff_ffff))
}

fn yt_badges(list: Option<&Value>) -> Vec<Badge> {
    let list = list.and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    let mut out = Vec::new();
    for b in list {
        let Some(r) = b.get("liveChatAuthorBadgeRenderer") else { continue };
        if let Some(custom) = r.get("customThumbnail").filter(|c| truthy(Some(c))) {
            let title = truthy_text(r.get("tooltip")).unwrap_or_else(|| t!("YouTube.Badge.Member"));
            out.push(Badge { kind: "member".into(), title, url: best_thumb(custom.get("thumbnails")) });
            continue;
        }
        let badge = match at(r, &["icon", "iconType"]).and_then(Value::as_str) {
            Some("OWNER") => Badge::new("broadcaster", t!("YouTube.Badge.Owner")),
            Some("MODERATOR") => Badge::new("moderator", t!("YouTube.Badge.Moderator")),
            Some("VERIFIED") => Badge::new("verified", t!("YouTube.Badge.Verified")),
            _ => continue,
        };
        out.push(badge);
    }
    out
}

/// Trims like JavaScript's `String.prototype.trim` (which also removes the byte-order mark).
fn js_trim(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}')
}

/// Upper-cases the first character.
fn capitalize(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn small_helpers() {
        assert_eq!(argb(Some(&json!(4280191205u64))), Some("#1e88e5".into()));
        assert_eq!(argb(Some(&json!(-1))), Some("#ffffff".into()));
        assert_eq!(argb(Some(&json!("4280191205"))), None);
        assert_eq!(
            runs_text(Some(
                &json!({ "runs": [{ "text": "a" }, { "emoji": { "emojiId": "😀" } }, { "emoji": { "shortcuts": [":x:"] } }] })
            )),
            "a😀:x:"
        );
        assert_eq!(runs_text(Some(&json!({ "simpleText": "s", "runs": [{ "text": "a" }] }))), "s");
        assert_eq!(runs_text(None), "");
        let thumbs =
            json!([{ "url": "//a", "width": 10 }, { "url": "//b", "width": 20 }, { "url": "//c", "width": 20 }]);
        assert_eq!(best_thumb(Some(&thumbs)).as_deref(), Some("https://b"));
        assert_eq!(best_thumb(Some(&json!([]))), None);
        assert_eq!(capitalize("отправлен"), "Отправлен");
        assert_eq!(item_ts(&json!({ "x": { "timestampUsec": "1790818614421637" } })), 1_790_818_614_422);
        assert_eq!(item_ts(&json!({ "x": {} })), 0);
    }

    #[test]
    fn shortened_links_are_expanded() {
        let run =
            |text: &str, url: &str| json!({ "text": text, "navigationEndpoint": { "urlEndpoint": { "url": url } } });
        let via_redirect = run(
            "https://7tv.app/emotes/01GB...",
            "https://www.youtube.com/redirect?event=x&q=https%3A%2F%2F7tv.app%2Femotes%2F01GBFULL",
        );
        assert_eq!(
            full_link(&via_redirect, "https://7tv.app/emotes/01GB...").as_deref(),
            Some("https://7tv.app/emotes/01GBFULL")
        );
        let direct = run("https://example.com/very/long…", "https://example.com/very/long/path");
        assert_eq!(
            full_link(&direct, "https://example.com/very/long…").as_deref(),
            Some("https://example.com/very/long/path")
        );
        assert_eq!(full_link(&direct, "example.com/very/long…"), None, "visible text is not a link");
        assert_eq!(full_link(&direct, "https://example.com/full"), None, "not shortened");
        let relative = run("https://x...", "/redirect?q=javascript%3Aalert(1)");
        assert_eq!(full_link(&relative, "https://x..."), None, "only http(s)");
        let no_slash = run("https://7tv.app/e...", "redirect?q=https%3A%2F%2F7tv.app%2Femotes%2FFULL");
        assert_eq!(
            full_link(&no_slash, "https://7tv.app/e...").as_deref(),
            Some("https://7tv.app/emotes/FULL"),
            "a relative link resolves against youtube.com"
        );
        let script = run("https://x...", "javascript:alert(1)");
        assert_eq!(full_link(&script, "https://x..."), None);
    }

    #[test]
    fn the_known_renderer_is_used_even_when_an_item_has_more_keys() {
        let item = json!({
            "liveChatTextMessageRenderer": { "id": "A1", "timestampUsec": "5000", "authorName": { "simpleText": "@a" },
                "message": { "runs": [{ "text": "hi" }] } },
            "clickTrackingParams": "CAEQ",
        });
        let m = to_message(&item, "chan", &streamchat_core::services::NoEmotes).unwrap();
        assert_eq!((m.id.as_str(), m.plain_text().as_str()), ("yt:A1", "hi"));
        assert_eq!(item_ts(&item), 5);
        let unknown = json!({ "liveChatPlaceholderItemRenderer": { "id": "P1" }, "aaa": { "id": "X" } });
        assert!(to_message(&unknown, "chan", &streamchat_core::services::NoEmotes).is_none());
    }
}
