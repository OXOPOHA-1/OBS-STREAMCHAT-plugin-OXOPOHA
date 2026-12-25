//! A number that may differ from letter to letter: fixed, picked at random between two limits, or
//! worked out by a formula such as `sin(t*4 + i/2) * 6`.
//!
//! Formulas are what makes ideas possible that nobody foresaw. They are compiled once into a small
//! stack program, cannot loop, cannot fail (an impossible result counts as 0) and are cheap enough
//! to run for every letter of every message at 60 frames a second.

use std::sync::Arc;

use serde_json::{Value, json};

use super::node::{Kind, number};

/// What a formula can look at.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Facts {
    /// Seconds since the message arrived (since it began to leave, for leaving).
    pub t: f32,
    /// How much of the movement is done, 0 to 1.
    pub p: f32,
    /// The number of the letter (or word), from 0, and how many there are.
    pub i: f32,
    pub n: f32,
    pub word: f32,
    pub line: f32,
    /// A random number from 0 to 1 that stays the same for this letter…
    pub r: f32,
    /// …and one for the whole message.
    pub q: f32,
    /// The size of the source and of the thing that moves, in pixels.
    pub source: [f32; 2],
    pub own: [f32; 2],
}

/// A value of a design.
#[derive(Clone, Debug, PartialEq)]
pub enum Var {
    Is(f32),
    /// Picked once for each letter, word or message.
    Between(f32, f32),
    By(Arc<Formula>),
}

impl Var {
    pub fn formula(source: &str) -> Option<Var> {
        Formula::new(source).ok().map(|f| Var::By(Arc::new(f)))
    }

    pub fn get(&self, facts: &Facts) -> f32 {
        match self {
            Var::Is(v) => *v,
            Var::Between(a, b) => a + (b - a) * facts.r,
            Var::By(f) => f.get(facts),
        }
    }

    /// Whether it is this one fixed value, so that there is nothing to work out.
    pub fn is(&self, v: f32) -> bool {
        matches!(self, Var::Is(x) if *x == v)
    }
}

