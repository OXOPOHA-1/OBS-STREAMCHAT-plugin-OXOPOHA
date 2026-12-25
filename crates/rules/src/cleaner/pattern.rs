//! The small pattern language of the swear word tables.
//!
//! A pattern reads like a regular expression, but every letter stands for all that can be written
//! in its place, once or several times: `х` also matches `x`, `h`, `kh`, `}{`, a `*`, and `ххх`.
//! `‹…›` is a piece without that: its letters mean themselves. `¡` after a letter: no mask
//! ([`MASK`]) in its place. Inside `(?!…)` and `(?<!…)` letters do not stand for stars.
//!
//! Matching tries the alternatives in the order they are written and goes back when one leads
//! nowhere, as regular expressions in JavaScript do: which match is found, not only whether there
//! is one, decides what gets covered.

/// The star a masking sign turns into (`бл.ть`); a typed `*` counts as stronger evidence.
pub(super) const MASK: char = '∗';

/// What can be written in place of a letter.
pub(super) struct Lookalike {
    pub letter: char,
    pub one: &'static str,
    pub more: &'static [&'static str],
    /// The digit 6, where it can be a letter.
    pub six: bool,
}

/// A set of characters, one bit for each member of the alphabet the patterns know.
type Set = u128;

const SIGNS: &str = "@$*∗{}і'’`ё";
/// Everything that no pattern names. Only a negated set contains it.
const OTHER: u8 = 127;
/// Stands behind the last character of a word.
const WORD_END: u8 = 126;

/// The number of a character in the alphabet of the patterns.
pub(super) fn code(c: u16) -> u8 {
    match c {
        0x61..=0x7a => (c - 0x61) as u8,
        0x430..=0x44f => (c - 0x430) as u8 + 26,
        0x30..=0x39 => (c - 0x30) as u8 + 58,
        _ => SIGNS.chars().position(|s| s as u32 == u32::from(c)).map_or(OTHER, |i| 68 + i as u8),
    }
}

fn bit(c: char) -> Set {
    let code = u16::try_from(u32::from(c)).map_or(OTHER, code);
    debug_assert_ne!(code, OTHER, "{c} is not in the alphabet of the patterns");
    1 << code
}

fn set_of(chars: &str) -> Set {
    chars.chars().fold(0, |set, c| set | bit(c))
}

// ---------------------------------------------------------------- reading a pattern

enum Node {
    One(Set),
    Seq(Vec<Node>),
    Alt(Vec<Node>),
    Repeat { node: Box<Node>, min: usize, max: Option<usize> },
    Look { node: Box<Node>, behind: bool, negative: bool },
    Start,
    End,
}

struct Parser<'a> {
    rest: std::str::Chars<'a>,
    table: &'a [Lookalike],
    six: &'a str,
    /// Inside `‹…›`.
    raw: bool,
    /// Inside a negative look-around.
    negative: bool,
}

