//! One language for every question: conditions, logs, kept values, "run until" and the palette.
//!
//! `rcx == 5 && [rsp+8] != 0`. A bare word is read in one fixed order: register, reserved word,
//! number, name. So `add` is a number, and a function of that name is written `"add"`.
//!
//! - Numbers are hexadecimal like everywhere in the app, `0n10` or `#10` is decimal. All values are
//!   unsigned, and calculations have 64 bits, or 128 when one side is wider than 64.
//! - `[x]` reads memory, as wide as a pointer unless `byte`, `word`, `dword` or `qword` stands
//!   before it. `x:Player.health` reads a field through a pointer.
//! - `&`, `|`, `^` and shifts bind tighter than comparisons, so `eax & 1 == 0` does what it says.
//! - `hits` counts how often the breakpoint was reached, this time included. `result`, `error`,
//!   `thread` and `said` are what a call returned, the last error, the thread and the debug output.
//! - `text(x)` compares with a text in quotes. `~` between two texts means "contains", without
//!   regard to case.
//!
//! What has no answer is `Nothing`: it equals only itself, is neither less nor more than anything,
//! and does not hold. Memory that cannot be read is an error, except for `text(x)`, which finds none.
use std::{ops::Range, sync::Arc};

const HELP: &str = "Numbers are hexadecimal, write 0n10 for decimal";
const NAMES: &str = "A name with spaces or signs in it belongs in quotes";
const TEXTS: &str = "Only texts can be compared with a text: \"secret\" in quotes, or text( ) for what an address points to";
/// How far brackets and signs can be nested.
const DEPTH: usize = 64;
/// How many steps a question can have, and thereby how deep it can get. Once names are replaced by
/// what they stand for, it can have twice as many.
const STEPS: usize = 512;
/// How far kept names can lead to other kept names.
const LEVELS: usize = 8;
/// How much of a text is looked at, in bytes.
const LONG: usize = 1024;
/// How long a text with answers in it can get, in bytes.
const MOST: usize = 1 << 16;

#[derive(Clone, PartialEq, Debug)]
pub enum Value {
    Number { v: u128, bytes: u8 },
    Text(String),
    /// There is no answer, such as the result of a call that has not returned.
    Nothing,
}

/// What a question is asked of: a stopped thread in the engine, a `Moment` in the window.
pub trait Scope {
    /// Registers, in lower case, reserved words, modules, which are where they begin, and other
    /// names. `None` for what it does not know, among it a part of a register: `Ask` cuts that out
    /// of the whole one.
    fn name(&self, name: &str) -> Option<Value>;
    /// Fill `out` from `va` on and return how much was there: short when some bytes are unknown.
    fn read(&self, va: u64, out: &mut [u8]) -> usize;
    /// `None` leaves it to `Ask`, which works out `arg` and `text` from registers and memory.
    fn call(&self, what: &Func, x: &Value) -> Option<Value>;
    /// The stop before of the same thread, which `changed(x)` asks a second time. It may know less.
    fn before(&self) -> Option<&dyn Scope> {
        None
    }
}

/// The questions that take a value. `changed(x)` is none of them: it needs `x` itself, to ask it of
/// `Scope::before` as well.
#[derive(Clone, PartialEq, Debug)]
pub enum Func {
    /// `arg(1)`: an argument of the function that begins here, counted from 1.
    Arg,
    /// `text(x)`: what is written at an address, in whichever encoding it is.
    Text,
    /// `module(x)`: the module an address lies in.
    Module,
    /// `x:Player.health`: a field through a pointer.
    Field(String),
}

/// What cannot be read, and where in the text. The words are for the user.
#[derive(Clone, PartialEq, Debug)]
pub struct Mistake {
    pub at: Range<usize>,
    pub text: String,
}

impl std::fmt::Display for Mistake {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.text)
    }
}

/// A question that has been understood.
#[derive(Clone, PartialEq, Debug)]
pub struct Ask {
    node: Node,
    bits: u32,
}

