//! A parser for one line of Twitch's IRC dialect.
//!
//! ```text
//! @badges=moderator/1;id=abc :nick!nick@nick.tmi.twitch.tv PRIVMSG #channel :hello there
//! ^ tags (IRCv3)             ^ prefix                      ^ command ^ params ^ trailing
//! ```
//!
//! The parser never fails: a line that makes no sense yields an empty command, which the layers
//! above ignore.

use std::collections::HashMap;

/// The `@key=value;…` block in front of a line, with values already unescaped.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Tags(HashMap<String, String>);

impl Tags {
    /// The value of a tag; `Some("")` for a tag that is present but empty.
    pub fn get(&self, key: &str) -> Option<&str> {
        self.0.get(key).map(String::as_str)
    }

    /// The value of a tag, treating an empty value like a missing tag.
    pub fn non_empty(&self, key: &str) -> Option<&str> {
        self.get(key).filter(|v| !v.is_empty())
    }

    /// A numeric tag. Anything that is not a finite number counts as zero, negatives too.
    pub fn count(&self, key: &str) -> u64 {
        self.get(key)
            .and_then(|v| v.trim().parse::<f64>().ok())
            .filter(|n| n.is_finite() && *n > 0.0)
            .map_or(0, |n| n as u64)
    }
}

/// One parsed line.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IrcLine {
    pub tags: Tags,
    /// What follows the leading colon: `nick!nick@nick.tmi.twitch.tv` or `tmi.twitch.tv`.
    pub prefix: String,
    /// `PRIVMSG`, `PING`, `001`, … Empty for a blank line.
    pub command: String,
    /// Middle parameters (for chat lines, the channel: `#name`).
    pub params: Vec<String>,
    /// The parameter introduced by ` :`: the chat text of a `PRIVMSG`.
    pub trailing: Option<String>,
}

impl IrcLine {
    /// The nickname part of the prefix, which is empty for server messages without a user.
    pub fn login(&self) -> &str {
        self.prefix.split('!').next().unwrap_or("")
    }
}

/// Parses one line, without its line ending.
pub fn parse_line(line: &str) -> IrcLine {
    let mut rest = line;
    let mut tags = HashMap::new();
    if let Some(after) = rest.strip_prefix('@') {
        let (raw, tail) = after.split_once(' ').unwrap_or((after, ""));
        for pair in raw.split(';').filter(|p| !p.is_empty()) {
            match pair.split_once('=') {
                Some((key, value)) => tags.insert(key.to_string(), unescape(value)),
                None => tags.insert(pair.to_string(), String::new()),
            };
        }
        rest = tail;
    }
    let mut prefix = "";
    if let Some(after) = rest.strip_prefix(':') {
        (prefix, rest) = after.split_once(' ').unwrap_or((after, ""));
    }
    let mut trailing = None;
    if let Some((head, text)) = rest.split_once(" :") {
        trailing = Some(text.to_string());
        rest = head;
    } else if let Some(text) = rest.strip_prefix(':') {
        trailing = Some(text.to_string());
        rest = "";
    }
    let mut words = rest.split(' ').filter(|w| !w.is_empty());
    let command = words.next().unwrap_or("").to_string();
    IrcLine {
        tags: Tags(tags),
        prefix: prefix.to_string(),
        command,
        params: words.map(str::to_string).collect(),
        trailing,
    }
}

/// Undoes IRCv3 tag escaping. An unknown escape stands for the character itself, and a lone
/// backslash at the end is kept.
fn unescape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('s') => out.push(' '),
            Some(':') => out.push(';'),
            Some('r') => out.push('\r'),
            Some('n') => out.push('\n'),
            Some(other) => out.push(other),
            None => out.push('\\'),
        }
    }
    out
}

/// Cuts a byte stream delivered in arbitrary pieces into lines.
///
/// One WebSocket frame may hold several lines or only the start of one; the unfinished tail waits
/// for the next frame.
#[derive(Debug, Default)]
pub struct LineBuffer {
    pending: String,
}

/// More than this without a line ending is not chat: drop it rather than grow without bound.
const MAX_PENDING: usize = 1 << 20;