impl Parser<'_> {
    fn peek(&self) -> Option<char> {
        self.rest.clone().next()
    }

    fn eat(&mut self, text: &str) -> bool {
        match self.rest.as_str().strip_prefix(text) {
            Some(rest) => {
                self.rest = rest.chars();
                true
            }
            None => false,
        }
    }

    fn alternatives(&mut self) -> Node {
        let mut all = vec![self.sequence()];
        while self.eat("|") {
            all.push(self.sequence());
        }
        if all.len() == 1 { all.remove(0) } else { Node::Alt(all) }
    }

    fn sequence(&mut self) -> Node {
        let mut nodes = Vec::new();
        while let Some(c) = self.peek() {
            if matches!(c, '|' | ')') {
                break;
            }
            self.rest.next();
            match c {
                '‹' => self.raw = true,
                '›' => self.raw = false,
                _ => {
                    let node = self.item(c);
                    nodes.push(self.repeated(node));
                }
            }
        }
        Node::Seq(nodes)
    }

    fn item(&mut self, c: char) -> Node {
        match c {
            '(' => self.group(),
            '[' => Node::One(self.set()),
            '^' => Node::Start,
            '$' => Node::End,
            '.' => Node::One(!0),
            _ if self.raw || !c.is_alphabetic() => Node::One(bit(c)),
            _ => self.letter(c),
        }
    }

    fn group(&mut self) -> Node {
        let look = [("?:", None), ("?!", Some((false, true))), ("?=", Some((false, false)))]
            .into_iter()
            .chain([("?<!", Some((true, true))), ("?<=", Some((true, false)))])
            .find(|(mark, _)| self.eat(mark))
            .and_then(|(_, look)| look);
        let outer = self.negative;
        self.negative |= matches!(look, Some((_, true)));
        let node = self.alternatives();
        self.negative = outer;
        self.eat(")");
        match look {
            Some((behind, negative)) => Node::Look { node: Box::new(node), behind, negative },
            None => node,
        }
    }

    fn repeated(&mut self, node: Node) -> Node {
        let (min, max) = match self.peek() {
            Some('?') => (0, Some(1)),
            Some('*') => (0, None),
            Some('+') => (1, None),
            _ => return node,
        };
        self.rest.next();
        Node::Repeat { node: Box::new(node), min, max }
    }

    /// `[…]`: characters and ranges; outside of `‹…›` every letter brings its lookalikes.
    fn set(&mut self) -> Set {
        let negated = self.eat("^");
        let mut set = 0;
        while let Some(c) = self.rest.next().filter(|&c| c != ']') {
            if !self.raw && c.is_alphabetic() {
                set |= set_of(self.lookalike(c).map_or("", |l| l.one)) | bit(c) | self.stars();
            } else if self.eat("-") {
                let end = self.rest.next().unwrap_or(c);
                set |= (c..=end).fold(0, |set, c| set | bit(c));
            } else {
                set |= bit(c);
            }
        }
        if negated { !set } else { set }
    }

    fn lookalike(&self, c: char) -> Option<&Lookalike> {
        self.table.iter().find(|l| l.letter == c)
    }

    fn stars(&self) -> Set {
        if self.negative { 0 } else { bit('*') | bit(MASK) }
    }

    fn letter(&mut self, c: char) -> Node {
        let mut stars = self.stars();
        if self.eat("¡") {
            stars &= !bit(MASK);
        }
        let mut all = vec![Node::One(self.lookalike(c).map_or(bit(c), |l| set_of(l.one)) | stars)];
        if let Some(l) = self.lookalike(c) {
            all.extend(l.more.iter().map(|m| Node::Seq(m.chars().map(|c| Node::One(bit(c))).collect())));
            if l.six {
                all.push(Parser { rest: self.six.chars(), table: &[], six: "", raw: true, negative: false }.sequence());
            }
        }
        let node = if all.len() == 1 { all.remove(0) } else { Node::Alt(all) };
        Node::Repeat { node: Box::new(node), min: 1, max: None }
    }
}

// ---------------------------------------------------------------- the program made of it

#[derive(Clone, Copy)]
enum Op {
    /// One character of the set.
    One(Set),
    /// As many characters of the set as there are, at least one.
    Many(Set),
    /// Go on with the next step; if that leads nowhere, with the given one. The set holds what can
    /// follow the next step at all: most ways are given up without walking them.
    Try(Set, u16),
    Jump(u16),
    /// The steps after this one, up to their `Done`, must (or must not) match here; then go on with `next`.
    Look {
        behind: bool,
        negative: bool,
        next: u16,
    },
    Start,
    End,
    /// The prefixes end here.
    Root,
    Done,
}

pub(super) struct Program {
    ops: Vec<Op>,
    /// Characters a match can begin with.
    first: Set,
}

/// A match from the start of a word.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Match {
    pub end: usize,
    /// How much of it are prefixes.
    pub prefixes: usize,
}

impl Program {
    /// `prefixes`: alternatives of which up to two may stand before `root`. Nothing for an empty root.
    pub fn new(prefixes: &str, root: &str, table: &[Lookalike], six: &str) -> Option<Program> {
        if root.is_empty() {
            return None;
        }
        let parse = |text: &str| Parser { rest: text.chars(), table, six, raw: false, negative: false }.alternatives();
        let mut program = Program { ops: Vec::new(), first: 0 };
        if !prefixes.is_empty() {
            let twice = Node::Repeat { node: Box::new(parse(prefixes)), min: 0, max: Some(2) };
            program.add(&twice, false);
        }
        program.ops.push(Op::Root);
        program.add(&parse(root), false);
        program.ops.push(Op::Done);
        program.first = program.first_from(0);
        for at in 0..program.ops.len() {
            if let Op::Try(_, other) = program.ops[at] {
                program.ops[at] = Op::Try(program.first_from(at + 1), other);
            }
        }
        Some(program)
    }