#[derive(Clone, PartialEq, Debug)]
enum Node {
    Number(u128),
    /// In lower case.
    Register(String),
    /// One of `WORDS`.
    Word(&'static str),
    /// In quotes it is a text where a text is expected.
    Name { name: String, quoted: bool, at: Range<usize> },
    Read(Box<Node>, u8),
    Call(Func, Box<Node>, Range<usize>),
    Changed(Box<Node>),
    Not(Box<Node>),
    Invert(Box<Node>),
    Negate(Box<Node>),
    Binary(Op, Box<Node>, Box<Node>),
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Op {
    Or,
    And,
    Eq,
    Ne,
    Le,
    Ge,
    Lt,
    Gt,
    Has,
    BitOr,
    Xor,
    BitAnd,
    Shl,
    Shr,
    Add,
    Sub,
    Mul,
    Div,
    Rem,
}

/// With how tightly they bind. Longest spelling first.
const OPS: [(&str, Op, u8); 19] = [
    ("||", Op::Or, 1),
    ("&&", Op::And, 2),
    ("==", Op::Eq, 3),
    ("!=", Op::Ne, 3),
    ("<<", Op::Shl, 7),
    (">>", Op::Shr, 7),
    ("<=", Op::Le, 3),
    (">=", Op::Ge, 3),
    ("<", Op::Lt, 3),
    (">", Op::Gt, 3),
    ("~", Op::Has, 3),
    ("|", Op::BitOr, 4),
    ("^", Op::Xor, 5),
    ("&", Op::BitAnd, 6),
    ("+", Op::Add, 8),
    ("-", Op::Sub, 8),
    ("*", Op::Mul, 9),
    ("/", Op::Div, 9),
    ("%", Op::Rem, 9),
];

/// Reserved words that are values.
const WORDS: [&str; 8] = ["hits", "result", "error", "thread", "said", "caller", "teb", "peb"];
/// Those that need an address, and those that need something in round brackets.
const SIZES: [&str; 4] = ["byte", "word", "dword", "qword"];
const CALLS: [&str; 4] = ["arg", "text", "module", "changed"];
const SEGMENTS: [&str; 6] = ["cs", "ds", "es", "ss", "fs", "gs"];

/// What a name stands for once symbols have been looked up.
#[derive(Clone, PartialEq, Debug)]
pub enum Named {
    Number(u64),
    In { module: String, rva: u64 },
    /// One of 1, 2, 4 or 8 bytes is read. Any other is where it lies, like an array in C.
    Field { offset: u32, size: u8 },
    /// A kept expression. It takes the place of its name, and its own names are looked up in turn;
    /// `lower` gives up with a mistake after 8 levels, so that two that name each other are found.
    Is(Ask),
}

impl Ask {
    /// `bits` is the width of the program: `[x]` reads a pointer of that size.
    pub fn parse(text: &str, bits: u32) -> Result<Ask, Mistake> {
        let mut p = Parser::new(text, bits);
        if p.rest().is_empty() {
            return Err(p.mistake(0, "There is nothing to read here"));
        }
        let node = p.binary(0)?;
        if p.rest().is_empty() { Ok(Ask { node, bits }) } else { Err(p.unexpected()) }
    }

    pub fn value(&self, s: &dyn Scope) -> Result<Value, String> {
        Ok(match (Asking { scope: s, bits: self.bits, again: false }).value(&self.node)? {
            Value::Number { v, bytes: 0 } => Value::Number { v, bytes: 8 },
            v => v,
        })
    }

    pub fn holds(&self, s: &dyn Scope) -> Result<bool, String> {
        self.value(s).map(|v| truth(&v))
    }

    /// Whether it is a question that is answered with yes or no, such as a comparison. Its value is 1 or 0 then,
    /// which other questions can come to as well.
    pub fn decides(&self) -> bool {
        match &self.node {
            Node::Not(_) | Node::Changed(_) | Node::Binary(Op::And | Op::Or | Op::Has, ..) => true,
            Node::Binary(op, ..) => compares(*op),
            _ => false,
        }
    }

    /// Names and fields become numbers or `module+rva`, so that the engine needs no symbols. What
    /// is left are modules, which the scope knows, also when they load later.
    pub fn lower(&self, names: &dyn Fn(&str) -> Option<Named>) -> Result<Ask, Mistake> {
        let node = Lower { names, steps: 2 * STEPS, at: 0..0 }.node(&self.node, 0)?;
        Ok(Ask { node, bits: self.bits })
    }

    /// As it can be typed again.
    pub fn text(&self) -> String {
        let mut out = String::new();
        self.node.write(self.bits, 0, &mut out);
        out
    }
}

// ---- words

/// What a register is part of, from which bit on, and how many bytes it has.
struct Place {
    whole: Option<&'static str>,
    shift: u32,
    bytes: u8,
}

fn register(name: &str, bits: u32) -> Option<Place> {
    const WIDE: [&str; 16] = ["rax", "rcx", "rdx", "rbx", "rsp", "rbp", "rsi", "rdi", "r8", "r9", "r10", "r11", "r12", "r13", "r14", "r15"];
    const NARROW: [&str; 8] = ["eax", "ecx", "edx", "ebx", "esp", "ebp", "esi", "edi"];
    let wide = bits == 64;
    let of = |i: usize, shift, bytes| Some(Place { whole: Some(if wide { WIDE[i] } else { NARROW[i] }), shift, bytes });
    let find = |all: &[&str]| all.iter().position(|r| *r == name);
    if let Some(i) = find(&NARROW) {
        return of(i, 0, 4);
    }
    if let Some(i) = NARROW.iter().position(|r| r[1..] == *name) {
        return of(i, 0, 2);
    }
    if let Some(i) = find(&["al", "cl", "dl", "bl"]) {
        return of(i, 0, 1);
    }
    if let Some(i) = find(&["ah", "ch", "dh", "bh"]) {
        return of(i, 8, 1);
    }
    let alone = |bytes| Some(Place { whole: None, shift: 0, bytes });
    match name {
        "eip" => return Some(Place { whole: wide.then_some("rip"), shift: 0, bytes: 4 }),
        "eflags" => return Some(Place { whole: wide.then_some("rflags"), shift: 0, bytes: 4 }),
        "cf" | "pf" | "af" | "zf" | "sf" | "tf" | "if" | "df" | "of" | "ftag" => return alone(1),
        "cs" | "ds" | "es" | "fs" | "gs" | "ss" | "fctrl" | "fstat" => return alone(2),
        "mxcsr" => return alone(4),
        "dr0" | "dr1" | "dr2" | "dr3" | "dr6" | "dr7" => return alone((bits / 8) as u8),
        _ => {}
    }
    let vectors = if wide { 16 } else { 8 };
    let number = |start: &str, end: &str, n: usize| {
        let d = name.strip_prefix(start)?.strip_suffix(end)?;
        d.parse().ok().filter(|i: &usize| *i < n && !d.starts_with('+'))
    };
    if number("xmm", "", vectors).or_else(|| number("ymm", "h", vectors)).is_some() {
        return alone(16);
    }
    if number("st", "", 8).is_some() {
        return alone(10);
    }
    if !wide {
        return None;
    }
    if let Some(i) = find(&WIDE) {
        return of(i, 0, 8);
    }
    if let Some(i) = find(&["spl", "bpl", "sil", "dil"]) {
        return of(i + 4, 0, 1);
    }
    if matches!(name, "rip" | "rflags") {
        return alone(8);
    }
    [("", 8), ("d", 4), ("w", 2), ("b", 1)].into_iter().find_map(|(end, bytes)| of(number("r", end, 16).filter(|i| *i >= 8)?, 0, bytes))
}

fn number(s: &str) -> Option<u128> {
    let s = s.replace(['_', '`'], "");
    if let Some(d) = s.strip_prefix("0n").or(s.strip_prefix('#')) {
        return d.parse().ok();
    }
    let h = s.strip_prefix("0x").unwrap_or(&s);
    u128::from_str_radix(h.strip_suffix('h').unwrap_or(h), 16).ok()
}

/// Whether a word means something of its own, so that a name spelled like it needs quotes.
fn taken(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    register(&name, 64).is_some() || WORDS.iter().chain(&SIZES).chain(&CALLS).any(|w| *w == name)
}

/// How many bytes at the start are one word. Beyond letters and digits it can have what stands in
/// names: `game.exe!Player::~Player`, `?hit@Player@@QEAAXXZ`.
fn word(s: &str) -> usize {
    let part = |c: char| c.is_alphanumeric() || "_`#.@?$".contains(c);
    let mut n = 0;
    loop {
        n += s[n..].find(|c| !part(c)).unwrap_or(s.len() - n);
        let rest = &s[n..];
        if n > 0 && rest.starts_with("::") {
            n += if rest.starts_with("::~") { 3 } else { 2 };
        } else if n > 0 && rest.starts_with('!') && rest[1..].starts_with(part) {
            n += 1;
        } else {
            return n;
        }
    }
}

fn unknown(name: &str, quoted: bool) -> String {
    if quoted {
        return format!("There is nothing called \"{name}\" here. To compare a text, write text( ) around its address");
    }
    let like_a_number = name.starts_with(|c: char| c.is_ascii_digit() || c == '#');
    format!("There is nothing called '{name}' here. {}", if like_a_number { HELP } else { NAMES })
}

// ---- reading

struct Parser<'a> {
    text: &'a str,
    at: usize,
    bits: u32,
    depth: usize,
    steps: usize,
    /// A name without quotes has been read, which may go on with what cannot be read.
    named: bool,
}

impl<'a> Parser<'a> {
    fn new(text: &'a str, bits: u32) -> Self {
        let mut p = Self { text, at: 0, bits, depth: 0, steps: 0, named: false };
        p.skip(0);
        p
    }

