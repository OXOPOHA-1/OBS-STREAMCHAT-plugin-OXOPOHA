//! What a piece of custom CSS would load from the internet.
//!
//! A style made by a stranger may carry `url(https://…)`: every time the scene opens, that server
//! learns the streamer's address, and it can change the picture on stream at any moment. The check
//! reads the CSS the way a browser does, so comments and escapes (`\75rl(…)`) hide nothing.

use std::collections::BTreeSet;
use std::ops::Range;
use std::str::Chars;

use url::Url;

/// A page address that exists nowhere: what resolves to it is relative, hence local.
const PAGE: &str = "http://page.invalid/overlay";

/// The hosts `css` would load something from, sorted. Pictures of this program (`/img/…`), `data:`
/// and `#fragments` are not among them.
pub fn foreign_hosts(css: &str) -> Vec<String> {
    let hosts: BTreeSet<String> = addresses(css).iter().filter_map(|(address, _)| foreign_host(address)).collect();
    hosts.into_iter().collect()
}

/// The same CSS without the foreign addresses: what they brought is missing, all the rest is as it was. Empty if that
/// does not help.
pub fn without_foreign(css: &str) -> String {
    let mut found: Vec<Range<usize>> =
        addresses(css).into_iter().filter(|(address, _)| foreign_host(address).is_some()).map(|(_, at)| at).collect();
    found.sort_by_key(|at| at.start);
    let mut out = String::with_capacity(css.len());
    let mut done = 0;
    for at in found {
        out.push_str(&css[done..at.start]);
        // An empty address would be the page itself.
        out.push_str("\"data:,\"");
        done = at.end;
    }
    out.push_str(&css[done..]);
    if foreign_hosts(&out).is_empty() { out } else { String::new() }
}

/// Everything that is or may be an address, and where it stands, quotes included.
fn addresses(css: &str) -> Vec<(String, Range<usize>)> {
    let chars = Reader { chars: css.chars(), length: css.len() };
    let mut scan = Scan { chars, addresses: Vec::new(), strings: Vec::new(), loose: false };
    scan.run();
    let Scan { mut addresses, strings, loose, .. } = scan;
    if loose {
        // `image-set(var(--a))` takes its address from anywhere, so every string may be one.
        addresses.extend(strings);
    }
    addresses
}

fn foreign_host(address: &str) -> Option<String> {
    let page = Url::parse(PAGE).ok()?;
    let target = page.join(address).ok()?;
    if target.host_str() == page.host_str() {
        return None;
    }
    target.host_str().filter(|host| !host.is_empty()).map(str::to_string)
}

struct Reader<'a> {
    chars: Chars<'a>,
    length: usize,
}

impl Reader<'_> {
    /// How many bytes have been read.
    fn at(&self) -> usize {
        self.length - self.chars.as_str().len()
    }

    fn peek(&self) -> Option<char> {
        self.chars.clone().next()
    }

    fn next(&mut self) -> Option<char> {
        self.chars.next()
    }

    fn next_if(&mut self, wanted: impl FnOnce(char) -> bool) -> Option<char> {
        self.peek().filter(|c| wanted(*c)).and_then(|_| self.next())
    }

    fn next_if_eq(&mut self, wanted: char) -> Option<char> {
        self.next_if(|c| c == wanted)
    }
}

struct Scan<'a> {
    chars: Reader<'a>,
    /// Certainly loaded.
    addresses: Vec<(String, Range<usize>)>,
    /// Every other string: loaded only as an argument of a function that takes plain strings.
    strings: Vec<(String, Range<usize>)>,
    /// Such a function is used.
    loose: bool,
}