    fn here(&self) -> u16 {
        self.ops.len() as u16
    }

    /// Adds a step whose target is not known yet and returns its place.
    fn reserve(&mut self) -> usize {
        self.ops.push(Op::Done);
        self.ops.len() - 1
    }

    /// `back`: the steps are for reading from right to left.
    fn add(&mut self, node: &Node, back: bool) {
        match node {
            Node::One(set) => self.ops.push(Op::One(*set)),
            Node::Seq(nodes) if back => nodes.iter().rev().for_each(|n| self.add(n, back)),
            Node::Seq(nodes) => nodes.iter().for_each(|n| self.add(n, back)),
            Node::Alt(nodes) => self.add_alternatives(nodes, back),
            Node::Repeat { node, min, max } => self.add_repeat(node, *min, *max, back),
            Node::Look { node, behind, negative } => {
                let look = self.reserve();
                self.add(node, *behind);
                self.ops.push(Op::Done);
                self.ops[look] = Op::Look { behind: *behind, negative: *negative, next: self.here() };
            }
            Node::Start => self.ops.push(Op::Start),
            Node::End => self.ops.push(Op::End),
        }
    }

    fn add_alternatives(&mut self, nodes: &[Node], back: bool) {
        let mut leave = Vec::new();
        for (i, node) in nodes.iter().enumerate() {
            let last = i + 1 == nodes.len();
            let other = (!last).then(|| self.reserve());
            self.add(node, back);
            if let Some(other) = other {
                leave.push(self.reserve());
                self.ops[other] = Op::Try(0, self.here());
            }
        }
        for at in leave {
            self.ops[at] = Op::Jump(self.here());
        }
    }

    fn add_repeat(&mut self, node: &Node, min: usize, max: Option<usize>, back: bool) {
        if let (Node::One(set), 1, None) = (node, min, max) {
            return self.ops.push(Op::Many(*set));
        }
        (0..min).for_each(|_| self.add(node, back));
        match max {
            Some(max) => {
                let skip: Vec<usize> = (min..max)
                    .map(|_| {
                        let at = self.reserve();
                        self.add(node, back);
                        at
                    })
                    .collect();
                for at in skip {
                    self.ops[at] = Op::Try(0, self.here());
                }
            }
            None => {
                let again = self.reserve();
                self.add(node, back);
                self.ops.push(Op::Jump(again as u16));
                self.ops[again] = Op::Try(0, self.here());
            }
        }
    }

    /// What can stand where step `at` begins, in a forward match that goes on from there.
    fn first_from(&self, at: usize) -> Set {
        match self.ops[at] {
            Op::One(set) | Op::Many(set) => set,
            Op::Try(_, other) => self.first_from(at + 1) | self.first_from(other.into()),
            Op::Jump(next) | Op::Look { next, .. } => self.first_from(next.into()),
            Op::Start | Op::Root => self.first_from(at + 1),
            Op::End => 1 << WORD_END,
            Op::Done => !0,
        }
    }

    /// The match that starts at `from` in a word given as [`code`]s.
    pub fn match_at(&self, word: &[u8], from: usize) -> Option<Match> {
        let first = *word.get(from)?;
        if self.first >> first & 1 == 0 {
            return None;
        }
        let mut run = Run { ops: &self.ops, word, root: from };
        let end = run.forward(0, from)?;
        Some(Match { end, prefixes: run.root - from })
    }
}

struct Run<'a> {
    ops: &'a [Op],
    word: &'a [u8],
    root: usize,
}