    fn rest(&self) -> &'a str {
        &self.text[self.at..]
    }

    /// Go past `n` bytes and the space after them.
    fn skip(&mut self, n: usize) {
        self.at += n;
        self.at += self.rest().len() - self.rest().trim_start().len();
    }

    fn eat(&mut self, token: &str) -> bool {
        let found = self.rest().starts_with(token);
        if found {
            self.skip(token.len());
        }
        found
    }

    /// About the next `n` bytes.
    fn mistake(&self, n: usize, text: impl Into<String>) -> Mistake {
        Mistake { at: self.at..self.at + n, text: text.into() }
    }

    fn unexpected(&self) -> Mistake {
        let rest = self.rest();
        let n = word(rest).max(rest.chars().next().map_or(0, char::len_utf8));
        match &rest[..n] {
            "" => self.mistake(0, "Something is missing at the end"),
            "=" => self.mistake(1, "Compare with ==, a single = does nothing"),
            t if t.starts_with(['\'', '‘', '’', '‚', '“', '”', '„', '«', '»']) => self.mistake(n, "A text or a name belongs in double quotes, such as \"secret\""),
            t if self.named && !")]}".contains(t) => self.mistake(n, format!("'{t}' was not expected. {NAMES}")),
            t => self.mistake(n, format!("'{t}' was not expected")),
        }
    }

    fn close(&mut self, token: &str) -> Result<(), Mistake> {
        if self.eat(token) { Ok(()) } else { Err(self.mistake(0, format!("A closing {token} is missing"))) }
    }

    /// Every node goes through here.
    fn made(&mut self, n: Node) -> Result<Node, Mistake> {
        self.steps += 1;
        if self.steps > STEPS { Err(self.mistake(0, "This is too long")) } else { Ok(n) }
    }

    fn binary(&mut self, least: u8) -> Result<Node, Mistake> {
        self.depth += 1;
        if self.depth > DEPTH {
            return Err(self.mistake(0, "This is too deeply nested"));
        }
        let start = self.at;
        let mut left = self.unary()?;
        while let Some((token, op, level)) = OPS.into_iter().find(|o| self.rest().starts_with(o.0)).filter(|o| o.2 >= least) {
            let end = self.at;
            self.skip(token.len());
            let middle = self.at;
            let right = self.binary(level + 1)?;
            // What a name stands for shows only in `lower`.
            let (a, b) = (left.is_text(), right.is_text());
            let wrong = |one, other| one == Some(false) && (op == Op::Has || compares(op) && other == Some(true));
            for (wrong, side) in [(wrong(b, a), middle..self.at), (wrong(a, b), start..end)] {
                if wrong {
                    return Err(Mistake { at: side.start..side.start + self.text[side].trim_end().len(), text: TEXTS.into() });
                }
            }
            left = self.made(Node::Binary(op, left.into(), right.into()))?;
        }
        self.depth -= 1;
        Ok(left)
    }

    fn unary(&mut self) -> Result<Node, Mistake> {
        let mut signs = vec![];
        while let Some(c) = self.rest().chars().next().filter(|c| "!~-+".contains(*c)) {
            if signs.len() == DEPTH {
                return Err(self.mistake(1, "This is too deeply nested"));
            }
            self.skip(1);
            signs.push(c);
        }
        let mut node = self.atom()?;
        while self.eat(":") {
            let start = self.at;
            let path = match self.quoted()? {
                Some(p) => p,
                None => {
                    let n = word(self.rest());
                    if n == 0 {
                        return Err(self.mistake(0, "The name of a field belongs after the :, such as Player.health"));
                    }
                    let p = self.rest()[..n].to_string();
                    self.skip(n);
                    p
                }
            };
            let at = start..start + self.text[start..self.at].trim_end().len();
            node = self.made(Node::Call(Func::Field(path), node.into(), at))?;
        }
        for c in signs.into_iter().rev() {
            node = match c {
                '!' => self.made(Node::Not(node.into()))?,
                '~' => self.made(Node::Invert(node.into()))?,
                '-' => self.made(Node::Negate(node.into()))?,
                _ => node,
            };
        }
        Ok(node)
    }

    /// `ds:[rcx]`, as listings write it.
    fn segment(&self) -> Result<(), Mistake> {
        let n = word(self.rest());
        let Some(s) = SEGMENTS.into_iter().find(|s| self.rest()[..n].eq_ignore_ascii_case(s)) else { return Ok(()) };
        if !self.rest()[n..].trim_start().starts_with(':') {
            return Ok(());
        }
        Err(self.mistake(n, match s {
            "fs" | "gs" => format!("What lies behind {s}: cannot be asked, because nobody says where it begins"),
            _ => format!("Leave out {s}: here, every address stands for itself"),
        }))
    }