/// The kind of such a field. The limits hold for the result of a formula too.
pub struct Varying(pub f32, pub f32, pub f32, pub &'static str);

pub const fn var(min: f32, max: f32, step: f32, unit: &'static str) -> Varying {
    Varying(min, max, step, unit)
}

impl Varying {
    fn parse(&self, value: &Value) -> Option<Var> {
        let fit = |v: &Value| v.as_f64().map(|v| v as f32).filter(|v| v.is_finite()).map(|v| v.clamp(self.0, self.1));
        match value {
            Value::Number(_) => fit(value).map(Var::Is),
            Value::Array(two) if two.len() == 2 => Some(Var::Between(fit(&two[0])?, fit(&two[1])?)),
            Value::String(s) => match s.trim().parse::<f32>() {
                Ok(v) if v.is_finite() => Some(Var::Is(v.clamp(self.0, self.1))),
                _ => Var::formula(s),
            },
            _ => None,
        }
    }
}

impl Kind<Var> for Varying {
    fn read(&self, value: Option<&Value>, default: Var) -> Var {
        value.and_then(|v| self.parse(v)).unwrap_or(default)
    }
    fn write(&self, value: &Var) -> Value {
        match value {
            Var::Is(v) => number(*v),
            Var::Between(a, b) => json!([number(*a), number(*b)]),
            Var::By(f) => json!(f.source()),
        }
    }
    fn clean(&self, value: &Value) -> Option<Value> {
        self.parse(value).map(|v| self.write(&v))
    }
    fn schema(&self, default: &Var) -> Value {
        json!({ "kind": "var", "min": number(self.0), "max": number(self.1), "step": number(self.2),
                "unit": self.3, "default": self.write(default) })
    }
}

// ------------------------------------------------------------------------------- formulas

const MAX_SOURCE: usize = 400;
const MAX_STACK: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Op {
    Num(f32),
    Fact(Fact),
    Neg,
    Not,
    Bin(Bin),
    /// Function and how many values it takes.
    Call(Fun),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Fact {
    T,
    P,
    I,
    N,
    Word,
    Line,
    R,
    Q,
    SourceW,
    SourceH,
    OwnW,
    OwnH,
}

const FACTS: &[(&str, Fact)] = &[
    ("t", Fact::T),
    ("p", Fact::P),
    ("i", Fact::I),
    ("n", Fact::N),
    ("word", Fact::Word),
    ("line", Fact::Line),
    ("r", Fact::R),
    ("q", Fact::Q),
    ("W", Fact::SourceW),
    ("H", Fact::SourceH),
    ("w", Fact::OwnW),
    ("h", Fact::OwnH),
];

#[derive(Clone, Copy, Debug, PartialEq)]
enum Bin {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Pow,
    Lt,
    Gt,
    Le,
    Ge,
    Eq,
    Ne,
    And,
    Or,
}

macro_rules! functions {
    ($( $variant:ident $name:literal $args:literal ),* $(,)?) => {
        #[derive(Clone, Copy, Debug, PartialEq)]
        enum Fun { $( $variant, )* }
        const FUNCTIONS: &[(&str, Fun, usize)] = &[ $( ($name, Fun::$variant, $args), )* ];
    };
}

functions! {
    Sin "sin" 1, Cos "cos" 1, Tan "tan" 1, Abs "abs" 1, Sign "sign" 1, Floor "floor" 1, Ceil "ceil" 1,
    Round "round" 1, Fract "fract" 1, Sqrt "sqrt" 1, Exp "exp" 1, Ln "ln" 1,
    Min "min" 2, Max "max" 2, Mod "mod" 2, Clamp "clamp" 3, Mix "mix" 3, Smooth "smooth" 3,
    // waves with a period of 1 and values from -1 to 1 (`beat`: 0 to 1, a short push once a period)
    Tri "tri" 1, Saw "saw" 1, Square "square" 1, Beat "beat" 1,
    // the same number every time for the same input: a jump from one whole number to the next, or smooth
    Rand "rand" 1, Noise "noise" 1,
    If "if" 3,
}

/// Why a formula cannot be used.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trouble {
    Empty,
    TooLong,
    TooDeep,
    /// Something unexpected at this character.
    Unexpected(usize),
    /// An unknown name at this character.
    Unknown(usize),
}

/// A compiled formula.
#[derive(Clone, Debug)]
pub struct Formula {
    source: String,
    ops: Vec<Op>,
}

impl PartialEq for Formula {
    fn eq(&self, other: &Self) -> bool {
        self.source == other.source
    }
}

impl Formula {
    pub fn new(source: &str) -> Result<Formula, Trouble> {
        let source = source.trim();
        if source.is_empty() {
            return Err(Trouble::Empty);
        }
        if source.chars().count() > MAX_SOURCE {
            return Err(Trouble::TooLong);
        }
        let mut parser = Parser { chars: source.chars().collect(), at: 0, ops: Vec::new(), depth: 0 };
        parser.either()?;
        parser.space();
        if parser.at < parser.chars.len() {
            return Err(Trouble::Unexpected(parser.at));
        }
        let formula = Formula { source: source.to_string(), ops: parser.ops };
        if formula.deepest() > MAX_STACK {
            return Err(Trouble::TooDeep);
        }
        Ok(formula)
    }

    pub fn source(&self) -> &str {
        &self.source
    }

    /// Whether the result changes while nothing else does.
    pub fn moves(&self) -> bool {
        self.ops.iter().any(|op| matches!(op, Op::Fact(Fact::T)))
    }

    fn deepest(&self) -> usize {
        let (mut now, mut most) = (0usize, 0usize);
        for op in &self.ops {
            now = match op {
                Op::Num(_) | Op::Fact(_) => now + 1,
                Op::Neg | Op::Not => now,
                Op::Bin(_) => now.saturating_sub(1),
                Op::Call(f) => now + 1 - arguments(*f).min(now + 1),
            };
            most = most.max(now);
        }
        most
    }

    pub fn get(&self, facts: &Facts) -> f32 {
        let mut stack = [0.0f32; MAX_STACK];
        let mut top = 0usize;
        for op in &self.ops {
            match *op {
                Op::Num(v) => push(&mut stack, &mut top, v),
                Op::Fact(f) => push(&mut stack, &mut top, fact(f, facts)),
                Op::Neg => {
                    let v = pop(&stack, &mut top);
                    push(&mut stack, &mut top, -v);
                }
                Op::Not => {
                    let v = pop(&stack, &mut top);
                    push(&mut stack, &mut top, truth(v == 0.0));
                }
                Op::Bin(bin) => {
                    let b = pop(&stack, &mut top);
                    let a = pop(&stack, &mut top);
                    push(&mut stack, &mut top, binary(bin, a, b));
                }
                Op::Call(f) => {
                    let mut args = [0.0f32; 3];
                    for k in (0..arguments(f)).rev() {
                        args[k] = pop(&stack, &mut top);
                    }
                    push(&mut stack, &mut top, call(f, args));
                }
            }
        }
        let v = pop(&stack, &mut top);
        if v.is_finite() { v } else { 0.0 }
    }
}

fn push(stack: &mut [f32; MAX_STACK], top: &mut usize, v: f32) {
    if let Some(slot) = stack.get_mut(*top) {
        *slot = v;
        *top += 1;
    }
}

fn pop(stack: &[f32; MAX_STACK], top: &mut usize) -> f32 {
    *top = top.saturating_sub(1);
    stack.get(*top).copied().unwrap_or(0.0)
}

fn arguments(f: Fun) -> usize {
    FUNCTIONS.iter().find(|(_, x, _)| *x == f).map_or(1, |(_, _, n)| *n)
}

fn truth(v: bool) -> f32 {
    if v { 1.0 } else { 0.0 }
}

fn fact(f: Fact, facts: &Facts) -> f32 {
    match f {
        Fact::T => facts.t,
        Fact::P => facts.p,
        Fact::I => facts.i,
        Fact::N => facts.n,
        Fact::Word => facts.word,
        Fact::Line => facts.line,
        Fact::R => facts.r,
        Fact::Q => facts.q,
        Fact::SourceW => facts.source[0],
        Fact::SourceH => facts.source[1],
        Fact::OwnW => facts.own[0],
        Fact::OwnH => facts.own[1],
    }
}

fn binary(op: Bin, a: f32, b: f32) -> f32 {
    match op {
        Bin::Add => a + b,
        Bin::Sub => a - b,
        Bin::Mul => a * b,
        Bin::Div => {
            if b == 0.0 {
                0.0
            } else {
                a / b
            }
        }
        Bin::Rem => {
            if b == 0.0 {
                0.0
            } else {
                a.rem_euclid(b)
            }
        }
        Bin::Pow => a.powf(b),
        Bin::Lt => truth(a < b),
        Bin::Gt => truth(a > b),
        Bin::Le => truth(a <= b),
        Bin::Ge => truth(a >= b),
        Bin::Eq => truth(a == b),
        Bin::Ne => truth(a != b),
        Bin::And => truth(a != 0.0 && b != 0.0),
        Bin::Or => truth(a != 0.0 || b != 0.0),
    }
}

/// A number from 0 to 1 that depends only on `x`.
pub fn chance(x: f32) -> f32 {
    let mut v = x.to_bits() ^ 0x9e37_79b9;
    v = (v ^ (v >> 16)).wrapping_mul(0x7feb_352d);
    v = (v ^ (v >> 15)).wrapping_mul(0x846c_a68b);
    v ^= v >> 16;
    (v >> 8) as f32 / 16_777_216.0
}

fn call(f: Fun, [a, b, c]: [f32; 3]) -> f32 {
    match f {
        Fun::Sin => a.sin(),
        Fun::Cos => a.cos(),
        Fun::Tan => a.tan(),
        Fun::Abs => a.abs(),
        Fun::Sign => {
            if a == 0.0 {
                0.0
            } else {
                a.signum()
            }
        }
        Fun::Floor => a.floor(),
        Fun::Ceil => a.ceil(),
        Fun::Round => a.round(),
        Fun::Fract => a - a.floor(),
        Fun::Sqrt => a.max(0.0).sqrt(),
        Fun::Exp => a.exp(),
        Fun::Ln => {
            if a > 0.0 {
                a.ln()
            } else {
                0.0
            }
        }
        Fun::Min => a.min(b),
        Fun::Max => a.max(b),
        Fun::Mod => binary(Bin::Rem, a, b),
        Fun::Clamp => a.max(b.min(c)).min(b.max(c)),
        Fun::Mix => a + (b - a) * c,
        Fun::Smooth => {
            let x = if b == a { truth(c >= a) } else { ((c - a) / (b - a)).clamp(0.0, 1.0) };
            x * x * (3.0 - 2.0 * x)
        }
        Fun::Tri => 1.0 - 4.0 * ((a + 0.25) - (a + 0.25).floor() - 0.5).abs(),
        Fun::Saw => 2.0 * (a - a.floor()) - 1.0,
        Fun::Square => {
            if a - a.floor() < 0.5 {
                1.0
            } else {
                -1.0
            }
        }
        Fun::Beat => (-(a - a.floor()) * 6.0).exp(),
        Fun::Rand => chance(a.floor()),
        Fun::Noise => {
            let (whole, part) = (a.floor(), a - a.floor());
            let ease = part * part * (3.0 - 2.0 * part);
            (chance(whole) + (chance(whole + 1.0) - chance(whole)) * ease) * 2.0 - 1.0
        }
        Fun::If => {
            if a != 0.0 {
                b
            } else {
                c
            }
        }
    }
}

struct Parser {
    chars: Vec<char>,
    at: usize,
    ops: Vec<Op>,
    depth: usize,
}

impl Parser {
    fn space(&mut self) {
        while self.chars.get(self.at).is_some_and(|c| c.is_whitespace()) {
            self.at += 1;
        }
    }

    fn take(&mut self, text: &str) -> bool {
        self.space();
        let len = text.chars().count();
        if self.chars[self.at.min(self.chars.len())..].iter().take(len).copied().eq(text.chars()) {
            self.at += len;
            return true;
        }
        false
    }

    fn unexpected<T>(&self) -> Result<T, Trouble> {
        Err(Trouble::Unexpected(self.at))
    }

    /// `a ? b : c`
    fn either(&mut self) -> Result<(), Trouble> {
        self.depth += 1;
        if self.depth > MAX_STACK {
            return Err(Trouble::TooDeep);
        }
        self.level(0)?;
        if self.take("?") {
            self.either()?;
            if !self.take(":") {
                return self.unexpected();
            }
            self.either()?;
            self.ops.push(Op::Call(Fun::If));
        }
        self.depth -= 1;
        Ok(())
    }

    fn level(&mut self, n: usize) -> Result<(), Trouble> {
        const LEVELS: &[&[(&str, Bin)]] = &[
            &[("||", Bin::Or)],
            &[("&&", Bin::And)],
            &[("<=", Bin::Le), (">=", Bin::Ge), ("==", Bin::Eq), ("!=", Bin::Ne), ("<", Bin::Lt), (">", Bin::Gt)],
            &[("+", Bin::Add), ("-", Bin::Sub)],
            &[("*", Bin::Mul), ("/", Bin::Div), ("%", Bin::Rem)],
        ];
        let Some(ops) = LEVELS.get(n) else { return self.sign() };
        self.level(n + 1)?;
        while let Some((_, bin)) = ops.iter().find(|(text, _)| self.take(text)).copied() {
            self.level(n + 1)?;
            self.ops.push(Op::Bin(bin));
        }
        Ok(())
    }

    fn sign(&mut self) -> Result<(), Trouble> {
        self.depth += 1;
        if self.depth > MAX_STACK * 4 {
            return Err(Trouble::TooDeep);
        }
        if self.take("-") {
            self.sign()?;
            self.ops.push(Op::Neg);
        } else if self.take("!") {
            self.sign()?;
            self.ops.push(Op::Not);
        } else {
            self.take("+");
            self.value()?;
            if self.take("^") {
                self.sign()?;
                self.ops.push(Op::Bin(Bin::Pow));
            }
        }
        self.depth -= 1;
        Ok(())
    }

    fn value(&mut self) -> Result<(), Trouble> {
        self.space();
        let start = self.at;
        let Some(&c) = self.chars.get(self.at) else { return self.unexpected() };
        if c == '(' {
            self.at += 1;
            self.either()?;
            return if self.take(")") { Ok(()) } else { self.unexpected() };
        }
        if c.is_ascii_digit() || c == '.' {
            while self.chars.get(self.at).is_some_and(|c| c.is_ascii_digit() || *c == '.') {
                self.at += 1;
            }
            let text: String = self.chars[start..self.at].iter().collect();
            let v = text.parse::<f32>().map_err(|_| Trouble::Unexpected(start))?;
            self.ops.push(Op::Num(v));
            return Ok(());
        }
        if !c.is_ascii_alphabetic() {
            return self.unexpected();
        }
        while self.chars.get(self.at).is_some_and(char::is_ascii_alphanumeric) {
            self.at += 1;
        }
        let name: String = self.chars[start..self.at].iter().collect();
        if let Some((_, f, count)) = FUNCTIONS.iter().find(|(text, _, _)| *text == name) {
            if !self.take("(") {
                return self.unexpected();
            }
            for k in 0..*count {
                if k > 0 && !self.take(",") {
                    return self.unexpected();
                }
                self.either()?;
            }
            if !self.take(")") {
                return self.unexpected();
            }
            self.ops.push(Op::Call(*f));
            return Ok(());
        }
        match (name.as_str(), FACTS.iter().find(|(text, _)| *text == name)) {
            ("pi", _) => self.ops.push(Op::Num(std::f32::consts::PI)),
            (_, Some((_, f))) => self.ops.push(Op::Fact(*f)),
            _ => return Err(Trouble::Unknown(start)),
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eval(s: &str) -> f32 {
        let facts = Facts { t: 2.0, p: 0.5, i: 3.0, n: 10.0, r: 0.25, source: [500.0, 900.0], ..Facts::default() };
        Formula::new(s).unwrap_or_else(|e| panic!("{s}: {e:?}")).get(&facts)
    }

    #[test]
    fn arithmetic_follows_the_usual_order() {
        for (s, want) in [
            ("1 + 2 * 3", 7.0),
            ("(1 + 2) * 3", 9.0),
            ("2 ^ 3 ^ 2", 512.0),
            ("-2 ^ 2", -4.0),
            ("10 - 3 - 2", 5.0),
            ("-W", -500.0),
            ("i / n", 0.3),
            ("7 % 3 + mod(-1, 4)", 4.0),
            ("t > 1 && i == 3 ? 5 : 6", 5.0),
            ("!0 + !5", 1.0),
            ("clamp(12, 0, 10) + min(1, 2) + max(1, 2)", 13.0),
            ("mix(10, 20, p)", 15.0),
            ("if(0, 1, 2)", 2.0),
            ("1/0", 0.0),
            ("ln(-1) + sqrt(-4)", 0.0),
        ] {
            assert!((eval(s) - want).abs() < 1e-4, "{s} = {} not {want}", eval(s));
        }
    }

    #[test]
    fn waves_stay_inside_their_limits() {
        for k in 0..400 {
            let x = k as f32 * 0.037 - 6.0;
            for f in ["sin", "tri", "saw", "square", "noise"] {
                let v = eval(&format!("{f}({x})"));
                assert!((-1.0001..=1.0001).contains(&v), "{f}({x}) = {v}");
            }
            for f in ["beat", "rand", "fract"] {
                let v = eval(&format!("{f}({x})"));
                assert!((0.0..=1.0001).contains(&v), "{f}({x}) = {v}");
            }
        }
        assert_eq!(eval("rand(5)"), eval("rand(5.7)"));
        assert_ne!(eval("rand(5)"), eval("rand(6)"));
    }

    #[test]
    fn mistakes_are_pointed_at() {
        let trouble = |s: &str| Formula::new(s).err();
        assert_eq!(trouble(""), Some(Trouble::Empty));
        assert_eq!(trouble("1 +"), Some(Trouble::Unexpected(3)));
        assert_eq!(trouble("2 * foo"), Some(Trouble::Unknown(4)));
        assert_eq!(trouble("sin 5"), Some(Trouble::Unexpected(4)));
        assert_eq!(trouble("1 2"), Some(Trouble::Unexpected(2)));
        assert_eq!(trouble("(1"), Some(Trouble::Unexpected(2)));
        assert_eq!(trouble(&"1+".repeat(300)), Some(Trouble::TooLong));
        assert_eq!(trouble(&"(".repeat(100)), Some(Trouble::TooDeep));
        assert_eq!(trouble(&"-".repeat(300)), Some(Trouble::TooDeep));
    }

    #[test]
    fn a_value_reads_and_writes_in_all_three_forms() {
        let kind = var(-100.0, 100.0, 1.0, "px");
        for v in [json!(5), json!([-3, 4.5]), json!("sin(t) * 4")] {
            assert_eq!(kind.clean(&v), Some(v));
        }
        assert_eq!(kind.clean(&json!(900)), Some(json!(100)));
        assert_eq!(kind.clean(&json!("12")), Some(json!(12)));
        assert_eq!(kind.clean(&json!("oops(")), None);
        let facts = Facts { r: 0.5, ..Facts::default() };
        assert_eq!(kind.read(Some(&json!([10, 20])), Var::Is(0.0)).get(&facts), 15.0);
        assert!(Formula::new("t * 2").is_ok_and(|f| f.moves()));
        assert!(Formula::new("i * 2").is_ok_and(|f| !f.moves()));
    }
}
