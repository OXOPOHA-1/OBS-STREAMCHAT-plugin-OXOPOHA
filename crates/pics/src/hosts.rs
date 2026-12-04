//! Which image URLs the cache may fetch: HTTPS on the emote, badge and emoji servers only.
//!
//! The local `/pic` endpoint downloads whatever URL a page asks for, so without this list it would
//! be an open proxy. The same check is applied to every redirect target.

use url::Url;

/// A host name pattern: `prefix`, then an optional or required single digit, then `rest`.
struct HostPattern {
    prefix: &'static str,
    digit: Digit,
    rest: &'static str,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Digit {
    None,
    Optional,
    Required,
}

const fn exact(name: &'static str) -> HostPattern {
    HostPattern { prefix: name, digit: Digit::None, rest: "" }
}

const fn numbered(prefix: &'static str, digit: Digit, rest: &'static str) -> HostPattern {
    HostPattern { prefix, digit, rest }
}

/// YouTube avatars, emoji and thumbnails; Google's emoji font images; 7TV, BTTV and FFZ emotes;
/// Twitch emotes and badges; Kick emotes and badges.
const HOSTS: [HostPattern; 11] = [
    numbered("yt", Digit::Optional, ".ggpht.com"),
    numbered("yt", Digit::Optional, ".googleusercontent.com"),
    numbered("lh", Digit::Required, ".googleusercontent.com"),
    numbered("i", Digit::Optional, ".ytimg.com"),
    exact("fonts.gstatic.com"),
    exact("www.gstatic.com"),
    exact("cdn.7tv.app"),
    exact("cdn.betterttv.net"),
    exact("cdn.frankerfacez.com"),
    exact("static-cdn.jtvnw.net"),
    exact("files.kick.com"),
];

impl HostPattern {
    fn matches(&self, host: &str) -> bool {
        let Some(after) = host.strip_prefix(self.prefix) else { return false };
        let after = match self.digit {
            Digit::None => after,
            Digit::Optional => after.strip_prefix(|c: char| c.is_ascii_digit()).unwrap_or(after),
            Digit::Required => match after.strip_prefix(|c: char| c.is_ascii_digit()) {
                Some(rest) => rest,
                None => return false,
            },
        };
        after == self.rest
    }
}

/// `true` for a host name (without port) the cache may download from. Case does not matter.
pub fn host_allowed(host: &str) -> bool {
    let host = host.to_ascii_lowercase();
    HOSTS.iter().any(|p| p.matches(&host))
}

/// `true` when `url` is an `https:` URL on an allowed host.
pub fn allowed(url: &str) -> bool {
    normalize(url).is_some()
}

/// The canonical form of an allowed URL (what a browser would call its `href`), or `None` when
/// the URL is malformed, not `https:` or on a host outside the list.
pub fn normalize(url: &str) -> Option<String> {
    let parsed = Url::parse(url).ok()?;
    let ok = parsed.scheme() == "https" && parsed.host_str().is_some_and(host_allowed);
    ok.then(|| parsed.into())
}

/// The host name of a URL, or `""`.
pub(crate) fn host_of(url: &str) -> String {
    Url::parse(url).ok().and_then(|u| u.host_str().map(str::to_string)).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_allow_list() {
        let good = [
            "https://yt3.ggpht.com/abc=s64",
            "https://yt.ggpht.com/x",
            "https://yt4.googleusercontent.com/x",
            "https://lh3.googleusercontent.com/x",
            "https://i.ytimg.com/vi/x/default.jpg",
            "https://i9.ytimg.com/x",
            "https://fonts.gstatic.com/s/e/notoemoji/latest/1f600/512.webp",
            "https://www.gstatic.com/youtube/img/emojis/x.png",
            "https://cdn.7tv.app/emote/01F6ME9FRG0005TFYTWP1H8R42/2x.webp",
            "https://cdn.betterttv.net/emote/5e/2x",
            "https://cdn.frankerfacez.com/emote/1/2",
            "https://static-cdn.jtvnw.net/emoticons/v2/25/default/dark/2.0",
            "https://files.kick.com/emotes/1/fullsize",
            "https://CDN.7TV.APP/emote/A/1x.webp",
            "https://cdn.7tv.app:8443/emote/A/1x.webp",
        ];
        for u in good {
            assert!(allowed(u), "{u}");
        }
        let bad = [
            "http://cdn.7tv.app/emote/A/1x.webp",
            "https://lh.googleusercontent.com/x",
            "https://yt12.ggpht.com/x",
            "https://evil.cdn.7tv.app/x",
            "https://cdn.7tv.app.evil.com/x",
            "https://cdn.7tv.app./x",
            "https://example.com/?u=https://cdn.7tv.app/",
            "https://ytx.ggpht.com/x",
            "https://i١.ytimg.com/x",
            "ftp://cdn.7tv.app/x",
            "cdn.7tv.app/emote/A/1x.webp",
            "",
            "https://",
            "https://127.0.0.1/x",
        ];
        for u in bad {
            assert!(!allowed(u), "{u}");
        }
    }

    #[test]
    fn normalized_like_a_browser() {
        assert_eq!(
            normalize("https://CDN.7tv.app/emote/A/1x.webp").as_deref(),
            Some("https://cdn.7tv.app/emote/A/1x.webp")
        );
        assert_eq!(normalize("https://cdn.7tv.app:443/a b").as_deref(), Some("https://cdn.7tv.app/a%20b"));
        assert_eq!(host_of("https://files.kick.com/x"), "files.kick.com");
        assert_eq!(host_of("nonsense"), "");
    }
}