    fn atom(&mut self) -> Result<Node, Mistake> {
        self.segment()?;
        if self.eat("(") {
            let node = self.binary(0)?;
            self.close(")")?;
            return Ok(node);
        }
        if self.rest().starts_with('[') {
            return self.memory((self.bits / 8) as u8);
        }
        let start = self.at;
        if let Some(name) = self.quoted()? {
            let at = start..start + self.text[start..self.at].trim_end().len();
            return self.made(Node::Name { name, quoted: true, at });
        }
        let n = word(self.rest());
        if n == 0 {
            return Err(self.unexpected());
        }
        let name = &self.rest()[..n];
        let at = start..start + n;
        self.skip(n);
        let lower = name.to_ascii_lowercase();
        // Registers win over numbers that look alike: `ah` is a register, `0ah` a number.
        if register(&lower, self.bits).is_some() {
            return self.made(Node::Register(lower));
        }
        if let Some(w) = WORDS.into_iter().find(|w| *w == lower) {
            return self.made(Node::Word(w));
        }
        if let Some(i) = SIZES.iter().position(|s| *s == lower) {
            if self.rest().get(..3).is_some_and(|s| s.eq_ignore_ascii_case("ptr")) {
                self.skip(3);
            }
            self.segment()?;
            return if self.rest().starts_with('[') { self.memory(1 << i) } else { Err(Mistake { at, text: format!("'{lower}' needs an [address] after it") }) };
        }
        if CALLS.contains(&&*lower) {
            if !self.eat("(") {
                return Err(Mistake { at, text: format!("'{lower}' needs something in ( ) after it") });
            }
            let x = self.binary(0)?.into();
            self.close(")")?;
            return self.made(match &*lower {
                "arg" => Node::Call(Func::Arg, x, at),
                "text" => Node::Call(Func::Text, x, at),
                "module" => Node::Call(Func::Module, x, at),
                _ => Node::Changed(x),
            });
        }
        if let Some(v) = number(&lower) {
            return self.made(Node::Number(v));
        }
        if register(&lower, 64).is_some() {
            return Err(Mistake { at, text: format!("A 32-bit program has no register '{lower}'") });
        }
        self.named = true;
        self.made(Node::Name { name: name.into(), quoted: false, at })
    }

    fn memory(&mut self, size: u8) -> Result<Node, Mistake> {
        self.eat("[");
        let node = self.binary(0)?;
        self.close("]")?;
        self.made(Node::Read(node.into(), size))
    }

    /// What stands in quotes, if they begin here. `\"` is a quote and `\\` a backslash.
    fn quoted(&mut self) -> Result<Option<String>, Mistake> {
        let Some(inside) = self.rest().strip_prefix('"') else { return Ok(None) };
        let mut out = String::new();
        let mut chars = inside.char_indices().peekable();
        while let Some((i, c)) = chars.next() {
            match c {
                '"' => {
                    self.skip(i + 2);
                    return Ok(Some(out));
                }
                '\\' => out.push(chars.next_if(|n| matches!(n.1, '"' | '\\')).map_or(c, |n| n.1)),
                _ => out.push(c),
            }
        }
        Err(self.mistake(self.rest().len(), "A closing \" is missing"))
    }
}

// ---- writing

fn quote(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        if matches!(c, '"' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('"');
}

impl Node {
    /// `least`: how tightly it has to bind to stand here without brackets.
    fn write(&self, bits: u32, least: u8, out: &mut String) {
        let level = match self {
            Node::Binary(op, ..) => level(*op).1,
            Node::Not(_) | Node::Invert(_) | Node::Negate(_) => 10,
            _ => 11,
        };
        if level < least {
            out.push('(');
            self.write(bits, 0, out);
            out.push(')');
            return;
        }
        let call = |name: &str, x: &Node, out: &mut String| {
            out.push_str(name);
            out.push('(');
            x.write(bits, 0, out);
            out.push(')');
        };
        match self {
            Node::Number(v) => {
                let s = format!("{v:X}");
                // `CF` would be the flag.
                out.push_str(if taken(&s) { "0" } else { "" });
                out.push_str(&s);
            }
            Node::Register(r) => out.push_str(r),
            Node::Word(w) => out.push_str(w),
            Node::Name { name, quoted, .. } => {
                if *quoted || taken(name) || number(&name.to_ascii_lowercase()).is_some() || name.is_empty() || word(name) < name.len() {
                    quote(name, out);
                } else {
                    out.push_str(name);
                }
            }
            Node::Read(x, size) => {
                if *size as u32 * 8 != bits {
                    out.push_str(SIZES[size.ilog2() as usize]);
                    out.push(' ');
                }
                out.push('[');
                x.write(bits, 0, out);
                out.push(']');
            }
            Node::Call(Func::Arg, x, _) => call("arg", x, out),
            Node::Call(Func::Text, x, _) => call("text", x, out),
            Node::Call(Func::Module, x, _) => call("module", x, out),
            Node::Changed(x) => call("changed", x, out),
            Node::Call(Func::Field(path), x, _) => {
                x.write(bits, 11, out);
                out.push(':');
                if path.is_empty() || word(path) < path.len() { quote(path, out) } else { out.push_str(path) }
            }
            Node::Not(x) | Node::Invert(x) | Node::Negate(x) => {
                out.push(match self {
                    Node::Not(_) => '!',
                    Node::Invert(_) => '~',
                    _ => '-',
                });
                x.write(bits, 10, out);
            }
            Node::Binary(op, a, b) => {
                a.write(bits, level, out);
                // Addresses are easier to read close together.
                let space = if level < 8 { " " } else { "" };
                out.push_str(space);
                out.push_str(self::level(*op).0);
                out.push_str(space);
                b.write(bits, level + 1, out);
            }
        }
    }
}

fn level(op: Op) -> (&'static str, u8) {
    OPS.iter().find(|o| o.1 == op).map_or(("", 0), |o| (o.0, o.2))
}

fn compares(op: Op) -> bool {
    matches!(op, Op::Eq | Op::Ne | Op::Le | Op::Ge | Op::Lt | Op::Gt)
}

// ---- names

struct Lower<'a> {
    names: &'a dyn Fn(&str) -> Option<Named>,
    /// How many are left.
    steps: usize,
    /// The name being replaced, as it stands in the text the user typed.
    at: Range<usize>,
}