impl Scan<'_> {
    fn run(&mut self) {
        // Between `@import` and the end of its statement a string is an address.
        let mut import = false;
        while let Some(c) = self.chars.peek() {
            match c {
                '/' => {
                    self.chars.next();
                    self.skip_comment();
                }
                '"' | '\'' => {
                    let begin = self.chars.at();
                    self.chars.next();
                    let text = (self.string(c), begin..self.chars.at());
                    if import { self.addresses.push(text) } else { self.strings.push(text) }
                }
                '@' => {
                    self.chars.next();
                    import = self.name().eq_ignore_ascii_case("import");
                }
                ';' | '{' | '}' => {
                    self.chars.next();
                    import = false;
                }
                c if is_name(c) || c == '\\' => {
                    let name = self.name().to_ascii_lowercase();
                    if self.chars.next_if_eq('(').is_some() {
                        self.function(&name);
                    }
                }
                _ => {
                    self.chars.next();
                }
            }
        }
    }

    fn function(&mut self, name: &str) {
        match name {
            "url" => {
                self.skip_space();
                let begin = self.chars.at();
                let found = match self.chars.next_if(|c| matches!(c, '"' | '\'')) {
                    Some(quote) => (self.string(quote), begin..self.chars.at()),
                    None => {
                        let (address, end) = self.bare_address();
                        (address, begin..end)
                    }
                };
                self.addresses.push(found);
            }
            "src" | "image" | "image-set" | "-webkit-image-set" => self.loose = true,
            _ => {}
        }
    }

    /// After a `/`.
    fn skip_comment(&mut self) {
        if self.chars.next_if_eq('*').is_none() {
            return;
        }
        let mut before = ' ';
        while let Some(c) = self.chars.next() {
            if before == '*' && c == '/' {
                return;
            }
            before = c;
        }
    }

    fn skip_space(&mut self) {
        while self.chars.next_if(|c| c.is_ascii_whitespace()).is_some() {}
    }

    /// A name at this place, escapes resolved. Always moves on.
    fn name(&mut self) -> String {
        let mut out = String::new();
        loop {
            if let Some(c) = self.chars.next_if(is_name) {
                out.push(c);
            } else if self.chars.next_if_eq('\\').is_some() {
                out.extend(self.escaped());
            } else {
                return out;
            }
        }
    }

    /// The rest of a string that began with `quote`.
    fn string(&mut self, quote: char) -> String {
        let mut out = String::new();
        while let Some(c) = self.chars.next() {
            match c {
                '\\' => out.extend(self.escaped()),
                '\n' | '\r' | '\u{c}' => break,
                c if c == quote => break,
                c => out.push(c),
            }
        }
        out
    }

    /// The rest of `url(address)` without quotes, and where the address ends.
    fn bare_address(&mut self) -> (String, usize) {
        let mut out = String::new();
        let mut end = self.chars.at();
        while let Some(c) = self.chars.next() {
            match c {
                ')' => break,
                '\\' => out.extend(self.escaped()),
                c => out.push(c),
            }
            end = self.chars.at();
        }
        (out.trim().to_string(), end)
    }

    /// The character after a `\`; nothing for a line that goes on.
    fn escaped(&mut self) -> Option<char> {
        let mut code = 0;
        let mut digits = 0;
        while digits < 6
            && let Some(digit) = self.chars.peek().and_then(|c| c.to_digit(16))
        {
            self.chars.next();
            code = code * 16 + digit;
            digits += 1;
        }
        if digits > 0 {
            // One space after the digits belongs to the escape.
            if self.chars.next_if_eq('\r').is_some() {
                self.chars.next_if_eq('\n');
            } else {
                self.chars.next_if(|c| c.is_ascii_whitespace());
            }
            return Some(char::from_u32(code).filter(|c| *c != '\0').unwrap_or('\u{fffd}'));
        }
        match self.chars.next()? {
            '\r' => {
                self.chars.next_if_eq('\n');
                None
            }
            '\n' | '\u{c}' => None,
            c => Some(c),
        }
    }
}

