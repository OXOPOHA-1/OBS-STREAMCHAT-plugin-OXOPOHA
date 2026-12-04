//! What the streamer typed into a YouTube field: a channel (`@handle`, a link, `UC…`) or one video.

use crate::web::{encode_component, is_channel_id, is_http_url, is_video_id, percent_decode, query_param, split_url};

const YT: &str = "https://www.youtube.com";

/// Single-word youtube.com paths that are site pages, not old-style channel addresses
/// (`youtube.com/lofigirl` is a channel, `youtube.com/feed` is not).
const NOT_CHANNEL: &[&str] = &[
    "watch",
    "live",
    "shorts",
    "embed",
    "feed",
    "results",
    "playlist",
    "channel",
    "c",
    "user",
    "video",
    "redirect",
    "hashtag",
    "post",
    "account",
    "premium",
    "signin",
    "logout",
    "upload",
    "about",
    "attribution_link",
    "source",
    "clip",
    "podcasts",
    "trending",
    "playables",
    "kids",
    "music",
    "gaming",
    "new",
    "reporthistory",
    "howyoutubeworks",
    "t",
    "s",
    "v",
    "e",
    "browse",
    "library",
    "search",
    "explore",
    "settings",
    "help",
    "creators",
    "movies",
    "sports",
];
const CHANNEL_TABS: &[&str] = &["streams", "live", "featured", "videos", "shorts", "playlists", "community", "about"];

/// A parsed YouTube field.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// One broadcast, by video id.
    Video(String),
    /// A channel whose broadcasts are found automatically.
    Channel(ChannelEntry),
}

impl Target {
    /// The connector key: `youtube:v:<id>` or `youtube:ch:<…>`.
    pub fn key(&self) -> String {
        match self {
            Target::Video(id) => format!("youtube:v:{id}"),
            Target::Channel(entry) => entry.key(),
        }
    }
}

/// How a channel was entered. Exactly one of `channel_id`, `url` and `video_id` is set.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChannelEntry {
    /// `UC…`, entered directly.
    pub channel_id: Option<String>,
    /// A youtube.com address to resolve (`https://www.youtube.com/@handle`, `/c/…`, `/user/…`).
    pub url: Option<String>,
    /// A broadcast link entered where a channel was expected: the channel of that broadcast.
    pub video_id: Option<String>,
    /// What to call the channel until YouTube tells its title.
    pub label: String,
}

impl ChannelEntry {
    /// `youtube:ch:<channel id | url | v:<video id>>`.
    pub fn key(&self) -> String {
        let id = match (&self.channel_id, &self.url, &self.video_id) {
            (Some(c), _, _) => c.clone(),
            (None, Some(u), _) => u.clone(),
            (None, None, v) => format!("v:{}", v.as_deref().unwrap_or("")),
        };
        format!("youtube:ch:{id}")
    }

    fn id(channel_id: &str) -> Target {
        Target::Channel(ChannelEntry {
            channel_id: Some(channel_id.into()),
            label: channel_id.into(),
            ..Default::default()
        })
    }

    fn url(url: String, label: impl Into<String>) -> Target {
        Target::Channel(ChannelEntry { url: Some(url), label: label.into(), ..Default::default() })
    }
}

/// Reads a YouTube field.
///
/// With `prefer_video` (the "separate broadcasts" list) a broadcast link or a bare video id is a
/// [`Target::Video`]. Without it (the channels field) a broadcast link stands for the channel of
/// that broadcast: the current stream connects and the next ones are found by themselves.
pub fn parse_input(input: &str, prefer_video: bool) -> Option<Target> {
    let s = input.trim();
    if s.is_empty() {
        return None;
    }
    let video = |id: &str| {
        if prefer_video {
            Target::Video(id.to_string())
        } else {
            Target::Channel(ChannelEntry {
                video_id: Some(id.to_string()),
                label: format!("youtu.be/{id}"),
                ..Default::default()
            })
        }
    };
    if prefer_video && is_video_id(s) {
        return Some(Target::Video(s.to_string()));
    }
    if is_channel_id(s) {
        return Some(ChannelEntry::id(s));
    }
    if s.starts_with('@') {
        return Some(ChannelEntry::url(format!("{YT}/{}", encode_handle(s)), s));
    }
    let lower = s.to_lowercase();
    let with_scheme;
    let s = if !is_http_url(s) && (lower.contains("youtube.com/") || lower.contains("youtu.be/")) {
        with_scheme = format!("https://{s}");
        with_scheme.as_str()
    } else {
        s
    };
    if is_http_url(s) {
        return parse_url(s, video);
    }
    // A bare handle without "@".
    let n = s.chars().count();
    if (3..=30).contains(&n) && s.chars().all(|c| is_word_char(c) || c == '.' || c == '-') {
        let handle = format!("@{s}");
        return Some(ChannelEntry::url(format!("{YT}/{}", encode_handle(&handle)), handle));
    }
    None
}

