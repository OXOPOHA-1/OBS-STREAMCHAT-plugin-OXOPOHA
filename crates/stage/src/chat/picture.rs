//! Where pictures come from.
//!
//! A [`Line`](super::Line) names a picture by the address it has: an `https://` one, or one of the
//! plugin's own, `/img/…` (uploaded by the streamer), `/sample/…` (part of the plugin, for the
//! messages of a preview) and `/avatar?…` (the picture of a person, to be looked up first). Whoever draws inside the plugin asks the picture cache for exactly that
//! address. A page in a browser cannot, and takes it from the plugin's web server: [`served`].

use std::sync::Arc;

use streamchat_core::model::{Message, Platform};

/// The address under which the plugin's web server has a picture. Nothing for an address no
/// picture can come from.
///
/// The server refuses pictures from anywhere but the emote and emoji servers it knows; it decides
/// that itself, by the list in the crate that fetches them.
pub fn served(address: &str) -> Option<String> {
    if is_file(address) || address.starts_with("/avatar?") {
        return Some(address.to_string());
    }
    is_https(address).then(|| format!("/pic?u={}", escaped(address)))
}

/// Escapes everything that means something in an address, as `encodeURIComponent` does.
fn escaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len() * 5 / 4);
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

pub(super) fn is_https(address: &str) -> bool {
    address.get(..8).is_some_and(|start| start.eq_ignore_ascii_case("https://"))
}

/// A file the plugin has itself.
pub(super) fn is_file(address: &str) -> bool {
    address.starts_with("/img/") || address.starts_with("/sample/")
}

/// The address of a badge or of a person's picture, if a picture can come from there.
pub(super) fn clean(address: Option<&str>) -> Option<Arc<str>> {
    address.filter(|a| is_https(a) || a.starts_with("/sample/")).map(Arc::from)
}

/// The writer's picture. YouTube sends it along; people on Twitch and Kick have to be looked up,
/// Twitch by number and Kick by name. Samples and test messages are nobody.
pub(super) fn of_writer(m: &Message) -> Option<Arc<str>> {
    let own = clean(m.user.avatar.as_deref());
    if own.is_some() || m.test {
        return own;
    }
    let id = m.user.id.as_deref().unwrap_or("");
    let name = m.user.name.as_str();
    match m.platform {
        Platform::Twitch if (1..=20).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_digit()) => {
            Some(format!("/avatar?p=twitch&id={id}").into())
        }
        Platform::Kick
            if (1..=40).contains(&name.len())
                && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-') =>
        {
            Some(format!("/avatar?p=kick&n={name}").into())
        }
        _ => None,
    }
}

/// Google's own servers, where YouTube keeps its emoji.
pub(super) fn from_google(address: &str) -> bool {
    if !is_https(address) {
        return false;
    }
    let host = address[8..].split('/').next().unwrap_or("").to_ascii_lowercase();
    if let Some(number) = host.strip_prefix("yt").and_then(|rest| rest.strip_suffix(".ggpht.com")) {
        return number.is_empty() || (number.len() == 1 && number.as_bytes()[0].is_ascii_digit());
    }
    [".googleusercontent.com", ".gstatic.com"].iter().any(|domain| {
        host.strip_suffix(domain)
            .is_some_and(|name| !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric()))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_for_pages() {
        assert_eq!(
            served("https://yt3.ggpht.com/a_b-c=w48-h48&x=ж").unwrap(),
            "/pic?u=https%3A%2F%2Fyt3.ggpht.com%2Fa_b-c%3Dw48-h48%26x%3D%D0%B6"
        );
        assert_eq!(served("/img/0123456789abcdef.png").unwrap(), "/img/0123456789abcdef.png");
        assert_eq!(served("/sample/cat.png").unwrap(), "/sample/cat.png");
        assert_eq!(served("/avatar?p=twitch&id=7").unwrap(), "/avatar?p=twitch&id=7");
        for bad in ["", "http://x/a.png", "javascript:alert(1)", "/config.json", "data:image/png;base64,AA"] {
            assert_eq!(served(bad), None, "{bad}");
        }
    }

    #[test]
    fn google_is_recognised_by_the_whole_name() {
        for yes in [
            "https://yt3.ggpht.com/x",
            "https://yt.ggpht.com/x",
            "https://LH3.googleusercontent.com/x",
            "https://fonts.gstatic.com/s/e/x",
        ] {
            assert!(from_google(yes), "{yes}");
        }
        for no in [
            "https://cdn.7tv.app/x",
            "https://yt33.ggpht.com/x",
            "https://a.b.gstatic.com/x",
            "https://gstatic.com/x",
            "https://evil.example/yt3.ggpht.com/",
            "http://yt3.ggpht.com/x",
        ] {
            assert!(!from_google(no), "{no}");
        }
    }
}
