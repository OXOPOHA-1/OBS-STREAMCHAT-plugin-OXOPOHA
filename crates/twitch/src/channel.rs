//! Turning what a person typed into a Twitch channel login.
//!
//! People paste a bare name, `#name`, `@name`, the channel address, or the address of a pop-out
//! chat, a moderator view, an embedded chat or the creator dashboard. All of them mean the same
//! channel. Addresses of site sections (`twitch.tv/videos`) and of clips are not channels.

/// Words that follow `twitch.tv/` but are site sections, not channels.
const NOT_CHANNEL: &[&str] = &[
    "videos",
    "directory",
    "settings",
    "search",
    "downloads",
    "p",
    "subscriptions",
    "wallet",
    "inventory",
    "drops",
    "friends",
    "messages",
    "payments",
    "prime",
    "turbo",
    "jobs",
    "store",
    "bits",
    "popout",
    "moderator",
    "embed",
    "u",
    "dashboard",
    "following",
    "clip",
    "clips",
    "collections",
    "team",
    "login",
    "signup",
];

/// First path segments that wrap the real channel name: `twitch.tv/popout/<name>/chat`.
const WRAPPERS: &[&str] = &["popout", "moderator", "embed", "u"];

const HOST: &str = "twitch.tv";

/// The lower-case login for a channel written in any of the usual ways, or `None` when the text
/// does not name a channel.
pub fn normalize_channel(input: &str) -> Option<String> {
    let input = input.trim_matches(is_space);
    let mut name = input.to_string();
    if let Some(url) = find_address(input) {
        if url.subdomain.to_ascii_lowercase().starts_with("clips.") {
            return None;
        }
        let mut segments = url.path.split('/').filter(|s| !s.is_empty());
        let mut first = segments.next();
        if first.is_some_and(|s| WRAPPERS.contains(&s.to_ascii_lowercase().as_str())) {
            first = segments.next();
        }
        name = match first {
            Some(segment) => segment.to_string(),
            None => channel_query(input).unwrap_or_default(),
        };
        if NOT_CHANNEL.contains(&name.to_ascii_lowercase().as_str()) {
            return None;
        }
    }
    let name = name.strip_prefix(['#', '@']).unwrap_or(&name).to_lowercase();
    let valid = (2..=25).contains(&name.len()) && name.bytes().all(is_word);
    valid.then_some(name)
}

/// Whitespace as the original pattern understood it (Unicode spaces and the byte-order mark).
fn is_space(c: char) -> bool {
    c.is_whitespace() || c == '\u{feff}'
}

fn is_word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

struct Address<'a> {
    /// The run of name characters glued to the front of `twitch.tv` (`clips.`, `www.`).
    subdomain: &'a str,
    /// Everything after the slashes up to `?`, `#` or whitespace.
    path: &'a str,
}

/// Finds the first `twitch.tv/…` in the text, wherever it sits (a full URL, or none of the
/// scheme at all).
fn find_address(text: &str) -> Option<Address<'_>> {
    let lower = text.to_ascii_lowercase();
    lower.match_indices(HOST).find_map(|(at, _)| {
        let after = &text[at + HOST.len()..];
        let path = after.trim_start_matches('/');
        if path.len() == after.len() {
            return None;
        }
        let end = path.find(|c: char| matches!(c, '?' | '#') || is_space(c)).unwrap_or(path.len());
        let start =
            text.as_bytes()[..at].iter().rposition(|&b| !(is_word(b) || b == b'.' || b == b'-')).map_or(0, |i| i + 1);
        Some(Address { subdomain: &text[start..at], path: &path[..end] })
    })
}

/// The value of a `channel=` query parameter, as in `player.twitch.tv/?channel=name`.
fn channel_query(text: &str) -> Option<String> {
    let lower = text.to_ascii_lowercase();
    lower.match_indices("channel=").find_map(|(at, _)| {
        let preceded = text.as_bytes()[..at].last().is_some_and(|b| matches!(b, b'?' | b'&'));
        let value: String = text[at + "channel=".len()..].bytes().take_while(|&b| is_word(b)).map(char::from).collect();
        (preceded && !value.is_empty()).then_some(value)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_urls_and_sections() {
        let cases: &[(&str, Option<&str>)] = &[
            ("shroud", Some("shroud")),
            ("  Shroud  ", Some("shroud")),
            ("#Shroud", Some("shroud")),
            ("@Shroud", Some("shroud")),
            ("x", None),
            ("", None),
            ("two words", None),
            ("имя_канала", None),
            ("a_name_that_is_far_too_long_x", None),
            ("abcdefghijklmnopqrstuvwxy", Some("abcdefghijklmnopqrstuvwxy")),
            ("twitch.tv/shroud", Some("shroud")),
            ("https://www.twitch.tv/Shroud", Some("shroud")),
            ("https://www.twitch.tv/shroud/", Some("shroud")),
            ("HTTPS://WWW.TWITCH.TV/SHROUD?sr=a#top", Some("shroud")),
            ("https://m.twitch.tv/shroud/videos", Some("shroud")),
            ("https://www.twitch.tv/popout/shroud/chat?popout=", Some("shroud")),
            ("https://www.twitch.tv/moderator/shroud", Some("shroud")),
            ("https://www.twitch.tv/embed/shroud/chat", Some("shroud")),
            ("https://dashboard.twitch.tv/u/shroud/stream-manager", Some("shroud")),
            ("https://player.twitch.tv/?channel=Shroud&parent=x", Some("shroud")),
            ("https://www.twitch.tv/embed?channel=shroud", Some("shroud")),
            ("https://www.twitch.tv/", None),
            ("https://www.twitch.tv", None),
            ("https://www.twitch.tv/videos", None),
            ("https://www.twitch.tv/directory/game/Chess", None),
            ("https://www.twitch.tv/popout", None),
            ("https://clips.twitch.tv/SomeClipSlug", None),
            ("https://www.twitch.tv/shroud/clip/Slug", Some("shroud")),
            ("twitch.tv/#shroud", None),
        ];
        for (input, want) in cases {
            assert_eq!(normalize_channel(input).as_deref(), *want, "{input:?}");
        }
    }
}