impl Run<'_> {
    fn is(&self, at: usize, set: Set) -> bool {
        self.word.get(at).is_some_and(|&c| set >> c & 1 == 1)
    }

    /// Where the match ends that goes on with step `op` at `at`.
    fn forward(&mut self, mut op: usize, mut at: usize) -> Option<usize> {
        loop {
            match self.ops[op] {
                Op::One(set) => {
                    if !self.is(at, set) {
                        return None;
                    }
                    at += 1;
                }
                Op::Many(set) => {
                    let mut end = at;
                    while self.is(end, set) {
                        end += 1;
                    }
                    while end > at + 1 {
                        if let Some(done) = self.forward(op + 1, end) {
                            return Some(done);
                        }
                        end -= 1;
                    }
                    if end == at {
                        return None;
                    }
                    at = end;
                }
                Op::Try(first, other) => {
                    let next = self.word.get(at).copied().unwrap_or(WORD_END);
                    if first >> next & 1 == 1
                        && let Some(done) = self.forward(op + 1, at)
                    {
                        return Some(done);
                    }
                    op = other.into();
                    continue;
                }
                Op::Jump(next) => {
                    op = next.into();
                    continue;
                }
                Op::Look { behind, negative, next } => {
                    let found = if behind { self.backward(op + 1, at) } else { self.forward(op + 1, at).is_some() };
                    if found == negative {
                        return None;
                    }
                    op = next.into();
                    continue;
                }
                Op::Start if at > 0 => return None,
                Op::End if at < self.word.len() => return None,
                Op::Start | Op::End => {}
                Op::Root => self.root = at,
                Op::Done => return Some(at),
            }
            op += 1;
        }
    }

    /// Whether the steps match what stands before `at`, read from right to left.
    fn backward(&self, mut op: usize, mut at: usize) -> bool {
        loop {
            match self.ops[op] {
                Op::One(set) => {
                    if at == 0 || !self.is(at - 1, set) {
                        return false;
                    }
                    at -= 1;
                }
                Op::Many(set) => {
                    while at > 0 && self.is(at - 1, set) {
                        at -= 1;
                        if self.backward(op + 1, at) {
                            return true;
                        }
                    }
                    return false;
                }
                Op::Try(_, other) => {
                    if self.backward(op + 1, at) {
                        return true;
                    }
                    op = other.into();
                    continue;
                }
                Op::Jump(next) => {
                    op = next.into();
                    continue;
                }
                Op::Start if at > 0 => return false,
                Op::End if at < self.word.len() => return false,
                // The tables look around only from the main line of a pattern.
                Op::Start | Op::End | Op::Root | Op::Look { .. } => {}
                Op::Done => return true,
            }
            op += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TABLE: &[Lookalike] = &[
        Lookalike { letter: 'х', one: "хxh", more: &["kh", "}{"], six: false },
        Lookalike { letter: 'б', one: "бb", more: &[], six: true },
    ];

    fn end_of(pattern: &str, word: &str) -> Option<usize> {
        let word: Vec<u8> = word.encode_utf16().map(code).collect();
        Program::new("", pattern, TABLE, "6(?=[а-я]|$)").unwrap().match_at(&word, 0).map(|m| m.end)
    }

    #[test]
    fn letters_match_what_looks_like_them() {
        for word in ["ху", "xу", "khу", "}{у", "*у", "ххxу", "∗у"] {
            assert_eq!(end_of("ху", word), Some(word.encode_utf16().count()), "{word}");
        }
        assert_eq!(end_of("ху", "ку"), None);
        assert_eq!(end_of("х¡у", "∗у"), None);
        assert_eq!(end_of("х¡у", "*у"), Some(2));
        assert_eq!(end_of("‹х›у", "xу"), None);
        assert_eq!((end_of("б", "6а"), end_of("б", "61")), (Some(1), None));
    }

    #[test]
    fn the_first_alternative_wins_and_loops_give_back() {
        assert_eq!(end_of("‹а|аб›", "аб"), Some(1));
        assert_eq!(end_of("‹(?:а|аб)›$", "аб"), Some(2));
        assert_eq!(end_of("‹[аб]+б›", "аббв"), Some(3));
        assert_eq!(end_of("а(?:б)?в", "ав"), Some(2));
    }

    #[test]
    fn looking_around() {
        assert_eq!(end_of("а(?!б)", "аб"), None);
        assert_eq!(end_of("а(?!б)", "а*"), Some(2));
        assert_eq!(end_of("аб‹(?<=аб)в›", "абв"), Some(3));
        assert_eq!(end_of("аб‹(?<!^[а]+б)в›", "абв"), None);
        assert_eq!(end_of("аб‹(?<!гб|б)в›", "абв"), None);
        assert_eq!(end_of("‹[^а]›", "?"), Some(1));
    }

    #[test]
    fn prefixes_are_told_from_the_root() {
        let program = Program::new("на|за", "ху", TABLE, "").unwrap();
        let word: Vec<u8> = "заначху".encode_utf16().map(code).collect();
        assert_eq!(program.match_at(&word, 0), None);
        let word: Vec<u8> = "заназаху".encode_utf16().map(code).collect();
        assert_eq!(program.match_at(&word, 0), None);
        assert_eq!(program.match_at(&word, 2), Some(Match { end: 8, prefixes: 4 }));
    }
}