fn parse_url(s: &str, video: impl Fn(&str) -> Target) -> Option<Target> {
    let u = split_url(s)?;
    let path = encode_path(u.path);
    if u.host.ends_with("youtu.be") {
        let id: String = path.chars().skip(1).take(11).collect();
        return is_video_id(&id).then(|| video(&id));
    }
    if !u.host.ends_with("youtube.com") {
        return None;
    }
    if let Some(v) = query_param(u.query, "v").filter(|v| is_video_id(v)) {
        return Some(video(&v));
    }
    let p: Vec<&str> = path.split('/').filter(|x| !x.is_empty()).collect();
    let first = p.first().copied().unwrap_or("");
    let second = p.get(1).copied().unwrap_or("");
    let studio = u.host.starts_with("studio.");
    if ["live", "shorts", "embed"].contains(&first) && is_video_id(second) {
        return Some(video(second));
    }
    // A YouTube Studio link: studio.youtube.com/video/<id>/livestreaming
    if studio && first == "video" && is_video_id(second) {
        return Some(video(second));
    }
    if first == "channel" && is_channel_id(second) {
        return Some(ChannelEntry::id(second));
    }
    if first.starts_with('@') {
        let handle = percent_decode(first, false)?;
        return Some(ChannelEntry::url(format!("{YT}/{}", encode_handle(&handle)), handle));
    }
    if (first == "c" || first == "user") && !second.is_empty() {
        return Some(ChannelEntry::url(format!("{YT}/{first}/{second}"), second));
    }
    // An old channel address without /c/: youtube.com/lofigirl (YouTube says whether it exists).
    let is_tab = p.len() == 1 || CHANNEL_TABS.contains(&second);
    if !first.is_empty() && !studio && !NOT_CHANNEL.contains(&first.to_lowercase().as_str()) && is_tab {
        let name = percent_decode(first, false)?;
        let n = name.chars().count();
        if (2..=100).contains(&n) && name.chars().all(|c| is_word_char(c) || c == '.' || c == '-') {
            return Some(ChannelEntry::url(format!("{YT}/{}", encode_component(&name)), name));
        }
    }
    None
}

/// A letter, a digit or `_` in any script.
fn is_word_char(c: char) -> bool {
    c.is_alphabetic() || c.is_numeric() || c == '_'
}

/// `@` plus the percent-encoded handle (one leading `@` of the input is dropped).
fn encode_handle(h: &str) -> String {
    format!("@{}", encode_component(h.strip_prefix('@').unwrap_or(h)))
}

