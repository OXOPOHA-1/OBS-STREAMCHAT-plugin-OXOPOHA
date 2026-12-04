//! Recognising 7TV links and ids typed into the settings.

use url::Url;

fn is_alnum(c: char) -> bool {
    c.is_ascii_alphanumeric()
}

/// The identifier right after `prefix` somewhere in `s`: a run of letters and digits whose length
/// is within `min..=max`. Occurrences whose run is the wrong length are skipped.
fn id_after<'a>(s: &'a str, prefix: &str, min: usize, max: usize) -> Option<&'a str> {
    s.match_indices(prefix).find_map(|(at, _)| {
        let rest = s.get(at + prefix.len()..)?;
        let end = rest.find(|c: char| !is_alnum(c)).unwrap_or(rest.len());
        let run = rest.get(..end)?;
        (min..=max).contains(&run.len()).then_some(run)
    })
}

/// An emote set id from a link (`7tv.app/emote-sets/<id>`, also `old.7tv.app`) or the bare id.
/// Empty when the text is neither.
pub fn set_id_of(s: &str) -> String {
    let v = s.trim();
    if let Some(id) = id_after(v, "emote-sets/", 16, 40) {
        return id.to_string();
    }
    if (16..=40).contains(&v.len()) && v.chars().all(is_alnum) {
        return v.to_string();
    }
    String::new()
}

/// A 7TV user id from a profile link (`7tv.app/users/<id>`). Empty when `s` is not one.
pub fn user_id_of(s: &str) -> String {
    id_after(s.trim(), "7tv.app/users/", 16, 40).unwrap_or("").to_string()
}

fn is_ulid(s: &str) -> bool {
    // Crockford base32 without I, L, O, U.
    s.len() == 26
        && s.chars().all(|c| c.is_ascii_alphanumeric() && !matches!(c.to_ascii_uppercase(), 'I' | 'L' | 'O' | 'U'))
}

fn is_hex24(s: &str) -> bool {
    s.len() == 24 && s.chars().all(|c| c.is_ascii_hexdigit())
}

/// Whether `s` has the shape of a 7TV emote id (ULID or 24 hex digits).
pub fn is_7tv_id(s: &str) -> bool {
    is_ulid(s) || is_hex24(s)
}

fn normalize_id(s: &str) -> String {
    if is_hex24(s) { s.to_ascii_lowercase() } else { s.to_ascii_uppercase() }
}

fn has_scheme(s: &str) -> bool {
    let Some((scheme, _)) = s.split_once("://") else { return false };
    let mut chars = scheme.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'))
}

/// An emote id from `7tv.app/emotes/<id>`, `old.7tv.app/emotes/<id>`,
/// `cdn.7tv.app/emote/<id>/2x.webp` (with or without a scheme, optionally in `<>`) or the bare id.
pub fn parse_7tv_id(input: &str) -> Option<String> {
    let s = input.trim();
    let s = s.strip_prefix('<').unwrap_or(s);
    let s = s.strip_suffix('>').unwrap_or(s);
    if s.is_empty() {
        return None;
    }
    if is_7tv_id(s) {
        return Some(normalize_id(s));
    }
    let full = if has_scheme(s) { s.to_string() } else { format!("https://{}", s.trim_start_matches('/')) };
    let url = Url::parse(&full).ok()?;
    let host = url.host_str()?.to_ascii_lowercase();
    let on_7tv = ["7tv.app", "7tv.io"].iter().any(|d| host == *d || host.ends_with(&format!(".{d}")));
    if !on_7tv {
        return None;
    }
    let id = emote_id_in_path(url.path())?;
    is_7tv_id(id).then(|| normalize_id(id))
}

