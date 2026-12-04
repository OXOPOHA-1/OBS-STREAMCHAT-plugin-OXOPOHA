//! Splitting a chat text around Twitch's own emotes.
//!
//! The `emotes` tag lists `id:start-end,start-end/id:…` ranges. Positions count Unicode code
//! points, not UTF-16 units and not bytes, so an emoji before an emote counts as one.

use streamchat_core::Part;

/// Characters people sprinkle into messages to get past repeat detection. They are removed from
/// the text, but only after the ranges were applied, because the ranges count them.
const INVISIBLE: [char; 2] = ['\u{34F}', '\u{E0000}'];

#[derive(Debug)]
struct Range<'a> {
    start: usize,
    end: usize,
    id: &'a str,
}

/// The text as parts: plain text and Twitch emotes. Invisible characters are removed from the
/// text parts.
pub fn split_text(text: &str, emotes_tag: &str) -> Vec<Part> {
    let chars: Vec<char> = text.chars().collect();
    let mut parts = Vec::new();
    let mut cursor = 0;
    for range in ranges(emotes_tag, chars.len()) {
        if range.start < cursor {
            continue;
        }
        if range.start > cursor {
            parts.push(text_part(&chars[cursor..range.start]));
        }
        let name: String = chars[range.start..=range.end].iter().collect();
        parts.push(Part::emote(name, emote_url(range.id)));
        cursor = range.end + 1;
    }
    if cursor < chars.len() {
        parts.push(text_part(&chars[cursor..]));
    }
    parts
}

fn text_part(chars: &[char]) -> Part {
    Part::text(chars.iter().filter(|c| !INVISIBLE.contains(c)).collect::<String>())
}

fn emote_url(id: &str) -> String {
    format!("https://static-cdn.jtvnw.net/emoticons/v2/{id}/default/dark/2.0")
}

/// The valid ranges of the tag, ordered by start. Entries that are malformed, reversed, outside
/// the text, or carry an id that could not belong in a URL path are skipped.
fn ranges(tag: &str, len: usize) -> Vec<Range<'_>> {
    let mut out = Vec::new();
    for entry in tag.split('/') {
        let mut halves = entry.split(':');
        let (Some(id), Some(positions)) = (halves.next(), halves.next()) else { continue };
        if !is_emote_id(id) {
            continue;
        }
        for position in positions.split(',') {
            let Some((start, end)) = position.split_once('-') else { continue };
            let (Ok(start), Ok(end)) = (start.parse::<usize>(), end.parse::<usize>()) else { continue };
            if start <= end && start < len {
                out.push(Range { start, end: end.min(len - 1), id });
            }
        }
    }
    out.sort_by_key(|r| r.start);
    out
}

fn is_emote_id(id: &str) -> bool {
    !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}