/// Percent-encodes what a browser encodes in a URL path (spaces, quotes, angle brackets, non-ASCII),
/// so a pasted address reads the same as the one a browser would produce.
fn encode_path(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for c in path.chars() {
        if c.is_ascii() && !c.is_ascii_control() && !" \"#<>?`{}".contains(c) {
            out.push(c);
        } else {
            let mut buf = [0u8; 4];
            for b in c.encode_utf8(&mut buf).bytes() {
                out.push_str(&format!("%{b:02X}"));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ch(url: &str, label: &str) -> Option<Target> {
        Some(ChannelEntry::url(url.into(), label))
    }

    fn of_video(id: &str) -> Option<Target> {
        Some(Target::Channel(ChannelEntry {
            video_id: Some(id.into()),
            label: format!("youtu.be/{id}"),
            ..Default::default()
        }))
    }

    #[test]
    fn handles_and_channel_ids() {
        assert_eq!(parse_input("  @Shiori ", false), ch("https://www.youtube.com/@Shiori", "@Shiori"));
        assert_eq!(parse_input("@Макс", false), ch("https://www.youtube.com/@%D0%9C%D0%B0%D0%BA%D1%81", "@Макс"));
        assert_eq!(parse_input("shiori_ch", false), ch("https://www.youtube.com/@shiori_ch", "@shiori_ch"));
        assert_eq!(
            parse_input("Мой.канал", false),
            ch("https://www.youtube.com/@%D0%9C%D0%BE%D0%B9.%D0%BA%D0%B0%D0%BD%D0%B0%D0%BB", "@Мой.канал")
        );
        let id = "UCgnfPPb9JI3e9A4cXHnWbyg";
        assert_eq!(parse_input(id, false), Some(ChannelEntry::id(id)));
        assert_eq!(parse_input(&format!("youtube.com/channel/{id}/streams"), false), Some(ChannelEntry::id(id)));
        assert_eq!(parse_input("", false), None);
        assert_eq!(parse_input("ab", false), None, "too short for a handle");
        assert_eq!(parse_input("two words", false), None);
    }

    #[test]
    fn links() {
        assert_eq!(
            parse_input("https://www.youtube.com/@Shiori/streams", false),
            ch("https://www.youtube.com/@Shiori", "@Shiori")
        );
        assert_eq!(
            parse_input("https://youtube.com/@%D0%9C%D0%B0%D0%BA%D1%81", false),
            ch("https://www.youtube.com/@%D0%9C%D0%B0%D0%BA%D1%81", "@Макс")
        );
        assert_eq!(parse_input("youtube.com/c/LofiGirl", false), ch("https://www.youtube.com/c/LofiGirl", "LofiGirl"));
        assert_eq!(
            parse_input("https://m.youtube.com/user/someone/videos", false),
            ch("https://www.youtube.com/user/someone", "someone")
        );
        assert_eq!(
            parse_input("https://www.youtube.com/lofigirl", false),
            ch("https://www.youtube.com/lofigirl", "lofigirl")
        );
        assert_eq!(
            parse_input("https://www.youtube.com/lofigirl/live", false),
            ch("https://www.youtube.com/lofigirl", "lofigirl")
        );
        assert_eq!(parse_input("https://www.youtube.com/feed/subscriptions", false), None);
        assert_eq!(parse_input("https://www.youtube.com/results", false), None);
        assert_eq!(parse_input("https://www.youtube.com/lofigirl/random", false), None);
        assert_eq!(parse_input("https://studio.youtube.com/channel/x", false), None);
        assert_eq!(parse_input("https://example.com/@Shiori", false), None);
        assert_eq!(parse_input("https://", false), None);
        assert_eq!(parse_input("https://www.youtube.com/@%E0%A4", false), None, "broken escape");
    }

    #[test]
    fn broadcast_links() {
        let id = "dQw4w9WgXcQ";
        for link in [
            format!("https://www.youtube.com/watch?v={id}&t=1"),
            format!("youtube.com/watch?feature=x&v={id}"),
            format!("https://youtu.be/{id}?si=abc"),
            format!("https://www.youtube.com/live/{id}?feature=share"),
            format!("https://youtube.com/shorts/{id}"),
            format!("https://www.youtube.com/embed/{id}"),
            format!("https://studio.youtube.com/video/{id}/livestreaming"),
        ] {
            assert_eq!(parse_input(&link, true), Some(Target::Video(id.into())), "{link}");
            assert_eq!(parse_input(&link, false), of_video(id), "{link}");
        }
        assert_eq!(parse_input(id, true), Some(Target::Video(id.into())));
        assert_eq!(parse_input(id, false), ch(&format!("https://www.youtube.com/@{id}"), &format!("@{id}")));
        assert_eq!(parse_input("https://youtu.be/short", true), None);
        assert_eq!(parse_input("https://www.youtube.com/watch?v=bad", true), None);
    }

    #[test]
    fn keys() {
        assert_eq!(parse_input("@a_b", false).unwrap().key(), "youtube:ch:https://www.youtube.com/@a_b");
        assert_eq!(
            parse_input("UCgnfPPb9JI3e9A4cXHnWbyg", false).unwrap().key(),
            "youtube:ch:UCgnfPPb9JI3e9A4cXHnWbyg"
        );
        assert_eq!(parse_input("youtu.be/dQw4w9WgXcQ", false).unwrap().key(), "youtube:ch:v:dQw4w9WgXcQ");
        assert_eq!(parse_input("youtu.be/dQw4w9WgXcQ", true).unwrap().key(), "youtube:v:dQw4w9WgXcQ");
    }
}