impl Lower<'_> {
    fn mistake(&self, text: impl Into<String>) -> Mistake {
        Mistake { at: self.at.clone(), text: text.into() }
    }

    fn node(&mut self, n: &Node, level: usize) -> Result<Node, Mistake> {
        self.steps = self.steps.checked_sub(1).ok_or_else(|| self.mistake("This is too long once every name is replaced"))?;
        if let (0, Node::Name { at, .. } | Node::Call(Func::Field(_), _, at)) = (level, n) {
            self.at = at.clone();
        }
        Ok(match n {
            Node::Number(_) | Node::Register(_) | Node::Word(_) => n.clone(),
            Node::Name { name, quoted, .. } => self.name(name, *quoted, level)?,
            Node::Call(Func::Field(path), x, at) => {
                let (offset, size) = match (self.names)(path) {
                    Some(Named::Field { offset, size }) => (offset, size),
                    Some(_) => return Err(self.mistake(format!("'{path}' is not a field"))),
                    None => return Err(self.mistake(format!("There is no field '{path}'"))),
                };
                let x = self.node(x, level)?;
                if level == 0 {
                    self.at = at.clone();
                }
                let place = self.plus(x, offset.into())?;
                if matches!(size, 1 | 2 | 4 | 8) { Node::Read(place.into(), size) } else { place }
            }
            Node::Call(f, x, at) => Node::Call(f.clone(), self.node(x, level)?.into(), at.clone()),
            Node::Read(x, size) => Node::Read(self.node(x, level)?.into(), *size),
            Node::Changed(x) => Node::Changed(self.node(x, level)?.into()),
            Node::Not(x) => Node::Not(self.node(x, level)?.into()),
            Node::Invert(x) => Node::Invert(self.node(x, level)?.into()),
            Node::Negate(x) => Node::Negate(self.node(x, level)?.into()),
            // What is in quotes is a text or a name. Which one is meant shows only in what it meets.
            Node::Binary(op, a, b) if *op == Op::Has || compares(*op) => {
                let text = |n| *op == Op::Has || self.meant(n).is_text() == Some(true);
                let (beside_a, beside_b) = (text(b), text(a));
                Node::Binary(*op, self.side(a, beside_a, level)?.into(), self.side(b, beside_b, level)?.into())
            }
            Node::Binary(op, a, b) => Node::Binary(*op, self.node(a, level)?.into(), self.node(b, level)?.into()),
        })
    }

    /// The kept expression that a name leads to, else what stands there.
    fn meant(&self, n: &Node) -> Node {
        let mut n = n.clone();
        for _ in 0..LEVELS {
            let Node::Name { name, quoted: false, .. } = &n else { break };
            let Some(Named::Is(ask)) = (self.names)(name) else { break };
            n = ask.node;
        }
        n
    }

    /// One side of a comparison. `text`: only a text makes sense here.
    fn side(&mut self, n: &Node, text: bool, level: usize) -> Result<Node, Mistake> {
        if !text {
            return self.node(n, level);
        }
        if let (0, Node::Name { at, .. }) = (level, n) {
            self.at = at.clone();
        }
        match self.meant(n) {
            Node::Name { name, quoted: true, .. } => Ok(Node::Name { name, quoted: true, at: self.at.clone() }),
            m if m.is_text() == Some(true) => self.node(n, level),
            _ => Err(self.mistake(TEXTS)),
        }
    }

    fn name(&mut self, name: &str, quoted: bool, level: usize) -> Result<Node, Mistake> {
        match (self.names)(name) {
            Some(Named::Number(v)) => Ok(Node::Number(v.into())),
            Some(Named::In { module, rva }) => self.plus(Node::Name { name: module, quoted: false, at: self.at.clone() }, rva),
            Some(Named::Is(_)) if level == LEVELS => Err(self.mistake(format!("'{name}' leads through more than {LEVELS} other names, or back to itself"))),
            Some(Named::Is(ask)) => self.node(&ask.node, level + 1),
            Some(Named::Field { .. }) => Err(self.mistake(format!("'{name}' is a field, write what points to it and a : before it"))),
            None if is_module(name) => Ok(Node::Name { name: name.into(), quoted: false, at: self.at.clone() }),
            None => Err(self.mistake(unknown(name, quoted))),
        }
    }

    fn plus(&mut self, n: Node, by: u64) -> Result<Node, Mistake> {
        self.steps = self.steps.checked_sub(2).ok_or_else(|| self.mistake("This is too long once every name is replaced"))?;
        Ok(if by == 0 { n } else { Node::Binary(Op::Add, n.into(), Node::Number(by.into()).into()) })
    }
}

/// Whether a name nobody knows can be a module that is not loaded yet.
fn is_module(name: &str) -> bool {
    let end = name.rsplit_once('.').map_or("", |n| n.1);
    !name.contains('!') && ["exe", "dll", "sys", "ocx", "drv", "cpl", "scr", "asi", "pyd"].iter().any(|e| end.eq_ignore_ascii_case(e))
}

impl Node {
    /// What stands here in quotes.
    fn quote(&self) -> Option<&str> {
        if let Node::Name { name, quoted: true, .. } = self { Some(name) } else { None }
    }

    /// Whether the answer is a text. `None` for names, which can stand for anything.
    fn is_text(&self) -> Option<bool> {
        match self {
            Node::Name { .. } => None,
            n => Some(matches!(n, Node::Word("said") | Node::Call(Func::Text | Func::Module, ..))),
        }
    }
}

// ---- answering

struct Asking<'a> {
    scope: &'a dyn Scope,
    bits: u32,
    /// The stop before is asked for the sake of `changed(x)`. It is not asked for one before that.
    again: bool,
}

/// A number of no size is one with a minus sign: it takes the size of what it meets.
fn whole(v: u128) -> Value {
    Value::Number { v, bytes: if v > u64::MAX as u128 { 16 } else { 8 } }
}
fn yes(b: bool) -> Value {
    Value::Number { v: b as u128, bytes: 1 }
}
fn truth(v: &Value) -> bool {
    match v {
        Value::Number { v, .. } => *v != 0,
        Value::Text(t) => !t.is_empty(),
        Value::Nothing => false,
    }
}
fn cut(v: u128, bytes: u8) -> u128 {
    match bytes {
        0 => v & u64::MAX as u128,
        1..16 => v & ((1 << (bytes * 8)) - 1),
        _ => v,
    }
}
/// `v`, which has `bytes`, as it is compared with something of `other` bytes: `ecx == -1` compares 32 bits.
fn fit(v: u128, bytes: u8, other: u8) -> u128 {
    if bytes != 0 {
        v
    } else if other > 8 {
        cut(v as i64 as u128, other)
    } else {
        cut(v, other)
    }
}