impl LineBuffer {
    /// Adds a frame and returns the lines it completed, without line endings, blanks left out.
    pub fn push(&mut self, frame: &str) -> Vec<String> {
        self.pending.push_str(frame);
        let mut pieces: Vec<&str> = self.pending.split("\r\n").collect();
        let tail = pieces.pop().unwrap_or("").to_string();
        let lines = pieces.into_iter().filter(|l| !l.is_empty()).map(str::to_string).collect();
        self.pending = if tail.len() > MAX_PENDING { String::new() } else { tail };
        lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_chat_line() {
        let l = parse_line(
            "@badge-info=subscriber/8;badges=moderator/1,subscriber/6;color=#FF0000;display-name=Viewer;id=m1;user-id=7 :viewer!viewer@viewer.tmi.twitch.tv PRIVMSG #somechan :hello Kappa :D",
        );
        assert_eq!(l.command, "PRIVMSG");
        assert_eq!(l.prefix, "viewer!viewer@viewer.tmi.twitch.tv");
        assert_eq!(l.login(), "viewer");
        assert_eq!(l.params, ["#somechan"]);
        assert_eq!(l.trailing.as_deref(), Some("hello Kappa :D"));
        assert_eq!(l.tags.get("display-name"), Some("Viewer"));
        assert_eq!(l.tags.get("color"), Some("#FF0000"));
        assert_eq!(l.tags.get("missing"), None);
    }

    #[test]
    fn shapes_of_lines() {
        let ping = parse_line("PING :tmi.twitch.tv");
        assert_eq!(
            (ping.command.as_str(), ping.trailing.as_deref(), ping.prefix.as_str()),
            ("PING", Some("tmi.twitch.tv"), "")
        );

        let join = parse_line(":justinfan12345!justinfan12345@justinfan12345.tmi.twitch.tv JOIN #chan");
        assert_eq!(
            (join.command.as_str(), join.params.as_slice(), join.trailing.as_ref()),
            ("JOIN", ["#chan".to_string()].as_slice(), None)
        );

        let clear = parse_line("@room-id=1;tmi-sent-ts=1 :tmi.twitch.tv CLEARCHAT #somechan");
        assert_eq!((clear.command.as_str(), clear.trailing.as_ref()), ("CLEARCHAT", None));
        assert_eq!(clear.prefix, "tmi.twitch.tv");
        assert_eq!(clear.login(), "tmi.twitch.tv");

        let welcome = parse_line(":tmi.twitch.tv 001 justinfan1 :Welcome, GLHF!");
        assert_eq!(
            (welcome.command.as_str(), welcome.params.as_slice()),
            ("001", ["justinfan1".to_string()].as_slice())
        );

        let bare = parse_line(":only-a-prefix");
        assert_eq!((bare.prefix.as_str(), bare.command.as_str()), ("only-a-prefix", ""));
        let colon_only = parse_line(":");
        assert_eq!(colon_only.command, "");
        assert_eq!(parse_line("").command, "");
        assert_eq!(parse_line("@").command, "");
        assert_eq!(parse_line("@a=b").tags.get("a"), Some("b"));
        assert_eq!(parse_line("CAP * ACK :twitch.tv/tags").params, ["*", "ACK"]);
    }

    #[test]
    fn tags_escapes_and_flags() {
        let l = parse_line(r"@a=x\sy\:z\\w\rq\nr\bs;flag;empty=;last=trail\ :tmi.twitch.tv USERNOTICE #c");
        assert_eq!(l.tags.get("a"), Some("x y;z\\w\rq\nrbs"));
        assert_eq!(l.tags.get("flag"), Some(""));
        assert_eq!(l.tags.get("empty"), Some(""));
        assert_eq!(l.tags.get("last"), Some("trail\\"));
        assert_eq!(l.tags.non_empty("empty"), None);
        assert_eq!(l.tags.non_empty("a"), Some("x y;z\\w\rq\nrbs"));
        // The last duplicate wins; a value may itself contain '='.
        let d = parse_line("@k=1;k=2;u=a=b CMD");
        assert_eq!((d.tags.get("k"), d.tags.get("u")), (Some("2"), Some("a=b")));
    }

    #[test]
    fn numeric_tags() {
        let l = parse_line("@a=600;b=abc;c=-5;d=;e=1.9;f=7 CMD");
        let counts: Vec<u64> = ["a", "b", "c", "d", "e", "f", "missing"].iter().map(|k| l.tags.count(k)).collect();
        assert_eq!(counts, [600, 0, 0, 0, 1, 7, 0]);
    }

    #[test]
    fn frames_are_cut_into_lines() {
        let mut buf = LineBuffer::default();
        assert_eq!(buf.push("PING :a\r\nPRIV"), ["PING :a"]);
        assert_eq!(buf.push("MSG #c :hi\r\n\r\nJOIN #c\r\n"), ["PRIVMSG #c :hi", "JOIN #c"]);
        assert!(buf.push("no ending yet").is_empty());
        assert_eq!(buf.push("\r\n"), ["no ending yet"]);
        // A line ending split between two frames.
        assert!(buf.push("A\r").is_empty());
        assert_eq!(buf.push("\nB\r\n"), ["A", "B"]);
        // Endless garbage is dropped, the stream keeps working afterwards.
        assert!(buf.push(&"x".repeat(MAX_PENDING + 1)).is_empty());
        assert_eq!(buf.push("\r\nOK\r\n"), ["OK"]);
    }
}
