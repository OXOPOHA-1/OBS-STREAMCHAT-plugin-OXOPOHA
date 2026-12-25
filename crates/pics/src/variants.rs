//! Lighter stand-ins for a 7TV emote that will not download.
//!
//! 7TV cannot serve files in pieces, and throttled networks cut long downloads. The same emote
//! exists at 1x scale and as a still frame (a few kilobytes). A still or smaller emote is better
//! than its name as text; such "degraded" stand-ins are replaced by the real file in the
//! background. 7TV has everything as AVIF too, but that can only be shown by a browser.

/// One URL to try for an image.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Variant {
    pub url: String,
    /// Smaller or motionless: shown for now, replaced later.
    pub degraded: bool,
    /// A single still frame (the lightest variant).
    pub still: bool,
}

impl Variant {
    fn new(url: String, degraded: bool, still: bool) -> Variant {
        Variant { url, degraded, still }
    }
}

/// The URLs to try for `url`, the original first.
pub(crate) fn variants(url: &str) -> Vec<Variant> {
    let original = Variant::new(url.to_string(), false, false);
    let Some((base, scale, ext)) = parse_7tv(url) else { return vec![original] };
    let mut list = vec![original];
    if ext != "webp" {
        list.push(Variant::new(format!("{base}{scale}x.webp"), false, false));
    }
    if scale != '1' {
        list.push(Variant::new(format!("{base}1x.webp"), true, false));
    }
    list.push(Variant::new(format!("{base}{scale}x_static.webp"), true, true));
    if scale != '1' {
        list.push(Variant::new(format!("{base}1x_static.webp"), true, true));
    }
    list
}

/// Splits `https://cdn.7tv.app/emote/<id>/<scale>x.<webp|gif|avif>` into
/// (`https://cdn.7tv.app/emote/<id>/`, scale digit, extension).
fn parse_7tv(url: &str) -> Option<(&str, char, &str)> {
    const PREFIX: &str = "https://cdn.7tv.app/emote/";
    let rest = url.strip_prefix(PREFIX)?;
    let (id, file) = rest.split_once('/')?;
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric()) {
        return None;
    }
    let mut chars = file.chars();
    let scale = chars.next().filter(char::is_ascii_digit)?;
    let ext = chars.as_str().strip_prefix("x.")?;
    if !matches!(ext, "webp" | "gif" | "avif") {
        return None;
    }
    let base = url.get(..PREFIX.len() + id.len() + 1)?;
    Some((base, scale, ext))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn urls(list: &[Variant]) -> Vec<(&str, bool, bool)> {
        list.iter().map(|v| (v.url.as_str(), v.degraded, v.still)).collect()
    }

    #[test]
    fn the_7tv_ladder() {
        let b = "https://cdn.7tv.app/emote/01ABC/";
        let list = variants(&format!("{b}4x.webp"));
        assert_eq!(
            urls(&list),
            vec![
                ("https://cdn.7tv.app/emote/01ABC/4x.webp", false, false),
                ("https://cdn.7tv.app/emote/01ABC/1x.webp", true, false),
                ("https://cdn.7tv.app/emote/01ABC/4x_static.webp", true, true),
                ("https://cdn.7tv.app/emote/01ABC/1x_static.webp", true, true),
            ]
        );
        let list = variants(&format!("{b}1x.avif"));
        assert_eq!(
            urls(&list),
            vec![
                ("https://cdn.7tv.app/emote/01ABC/1x.avif", false, false),
                ("https://cdn.7tv.app/emote/01ABC/1x.webp", false, false),
                ("https://cdn.7tv.app/emote/01ABC/1x_static.webp", true, true),
            ]
        );
    }

    #[test]
    fn other_urls_have_no_stand_ins() {
        for u in [
            "https://cdn.7tv.app/emote/01ABC/4x.png",
            "https://cdn.7tv.app/emote/01ABC/4x_static.avif",
            "https://cdn.7tv.app/emote/01-BC/2x.webp",
            "https://cdn.7tv.app/emote//2x.webp",
            "https://cdn.betterttv.net/emote/01ABC/2x.webp",
            "https://cdn.7tv.app/emote/01ABC/2x.webp?x=1",
        ] {
            assert_eq!(variants(u).len(), 1, "{u}");
        }
    }
}