impl Asking<'_> {
    fn value(&self, n: &Node) -> Result<Value, String> {
        match n {
            Node::Number(v) => Ok(whole(*v)),
            Node::Register(r) => self.register(r),
            Node::Word(w) => self.scope.name(w).ok_or_else(|| format!("'{w}' is not known here")),
            Node::Name { name, quoted, .. } => {
                // The scope would take `"cf"` for the flag.
                self.scope.name(name).filter(|_| !taken(name)).ok_or_else(|| unknown(name, *quoted))
            }
            Node::Read(x, size) => match self.value(x)? {
                Value::Nothing => Ok(Value::Nothing),
                v => self.read(self.address(&v)?, *size),
            },
            Node::Call(f, x, _) => match self.value(x)? {
                Value::Nothing => Ok(Value::Nothing),
                v => self.call(f, v),
            },
            Node::Changed(x) => self.changed(x),
            Node::Not(x) => Ok(yes(!truth(&self.value(x)?))),
            Node::Invert(x) => match self.value(x)? {
                Value::Number { v, bytes } => Ok(Value::Number { v: cut(!v, bytes), bytes }),
                v => alone(v),
            },
            Node::Negate(x) => match self.value(x)? {
                Value::Number { v, bytes } => Ok(Value::Number { v: cut(v.wrapping_neg(), bytes), bytes: if bytes == 8 { 0 } else { bytes } }),
                v => alone(v),
            },
            Node::Binary(Op::And, a, b) => Ok(yes(truth(&self.value(a)?) && truth(&self.value(b)?))),
            Node::Binary(Op::Or, a, b) => Ok(yes(truth(&self.value(a)?) || truth(&self.value(b)?))),
            Node::Binary(op, a, b) => {
                let (x, y) = self.sides(*op, a, b)?;
                let exact = !matches!((&**a, &**b), (Node::Call(Func::Module, ..), _) | (_, Node::Call(Func::Module, ..)));
                binary(*op, x, y, exact)
            }
        }
    }

    /// Both sides of an operator. What stands in quotes beside a text is a text, else a name.
    fn sides(&self, op: Op, a: &Node, b: &Node) -> Result<(Value, Value), String> {
        let side = |n: &Node, other: Option<&Value>| match n.quote() {
            Some(t) if op == Op::Has || matches!(other, Some(Value::Text(_) | Value::Nothing)) => Ok(Value::Text(t.into())),
            _ => self.value(n),
        };
        if a.quote().is_some() && op != Op::Has {
            let y = self.value(b)?;
            return Ok((side(a, Some(&y))?, y));
        }
        let x = side(a, None)?;
        let y = side(b, Some(&x))?;
        Ok((x, y))
    }

    fn register(&self, name: &str) -> Result<Value, String> {
        let whole = |p: Place| match self.scope.name(p.whole?)? {
            Value::Number { v, .. } => Some(Value::Number { v: cut(v >> p.shift, p.bytes), bytes: p.bytes }),
            v => Some(v),
        };
        match self.scope.name(name).or_else(|| whole(register(name, self.bits)?)) {
            // Flags have no size of their own.
            Some(Value::Number { v, bytes }) => Ok(Value::Number { v, bytes: bytes.max(1) }),
            Some(v) => Ok(v),
            None => Err(format!("The register '{name}' is not known here")),
        }
    }

    fn address(&self, v: &Value) -> Result<u64, String> {
        match v {
            Value::Number { v, .. } => Ok(if self.bits == 32 { *v as u32 as u64 } else { *v as u64 }),
            _ => Err("A text is not an address".into()),
        }
    }

    fn read(&self, at: u64, size: u8) -> Result<Value, String> {
        let mut b = [0; 16];
        if self.scope.read(at, &mut b[..size as usize]) < size as usize {
            return Err(format!("The memory at {at:X} cannot be read"));
        }
        Ok(Value::Number { v: u128::from_le_bytes(b), bytes: size })
    }

    fn call(&self, f: &Func, x: Value) -> Result<Value, String> {
        if let Some(v) = self.scope.call(f, &x) {
            return Ok(v);
        }
        match f {
            Func::Arg => self.argument(&x),
            Func::Text => {
                let mut b = [0; LONG];
                let n = self.scope.read(self.address(&x)?, &mut b);
                Ok(text(&b[..n.min(LONG)], n >= LONG).map_or(Value::Nothing, Value::Text))
            }
            Func::Module => Err("Which module an address lies in is not known here".into()),
            Func::Field(path) => Err(format!("There is no field '{path}' here")),
        }
    }

    /// By the calling convention of Windows, at the first instruction of the function.
    fn argument(&self, x: &Value) -> Result<Value, String> {
        const ARGUMENT: &str = "arg( ) takes the number of an argument, counted from 1";
        let n = match x {
            Value::Number { v, .. } => u8::try_from(*v).ok().filter(|n| *n > 0).ok_or(ARGUMENT)?,
            _ => return Err(ARGUMENT.into()),
        };
        let (sp, size) = if self.bits == 64 { ("rsp", 8) } else { ("esp", 4) };
        if let (64, Some(r)) = (self.bits, ["rcx", "rdx", "r8", "r9"].get(n as usize - 1)) {
            return self.register(r);
        }
        let at = self.address(&self.register(sp)?)?.wrapping_add(n as u64 * size as u64);
        self.read(self.address(&whole(at.into()))?, size)
    }

    fn changed(&self, x: &Node) -> Result<Value, String> {
        if self.again {
            return Ok(Value::Nothing);
        }
        let now = self.value(x)?;
        let before = self.scope.before().map(|s| Asking { scope: s, again: true, ..*self }.value(x));
        Ok(match (now, before) {
            (_, None | Some(Err(_) | Ok(Value::Nothing))) => Value::Nothing,
            (Value::Number { v, .. }, Some(Ok(Value::Number { v: old, .. }))) => yes(v != old),
            (now, Some(Ok(old))) => yes(now != old),
        })
    }
}