fn is_name(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '-' | '_') || !c.is_ascii()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn foreign_addresses_are_found_however_they_are_written() {
        let cases = [
            "a{background:url(https://evil.example/x.png)}",
            "a{background:URL( 'https://evil.example/x.png' )}",
            "a{background:url(\"//evil.example/x.png\")}",
            r"a{background:url(\\\\evil.example\\x.png)}",
            r"a{background:\75rl(https://evil.example/x)}",
            r"a{background:u\000072 l(https://evil.example/x)}",
            r"a{background:url(\68 ttps://evil.example/x)}",
            "a{background:url('https:\\\n//evil.example/x')}",
            "a{background:url(https:evil.example/x)}",
            "a{background:url(  \thttps://evil.example/x",
            "@import 'https://evil.example/x.css';",
            "@import/**/url(https://evil.example/x.css) screen;",
            r"@\69mport '//evil.example/x.css';",
            "/* a */@IMPORT \"https://evil.example/x.css\" layer(a);",
            "a{background:image-set('https://evil.example/x' 1x)}",
            "a{background:-webkit-image-set(url(https://evil.example/x) 1x)}",
            "a{--b:'https://evil.example/x';background:image-set(var(--b) 1x)}",
            "@font-face{src:src('https://evil.example/x')}",
            "a{content:'/*';background:url(https://evil.example/x)}",
            "a{content:'\\'';background:url(https://evil.example/x)}",
            "a{content:'open\n;background:url(https://evil.example/x)}",
            "/* url(https://other.example) **/a{background:url(https://evil.example/x)}",
            "a{background:url(HTTPS://EVIL.example:8443/x)}",
        ];
        for css in cases {
            assert_eq!(foreign_hosts(css), ["evil.example"], "{css}");
        }
        let two = "a{background:url(http://127.0.0.1/x)} b{background:url(ws://a.example)} c{cursor:url(//a.example)}";
        assert_eq!(foreign_hosts(two), ["127.0.0.1", "a.example"]);
    }

    #[test]
    fn only_the_foreign_address_is_taken_out() {
        let css = "@import url(https://fonts.example/a?b=c);\n.msg { color: red; background: url( 'https://a.example/x.png' ) }\n.é { background: url(/img/0123456789abcdef.png) }";
        let good = "@import url(\"data:,\");\n.msg { color: red; background: url( \"data:,\" ) }\n.é { background: url(/img/0123456789abcdef.png) }";
        assert_eq!(without_foreign(css), good);
        assert_eq!(without_foreign("@import '//a.example/x.css' screen; b{c:d}"), "@import \"data:,\" screen; b{c:d}");
        assert_eq!(
            without_foreign("a{--b:'https://a.example/x';background:image-set(var(--b) 1x)}"),
            "a{--b:\"data:,\";background:image-set(var(--b) 1x)}"
        );
        assert_eq!(without_foreign(good), good);
        assert_eq!(without_foreign("a{background:url(https://a.example/x"), "a{background:url(\"data:,\"");
    }

    #[test]
    fn local_addresses_and_plain_text_are_not_foreign() {
        let cases = [
            "",
            "a{background:url(/img/0123456789abcdef.png)}",
            "a{background:url(img/x.png) , url('?a') , url()}",
            "a{background:url(data:image/png;base64,AAAA//https://a.example)}",
            "a{filter:url(#glow)}",
            "a{content:'https://twitch.tv/me'}",
            "a::after{content:'url(https://a.example)'}",
            "/* background:url(https://a.example/x) */",
            "/* never closed url(https://a.example/x)",
            "a{background:image-set('/img/0123456789abcdef.png' 1x)}",
            "@import 'local.css';a{content:'https://a.example'}",
            "a{background:curl(https://a.example)}",
            "\\",
            "a{b:url(\\",
        ];
        for css in cases {
            assert!(foreign_hosts(css).is_empty(), "{css}: {:?}", foreign_hosts(css));
        }
        for style in streamchat_core::look::builtin_styles() {
            assert!(foreign_hosts(style.look["css"].as_str().unwrap()).is_empty());
        }
    }
}
