//! What the streamer typed in the channel list, turned into a Kick channel.

/// A Kick channel to watch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KickTarget {
    /// The channel name as it appears in `kick.com/<slug>`, lower-case.
    pub slug: String,
    /// A chat room number entered by hand (`slug:668`). It skips the channel lookup, which is the
    /// way around Kick refusing the lookup request.
    pub chatroom_id: Option<u64>,
}

/// Site sections that look like `kick.com/<word>` but are not channels.
const NOT_CHANNEL: &[&str] = &[
    "dashboard",
    "categories",
    "category",
    "browse",
    "search",
    "following",
    "video",
    "videos",
    "clips",
    "clip",
    "settings",
    "subscriptions",
    "transactions",
    "popout",
    "messages",
    "notifications",
    "login",
    "signup",
    "help",
    "terms-of-service",
    "privacy-policy",
    "community-guidelines",
    "dmca-policy",
];

fn is_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '-'
}

/// The leading run of `[A-Za-z0-9_-]` characters.
fn word_prefix(s: &str) -> &str {
    let end = s.find(|c: char| !is_word(c)).unwrap_or(s.len());
    &s[..end]
}

/// Finds the channel name in a `kick.com/<name>` or `kick.com/popout/<name>/chat` address.
fn slug_from_url(s: &str) -> Option<&str> {
    let lower = s.to_ascii_lowercase();
    let mut from = 0;
    while let Some(i) = lower.get(from..).and_then(|rest| rest.find("kick.com/")) {
        let start = from + i + "kick.com/".len();
        let rest = s.get(start..).unwrap_or("");
        if lower.get(start..).is_some_and(|r| r.starts_with("popout/")) {
            let name = word_prefix(rest.get("popout/".len()..).unwrap_or(""));
            if !name.is_empty() {
                return Some(name);
            }
        }
        let name = word_prefix(rest);
        if !name.is_empty() {
            return Some(name);
        }
        from = start;
    }
    None
}

/// Reads a Kick channel from what the streamer typed: `xqc`, `@xqc`, `kick.com/xqc`,
/// `https://kick.com/popout/xqc/chat` or `xqc:668` (name and chat room number).
/// Returns `None` for anything that is not a channel.
pub fn normalize_channel(input: &str) -> Option<KickTarget> {
    let mut s = input.trim();
    if let Some(name) = slug_from_url(s) {
        if NOT_CHANNEL.contains(&name.to_ascii_lowercase().as_str()) {
            return None;
        }
        s = name;
    }
    let s = s.strip_prefix('@').unwrap_or(s);
    let name = word_prefix(s);
    if !(2..=40).contains(&name.len()) {
        return None;
    }
    let rest = &s[name.len()..];
    let chatroom_id = if rest.is_empty() {
        None
    } else {
        let rest = rest.trim_start().strip_prefix([':', '='])?.trim_start();
        if rest.is_empty() || !rest.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        // "slug:0" names no room; an absurdly long number cannot be one either.
        rest.parse::<u64>().ok().filter(|&n| n > 0)
    };
    Some(KickTarget { slug: name.to_ascii_lowercase(), chatroom_id })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(slug: &str, id: Option<u64>) -> Option<KickTarget> {
        Some(KickTarget { slug: slug.into(), chatroom_id: id })
    }

    #[test]
    fn names_urls_and_room_numbers() {
        assert_eq!(normalize_channel("xqc"), t("xqc", None));
        assert_eq!(normalize_channel("  @Some_Streamer "), t("some_streamer", None));
        assert_eq!(normalize_channel("some-streamer"), t("some-streamer", None));
        assert_eq!(normalize_channel("kick.com/xqc"), t("xqc", None));
        assert_eq!(normalize_channel("https://KICK.com/Some_streamer?ref=1"), t("some_streamer", None));
        assert_eq!(normalize_channel("https://kick.com/popout/xqc/chat"), t("xqc", None));
        assert_eq!(normalize_channel("xqc:668"), t("xqc", Some(668)));
        assert_eq!(normalize_channel("xqc = 668"), t("xqc", Some(668)));
        assert_eq!(normalize_channel("xqc:0"), t("xqc", None));
        // The URL wins over anything after it; the number belongs to the typed form only.
        assert_eq!(normalize_channel("kick.com/xqc:668"), t("xqc", None));
    }

    #[test]
    fn not_channels() {
        assert_eq!(normalize_channel("kick.com/categories"), None);
        assert_eq!(normalize_channel("https://kick.com/popout"), None);
        assert_eq!(normalize_channel("kick.com/popout/"), None);
        assert_eq!(normalize_channel("kick.com/Dashboard/x"), None);
        assert_eq!(normalize_channel("x"), None);
        assert_eq!(normalize_channel(""), None);
        assert_eq!(normalize_channel("two words"), None);
        assert_eq!(normalize_channel("xqc:abc"), None);
        assert_eq!(normalize_channel("xqc:"), None);
        assert_eq!(normalize_channel(&"a".repeat(41)), None);
        assert_eq!(normalize_channel("канал"), None);
    }
}