/// What a sign makes of something that is not a number.
fn alone(v: Value) -> Result<Value, String> {
    if v == Value::Nothing { Ok(v) } else { Err("A text cannot be calculated with".into()) }
}

/// `exact`: texts are compared with regard to case. Names of modules are not.
fn binary(op: Op, x: Value, y: Value, exact: bool) -> Result<Value, String> {
    use Value::*;
    let order = match (&x, &y) {
        (Text(a), Text(b)) if op == Op::Has => return Ok(yes(contains(a, b))),
        (Number { v, bytes }, Number { v: w, bytes: other }) if op != Op::Has => {
            let (a, b) = (fit(*v, *bytes, *other), fit(*w, *other, *bytes));
            if !compares(op) {
                return calculate(op, a, b, if bytes.max(other) > &8 { 16 } else { 8 });
            }
            a.cmp(&b)
        }
        (Text(a), Text(b)) if compares(op) => if !exact && a.eq_ignore_ascii_case(b) { std::cmp::Ordering::Equal } else { a.cmp(b) },
        (Nothing, _) | (_, Nothing) => {
            return Ok(match op {
                Op::Eq => yes(x == y),
                Op::Ne => yes(x != y),
                _ if op == Op::Has || compares(op) => yes(false),
                _ => Nothing,
            });
        }
        _ if op == Op::Has || compares(op) => return Err(TEXTS.into()),
        _ => return Err("A text cannot be calculated with".into()),
    };
    Ok(yes(match op {
        Op::Eq => order.is_eq(),
        Op::Ne => order.is_ne(),
        Op::Le => order.is_le(),
        Op::Ge => order.is_ge(),
        Op::Lt => order.is_lt(),
        _ => order.is_gt(),
    }))
}

fn calculate(op: Op, x: u128, y: u128, bytes: u8) -> Result<Value, String> {
    let by = y.min(128) as u32;
    let v = match op {
        Op::BitOr => x | y,
        Op::Xor => x ^ y,
        Op::BitAnd => x & y,
        Op::Shl => x.checked_shl(by).unwrap_or(0),
        Op::Shr => x.checked_shr(by).unwrap_or(0),
        Op::Add => x.wrapping_add(y),
        Op::Sub => x.wrapping_sub(y),
        Op::Mul => x.wrapping_mul(y),
        Op::Div => x.checked_div(y).ok_or("Division by zero")?,
        _ => x.checked_rem(y).ok_or("Division by zero")?,
    };
    Ok(Value::Number { v: cut(v, bytes), bytes })
}

fn contains(all: &str, part: &str) -> bool {
    part.is_empty() || all.as_bytes().windows(part.len()).any(|w| w.eq_ignore_ascii_case(part.as_bytes()))
}

/// The text that begins with these bytes, in one of the encodings Windows programs use. `cut`: there
/// is more after them.
fn text(b: &[u8], cut: bool) -> Option<String> {
    let fine = |c: char| !c.is_control() || matches!(c, '\t' | '\n' | '\r');
    let good = |s: &str| s.chars().all(fine);
    let narrow = &b[..b.iter().position(|c| *c == 0).unwrap_or(b.len())];
    let units: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|c| *c != 0).collect();
    let mut old = None;
    // One letter and a zero can also be the start of a longer text of two bytes each.
    if narrow.len() != 1 || units.len() < 2 || units[1] > 0xFF {
        match std::str::from_utf8(narrow) {
            Ok(s) if good(s) && (!s.is_empty() || !b.is_empty()) => return Some(s.into()),
            // The last letter can be cut in half.
            Err(e) if cut && narrow.len() == b.len() && e.error_len().is_none() => return std::str::from_utf8(&narrow[..e.valid_up_to()]).ok().filter(|s| good(s)).map(Into::into),
            _ => {}
        }
        old = western(narrow).filter(|s| good(s));
    }
    if old.is_some() && !eastern(&units, narrow) {
        return old;
    }
    let private = |c: char| ('\u{E000}'..='\u{F8FF}').contains(&c) || c == '\u{FFFE}' || c == '\u{FFFF}';
    let wide: Result<String, _> = char::decode_utf16(units.iter().copied()).collect();
    match wide {
        Ok(s) if !s.is_empty() && s.chars().all(|c| fine(c) && !private(c)) => Some(s),
        Err(e) if cut && units.len() == b.len() / 2 && units.last() == Some(&e.unpaired_surrogate()) => String::from_utf16(&units[..units.len() - 1]).ok().filter(|s| good(s)),
        _ => old,
    }
}

/// In Windows-1252, the older encoding of western Europe. `None` if there are too few plain letters
/// in it to be one of its languages.
fn western(b: &[u8]) -> Option<String> {
    const SIGNS: [char; 32] = [
        '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8D}', 'Ž', '\u{8F}', '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9D}', 'ž', 'Ÿ',
    ];
    let one = |c: &u8| if let 0x80..0xA0 = c { SIGNS[*c as usize - 0x80] } else { *c as char };
    let far = b.iter().filter(|c| !c.is_ascii()).count();
    (b.len() == 1 || !b.is_empty() && far * 3 <= b.len() * 2).then(|| b.iter().map(one).collect())
}

/// Whether bytes that can be read as Windows-1252 are rather Chinese, Japanese or Korean in units of
/// two bytes. Almost any western text gives such letters, but letters of several scripts, or rare
/// ones. And the other way round few of the bytes are letters.
fn eastern(units: &[u16], narrow: &[u8]) -> bool {
    let kana = |u: u16| matches!(u, 0x3040..0x3100);
    let hangul = |u: u16| matches!(u, 0xAC00..0xD7A4);
    let han = |u: u16| matches!(u, 0x4E00..0xA000);
    let sign = |u: u16| matches!(u, 0..0x100 | 0x2000..0x2800 | 0x3000..0x3020 | 0xFF00..0xFFF0);
    if !units.iter().all(|u| kana(*u) || hangul(*u) || han(*u) || sign(*u)) || units.iter().any(|u| hangul(*u)) && units.iter().any(|u| han(*u)) {
        return false;
    }
    let letter = |c: &u8| c.is_ascii_alphanumeric() || *c == b' ' || *c >= 0xC0;
    let pairs = narrow.chunks(2).zip(units).filter(|(_, u)| !kana(**u) && !hangul(**u));
    pairs.map(|(p, _)| p.iter().filter(|c| letter(c)).count()).sum::<usize>() * 4 <= narrow.len() * 3
}