/// The first `/emote/<id>` or `/emotes/<id>` in a URL path whose id is 24 to 26 characters long
/// and followed by `/`, `.` or the end of the path.
fn emote_id_in_path(path: &str) -> Option<&str> {
    path.match_indices('/').find_map(|(at, _)| {
        let rest = path.get(at + 1..)?;
        let rest = rest.strip_prefix("emote")?;
        let rest = rest.strip_prefix('s').unwrap_or(rest);
        let rest = rest.strip_prefix('/')?;
        let end = rest.find(|c: char| !is_alnum(c)).unwrap_or(rest.len());
        let run = rest.get(..end)?;
        let tail = rest.get(end..)?;
        let boundary = tail.is_empty() || tail.starts_with('/') || tail.starts_with('.');
        ((24..=26).contains(&run.len()) && boundary).then_some(run)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SET: &str = "01FDMJPSF8000CJ4MDR2MTZ6SD";
    const HEX: &str = "60ae958e229664e8667aea38";

    #[test]
    fn set_ids_from_links_and_bare_ids() {
        assert_eq!(set_id_of(SET), SET);
        assert_eq!(set_id_of(&format!("  https://7tv.app/emote-sets/{SET}  ")), SET);
        assert_eq!(set_id_of(&format!("https://old.7tv.app/emote-sets/{SET}?x=1")), SET);
        assert_eq!(set_id_of(&format!("7tv.app/emote-sets/{HEX}/")), HEX);
        assert_eq!(set_id_of("https://7tv.app/emote-sets/short"), "");
        assert_eq!(set_id_of(""), "");
        assert_eq!(set_id_of("not a link"), "");
        // Too long to be an id: neither a link target nor a bare id.
        assert_eq!(set_id_of(&"A".repeat(41)), "");
        assert_eq!(set_id_of(&format!("7tv.app/emote-sets/{}", "A".repeat(41))), "");
        // A profile link is not a set.
        assert_eq!(set_id_of(&format!("https://7tv.app/users/{SET}")), "");
    }

    #[test]
    fn user_ids_from_profile_links() {
        assert_eq!(user_id_of(&format!("https://7tv.app/users/{SET}")), SET);
        assert_eq!(user_id_of(&format!("https://old.7tv.app/users/{HEX}/emotes")), HEX);
        assert_eq!(user_id_of(&format!("https://7tv.app/emote-sets/{SET}")), "");
        assert_eq!(user_id_of(SET), "");
        assert_eq!(user_id_of("7tv.app/users/xyz"), "");
    }

    #[test]
    fn emote_ids_from_links() {
        assert_eq!(parse_7tv_id(SET).as_deref(), Some(SET));
        assert_eq!(parse_7tv_id(&SET.to_lowercase()).as_deref(), Some(SET));
        assert_eq!(parse_7tv_id(&HEX.to_uppercase()).as_deref(), Some(HEX));
        for link in [
            format!("https://7tv.app/emotes/{SET}"),
            format!("7tv.app/emotes/{SET}"),
            format!("<https://old.7tv.app/emotes/{SET}>"),
            format!("https://cdn.7tv.app/emote/{SET}/2x.webp"),
            format!("//cdn.7tv.app/emote/{SET}/4x.avif"),
            format!("https://7tv.app/emotes/{SET}?tab=1"),
        ] {
            assert_eq!(parse_7tv_id(&link).as_deref(), Some(SET), "{link}");
        }
        assert_eq!(parse_7tv_id("https://example.com/emotes/".to_string().as_str()), None);
        assert_eq!(parse_7tv_id(&format!("https://evil.com/emotes/{SET}")), None);
        assert_eq!(parse_7tv_id(&format!("https://not7tv.app/emotes/{SET}")), None);
        assert_eq!(parse_7tv_id("https://7tv.app/emotes/tooshort"), None);
        assert_eq!(parse_7tv_id(""), None);
        assert_eq!(parse_7tv_id("   "), None);
        // ULIDs never contain I, L, O or U.
        assert_eq!(parse_7tv_id("01FDMJPSF8000CJ4MDR2MTZ6SU"), None);
    }
}