// ---- texts with questions in them

/// Text with questions in it: `opened {text(rcx)}, {rdx}`. `{{` is a bracket that belongs to the text.
#[derive(Clone, PartialEq, Debug)]
pub struct Template(Vec<Part>);

#[derive(Clone, PartialEq, Debug)]
pub enum Part {
    Text(String),
    Value(Ask),
    /// Written the way the program means it, for questions in its own words: see `re::source::say`.
    Said(Ask, How),
}

/// What an answer of 64 bits stands for.
#[derive(Clone, PartialEq, Debug)]
pub enum How {
    Signed,
    Unsigned,
    Address,
    Yes,
    Letter,
    /// With so many bytes.
    Float(u8),
    Names(Arc<[(Arc<str>, u64)]>),
    /// Letters of so many bytes from there on, up to a zero or as many as the other answer says.
    Letters(u8, Option<Ask>),
}

impl How {
    fn write(&self, v: u64, s: &dyn Scope) -> Option<String> {
        Some(match self {
            How::Signed => (v as i64).to_string(),
            How::Unsigned => v.to_string(),
            How::Address => format!("{v:X}"),
            How::Yes => (v != 0).to_string(),
            How::Letter => char::from_u32(v as u32).filter(|c| !c.is_control()).map_or_else(|| v.to_string(), Into::into),
            How::Float(4) => f32::from_bits(v as u32).to_string(),
            How::Float(_) => f64::from_bits(v).to_string(),
            How::Names(all) => all.iter().find(|n| n.1 == v).map_or_else(|| (v as i64).to_string(), |n| n.0.to_string()),
            How::Letters(unit, long) => {
                let unit = *unit as usize;
                let long = match long.as_ref().map(|l| l.value(s)) {
                    None => LONG,
                    Some(Ok(Value::Number { v, .. })) => usize::try_from(v).unwrap_or(LONG).saturating_mul(unit).min(LONG),
                    Some(_) => return None,
                };
                let mut b = vec![0; long];
                let n = s.read(v, &mut b);
                if v == 0 || n == 0 && long > 0 {
                    return None;
                }
                let letters = b[..n].chunks_exact(unit).map(|c| c.iter().rev().fold(0u32, |v, b| v << 8 | *b as u32)).take_while(|c| *c != 0);
                match unit {
                    1 => String::from_utf8_lossy(&letters.map(|c| c as u8).collect::<Vec<_>>()).into_owned(),
                    2 => String::from_utf16_lossy(&letters.map(|c| c as u16).collect::<Vec<_>>()),
                    _ => letters.filter_map(char::from_u32).collect(),
                }
            }
        })
    }
}

impl Template {
    pub fn of(parts: Vec<Part>) -> Self {
        Self(parts)
    }

    pub fn parse(text: &str, bits: u32) -> Result<Template, Mistake> {
        let (mut parts, mut plain, mut at) = (vec![], String::new(), 0);
        while let Some(n) = text[at..].find(['{', '}']) {
            let rest = &text[at + n..];
            plain.push_str(&text[at..at + n]);
            at += n + 1;
            if rest.starts_with("{{") || rest.starts_with("}}") {
                at += 1;
            }
            if rest.starts_with('}') || rest.starts_with("{{") {
                plain.push_str(&rest[..1]);
                continue;
            }
            let mut p = Parser { at, ..Parser::new(text, bits) };
            p.skip(0);
            let node = p.binary(0)?;
            if !p.rest().starts_with('}') {
                return Err(if p.rest().is_empty() { p.mistake(0, "A closing } is missing") } else { p.unexpected() });
            }
            at = p.at + 1;
            if !plain.is_empty() {
                parts.push(Part::Text(std::mem::take(&mut plain)));
            }
            parts.push(Part::Value(Ask { node, bits }));
        }
        plain.push_str(&text[at..]);
        if !plain.is_empty() {
            parts.push(Part::Text(plain));
        }
        Ok(Self(parts))
    }

    /// `words` knows the names in quotes that are questions in the program's words.
    pub fn said(mut self, words: &dyn Fn(&str) -> Option<(Ask, How)>) -> Template {
        for p in &mut self.0 {
            if let Part::Value(Ask { node: Node::Name { name, quoted: true, .. }, .. }) = p
                && let Some((ask, how)) = words(name)
            {
                *p = Part::Said(ask, how);
            }
        }
        self
    }

    pub fn lower(&self, names: &dyn Fn(&str) -> Option<Named>) -> Result<Template, Mistake> {
        let one = |p: &Part| match p {
            Part::Text(t) => Ok(Part::Text(t.clone())),
            Part::Value(a) => a.lower(names).map(Part::Value),
            // Its names were looked up when it was made.
            p @ Part::Said(..) => Ok(p.clone()),
        };
        self.0.iter().map(one).collect::<Result<_, _>>().map(Self)
    }

    /// A question without an answer shows as `?`.
    pub fn write(&self, s: &dyn Scope) -> String {
        let mut out = String::new();
        for p in &self.0 {
            match p {
                Part::Text(t) => out.push_str(t),
                Part::Value(a) => match a.value(s) {
                    Ok(Value::Number { v, .. }) => out.push_str(&format!("{v:X}")),
                    Ok(Value::Text(t)) => out.push_str(&t),
                    Ok(Value::Nothing) | Err(_) => out.push('?'),
                },
                Part::Said(a, how) => match a.value(s) {
                    Ok(Value::Number { v, .. }) => out.push_str(how.write(v as u64, s).as_deref().unwrap_or("?")),
                    _ => out.push('?'),
                },
            }
            if out.len() > MOST {
                out.truncate(out.floor_char_boundary(MOST));
                break;
            }
        }
        out
    }
}
