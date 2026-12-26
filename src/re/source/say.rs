//! The words of the program: what is asked in the text is read as C++ and Rust write it, as far as the
//! two have it in common. `player->health > 5 && mode == "none"`.
//!
//! Numbers are decimal here and have signs. What is read gives a value at once (`Say::value`), or a
//! question in hexed's own language (`Say::asked`), for the engine, which has to decide thousands of
//! times a second and knows no types. Both calculate with 64 bits and give the same answer, and `&`,
//! `|` and `^` bind tighter than comparisons as in Rust, so `flags & 1 == 0` does what it says.
use super::holds::{Holds, Thing, argument};
use crate::{
    core::ask::{Ask, How, Mistake},
    re::types::{Kind, Prim, Type},
};

/// How far brackets and signs can be nested.
const DEPTH: usize = 48;
/// The longest text that can be compared, in letters.
const LONGEST: usize = 64;

/// Something in the program's words that has been understood.
#[derive(Clone, PartialEq, Debug)]
pub struct Say {
    node: Node,
    /// What it is kept under: `player->health as health`.
    pub name: Option<String>,
}

/// What it comes to.
#[derive(Clone, PartialEq, Debug)]
pub enum Said {
    Thing(Thing),
    /// `big`: without a sign, and as wide as 64 bits.
    Number { v: i128, big: bool },
    Float(f64),
    Yes(bool),
    Text(String),
}

/// Where a variable is, in hexed's language.
#[derive(Clone, PartialEq, Debug)]
pub enum Spot {
    At(String),
    /// It has no address, such as one in a register.
    Value(String),
}

#[derive(Clone, PartialEq, Debug)]
enum Node {
    Number(i128),
    Float(f64),
    Text(String),
    Null,
    Name(String),
    Member(Box<Node>, String),
    Index(Box<Node>, Box<Node>),
    Leads(Box<Node>),
    Address(Box<Node>),
    Not(Box<Node>),
    Negate(Box<Node>),
    /// How many it holds.
    Count(Box<Node>),
    Binary(Op, Box<Node>, Box<Node>),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Op {
    Or,
    And,
    Eq,
    Ne,
    Le,
    Ge,
    Lt,
    Gt,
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
const OPS: [(&str, Op, u8); 18] = [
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
    ("|", Op::BitOr, 4),
    ("^", Op::Xor, 5),
    ("&", Op::BitAnd, 6),
    ("+", Op::Add, 8),
    ("-", Op::Sub, 8),
    ("*", Op::Mul, 9),
    ("/", Op::Div, 9),
    ("%", Op::Rem, 9),
];

const MANY: &str = "This is more than one value, name one of its parts";
const WORDS: &str = "A text can only be compared with another one";

// ---------------------------------------------------------------- Reading

struct Parser<'a> {
    text: &'a str,
    at: usize,
    depth: usize,
}

fn part(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

impl Parser<'_> {
    fn rest(&self) -> &str {
        &self.text[self.at..]
    }
    fn space(&mut self) {
        self.at += self.rest().len() - self.rest().trim_start().len();
    }
    fn eat(&mut self, token: &str) -> bool {
        let found = self.rest().starts_with(token);
        if found {
            self.at += token.len();
            self.space();
        }
        found
    }
    fn mistake<T>(&self, n: usize, text: impl Into<String>) -> Result<T, Mistake> {
        Err(Mistake { at: self.at..(self.at + n).min(self.text.len()), text: text.into() })
    }
    fn unexpected<T>(&self) -> Result<T, Mistake> {
        match self.rest().chars().next() {
            None => self.mistake(0, "Something is missing at the end"),
            Some('=') => self.mistake(1, "Compare with ==, a single = does nothing"),
            Some(c) => self.mistake(c.len_utf8(), format!("'{c}' was not expected")),
        }
    }
    fn close(&mut self, token: &str) -> Result<(), Mistake> {
        if self.eat(token) { Ok(()) } else { self.mistake(0, format!("A closing {token} is missing")) }
    }

    fn binary(&mut self, least: u8) -> Result<Node, Mistake> {
        self.depth += 1;
        if self.depth > DEPTH {
            return self.mistake(0, "This is too deeply nested");
        }
        let mut left = self.unary()?;
        while let Some((token, op, level)) = OPS.into_iter().find(|o| self.rest().starts_with(o.0)).filter(|o| o.2 >= least) {
            self.eat(token);
            left = Node::Binary(op, left.into(), self.binary(level + 1)?.into());
        }
        self.depth -= 1;
        Ok(left)
    }

    fn unary(&mut self) -> Result<Node, Mistake> {
        for (token, make) in [("!", Node::Not as fn(Box<Node>) -> Node), ("-", Node::Negate), ("*", Node::Leads), ("&", Node::Address)] {
            if self.eat(token) {
                self.depth += 1;
                if self.depth > DEPTH {
                    return self.mistake(0, "This is too deeply nested");
                }
                let inner = self.unary()?;
                self.depth -= 1;
                return Ok(make(inner.into()));
            }
        }
        let mut node = self.atom()?;
        for _ in 0..DEPTH {
            if self.eat("->") || self.rest().starts_with('.') && self.eat(".") {
                let n = self.rest().find(|c| !part(c)).unwrap_or(self.rest().len());
                let (name, start) = (self.rest()[..n].to_string(), self.at);
                if n == 0 {
                    return self.mistake(0, "The name of a part is missing");
                }
                self.at += n;
                self.space();
                if !self.eat("(") {
                    // Parts of tuples have numbers in Rust.
                    let name = if name.starts_with(|c: char| c.is_ascii_digit()) { format!("__{name}") } else { name };
                    node = Node::Member(node.into(), name);
                    continue;
                }
                node = match &*name {
                    "size" | "len" | "length" => Node::Count(node.into()),
                    "empty" | "is_empty" => Node::Binary(Op::Eq, Node::Count(node.into()).into(), Node::Number(0).into()),
                    _ => return Err(Mistake { at: start..start + n, text: format!("'{name}' cannot be called, as that would run the program") }),
                };
                self.close(")")?;
            } else if self.eat("[") {
                let index = self.binary(0)?;
                self.close("]")?;
                node = Node::Index(node.into(), index.into());
            } else {
                return Ok(node);
            }
        }
        self.mistake(0, "This is too long")
    }

    fn atom(&mut self) -> Result<Node, Mistake> {
        let start = self.at;
        if self.eat("(") {
            let node = self.binary(0)?;
            self.close(")")?;
            return Ok(node);
        }
        if let Some(q) = self.rest().chars().next().filter(|c| matches!(c, '"' | '\'')) {
            let text = self.quoted(q)?;
            let mut all = text.chars();
            return match (q, all.next(), all.next()) {
                ('"', ..) => Ok(Node::Text(text)),
                (_, Some(c), None) => Ok(Node::Number(c as i128)),
                _ => Err(Mistake { at: start..self.at, text: "One letter belongs in single quotes, and a text in double ones".into() }),
            };
        }
        if self.rest().starts_with(|c: char| c.is_ascii_digit()) {
            return self.number();
        }
        // `crate::world::COUNT`
        let mut n = 0;
        loop {
            let rest = &self.rest()[n..];
            n += rest.find(|c| !part(c)).unwrap_or(rest.len());
            if n == 0 || !self.rest()[n..].strip_prefix("::").is_some_and(|r| r.starts_with(part)) {
                break;
            }
            n += 2;
        }
        if n == 0 {
            return self.unexpected();
        }
        let name = self.rest()[..n].to_string();
        self.at += n;
        self.space();
        if self.rest().starts_with('(') {
            return Err(Mistake { at: start..start + n, text: format!("'{name}' cannot be called, as that would run the program") });
        }
        Ok(match &*name {
            "true" => Node::Number(1),
            "false" => Node::Number(0),
            "null" | "nullptr" | "NULL" => Node::Null,
            _ => Node::Name(name),
        })
    }

    fn number(&mut self) -> Result<Node, Mistake> {
        let rest = self.rest();
        let hex = rest.starts_with("0x") || rest.starts_with("0X");
        let mut n = rest.find(|c| !part(c)).unwrap_or(rest.len());
        let float = !hex && rest[n..].starts_with('.') && rest[n + 1..].starts_with(|c: char| c.is_ascii_digit());
        if float {
            n += 1 + rest[n + 1..].find(|c| !part(c)).unwrap_or(rest.len() - n - 1);
        }
        let word = rest[..n].replace('_', "").to_ascii_lowercase();
        let made = if hex {
            // What says how wide it is has no meaning here.
            let digits = word[2..].trim_end_matches(['u', 'l']);
            u64::from_str_radix(digits, 16).ok().map(|v| Node::Number(v as i128))
        } else {
            let end = word.find(|c: char| !c.is_ascii_digit() && c != '.').unwrap_or(word.len());
            match &word[end..] {
                "" | "u" | "l" | "ul" | "ll" | "ull" | "u8" | "u16" | "u32" | "u64" | "usize" | "i8" | "i16" | "i32" | "i64" | "isize" if !float => word[..end].parse::<u64>().ok().map(|v| Node::Number(v as i128)),
                "" | "f" | "f32" | "f64" => word[..end].parse().ok().map(Node::Float),
                _ => None,
            }
        };
        match made {
            Some(node) => {
                self.at += n;
                self.space();
                Ok(node)
            }
            None => self.mistake(n, "This is not a number. They are decimal here, write 0x1F for hexadecimal"),
        }
    }

    fn quoted(&mut self, q: char) -> Result<String, Mistake> {
        let mut out = String::new();
        let rest = self.rest();
        let mut chars = rest.char_indices().skip(1);
        while let Some((i, c)) = chars.next() {
            match c {
                c if c == q => {
                    self.at += i + 1;
                    self.space();
                    return Ok(out);
                }
                '\\' => out.push(match chars.next().map(|c| c.1) {
                    Some('n') => '\n',
                    Some('r') => '\r',
                    Some('t') => '\t',
                    Some('0') => '\0',
                    Some(c) => c,
                    None => break,
                }),
                c => out.push(c),
            }
        }
        self.mistake(rest.len(), format!("A closing {q} is missing"))
    }
}

impl Say {
    pub fn parse(text: &str) -> Result<Say, Mistake> {
        let mut p = Parser { text, at: 0, depth: 0 };
        p.space();
        if p.rest().is_empty() {
            return p.mistake(0, "There is nothing to read here");
        }
        let node = p.binary(0)?;
        let mut name = None;
        if p.rest().strip_prefix("as").is_some_and(|r| r.starts_with(char::is_whitespace)) {
            p.eat("as");
            name = Some(p.rest().trim_end().to_string()).filter(|n| !n.is_empty() && n.chars().all(part));
            if name.is_some() {
                p.at = text.len();
            }
        }
        if p.rest().is_empty() { Ok(Say { node, name }) } else { p.unexpected() }
    }

    /// The same with names spelled out that are found in something else: `balance` as the names on the
    /// way of `this->balance`.
    pub fn spelled(self, way: &dyn Fn(&str) -> Option<Vec<String>>) -> Say {
        Say { node: self.node.spelled(way), ..self }
    }
}

impl Node {
    fn spelled(self, way: &dyn Fn(&str) -> Option<Vec<String>>) -> Node {
        let one = |n: Box<Node>| Box::new(n.spelled(way));
        match self {
            Node::Name(n) => match way(&n).map(Vec::into_iter) {
                Some(mut way) => {
                    let first = Node::Name(way.next().unwrap_or(n));
                    way.fold(first, |of, n| Node::Member(of.into(), n))
                }
                None => Node::Name(n),
            },
            Node::Member(a, n) => Node::Member(one(a), n),
            Node::Index(a, b) => Node::Index(one(a), one(b)),
            Node::Leads(a) => Node::Leads(one(a)),
            Node::Address(a) => Node::Address(one(a)),
            Node::Not(a) => Node::Not(one(a)),
            Node::Negate(a) => Node::Negate(one(a)),
            Node::Count(a) => Node::Count(one(a)),
            Node::Binary(op, a, b) => Node::Binary(op, one(a), one(b)),
            n => n,
        }
    }

    /// Whether it is a number that somebody wrote down.
    fn written(&self) -> bool {
        match self {
            Node::Number(_) => true,
            Node::Negate(a) => a.written(),
            Node::Binary(op, a, b) => !matches!(op, Op::And | Op::Or) && !compares(*op) && a.written() && b.written(),
            _ => false,
        }
    }
}

// ---------------------------------------------------------------- Calculating

/// A whole number, and whether it is one without a sign that fills 64 bits.
type Whole = (i128, bool);

fn wrap(v: i128, big: bool) -> Whole {
    (if big { v as u64 as i128 } else { v as i64 as i128 }, big)
}

/// As the engine does it: with 64 bits, without a sign if one side has none.
fn calculate(op: Op, a: Whole, b: Whole) -> Result<Whole, String> {
    let big = a.1 || b.1;
    let (x, y) = (wrap(a.0, big).0, wrap(b.0, big).0);
    const ZERO: &str = "This divides by zero";
    let shift = u32::try_from(y).ok().filter(|n| *n < 64);
    Ok(wrap(
        match op {
            Op::Add => x + y,
            Op::Sub => x - y,
            Op::Mul => x.wrapping_mul(y),
            Op::Div => x.checked_div(y).ok_or(ZERO)?,
            Op::Rem => x.checked_rem(y).ok_or(ZERO)?,
            Op::BitAnd => x & y,
            Op::BitOr => x | y,
            Op::Xor => x ^ y,
            Op::Shl => shift.map_or(0, |n| x << n),
            _ => shift.map_or(0, |n| x >> n),
        },
        big,
    ))
}

fn compares(op: Op) -> bool {
    matches!(op, Op::Eq | Op::Ne | Op::Le | Op::Ge | Op::Lt | Op::Gt)
}

fn ordered(op: Op, o: std::cmp::Ordering) -> bool {
    match op {
        Op::Eq => o.is_eq(),
        Op::Ne => o.is_ne(),
        Op::Le => o.is_le(),
        Op::Ge => o.is_ge(),
        Op::Lt => o.is_lt(),
        _ => o.is_gt(),
    }
}

/// How a number of the program is compared with one that is written out. That can stand for its bits:
/// 0x80004005 for an HRESULT below zero, and -1 for a DWORD of 0xFFFFFFFF. Returns whether the number of
/// the program then goes without its sign, and the other one.
fn against(op: Op, written: i128, bits: u32, signed: bool) -> (bool, i128) {
    let top = 1i128 << (bits - 1);
    if signed && (top..2 * top).contains(&written) {
        (true, written)
    } else if !signed && (-top..0).contains(&written) && matches!(op, Op::Eq | Op::Ne) {
        (false, written + 2 * top)
    } else {
        (false, written)
    }
}

/// The number behind the name of an enumerator, such as `Mood::Angry`. `beside` is what it is compared
/// with, which says what `Angry` alone means.
fn enumerator(h: &Holds, name: &str, beside: Option<&Type>) -> Option<i128> {
    let (of, name) = name.rsplit_once("::").map_or((None, name), |(of, n)| (Some(of), n));
    let value = |ty: &str| {
        let def = h.types.get(ty)?;
        let Kind::Enum { values, .. } = &def.kind else { return None };
        values.iter().find(|v| *v.0 == *name).map(|v| h.extended(&Type::Named(def.name.clone()), v.1, def.size * 8))
    };
    let beside = beside.and_then(|t| if let Type::Named(n) = h.types.strip(t) { Some(n) } else { None });
    if let Some(v) = beside.filter(|b| of.is_none_or(|of| ends(b, of))).and_then(|b| value(b)) {
        return Some(v);
    }
    let all = h.types.libs.iter().flat_map(|l| &l.defs).filter(|d| matches!(d.kind, Kind::Enum { .. }));
    all.filter(|d| of.is_some_and(|of| ends(&d.name, of))).find_map(|d| value(&d.name))
}

/// Whether `full` is `name`, or that in some space of names.
fn ends(full: &str, name: &str) -> bool {
    full.strip_suffix(name.strip_prefix("crate::").unwrap_or(name)).is_some_and(|s| s.is_empty() || s.ends_with("::"))
}

fn unknown(name: &str) -> String {
    format!("There is no variable '{name}' here")
}

/// What is known of a name: nothing, or why it has no value.
pub type Known<T> = Result<Option<T>, String>;

/// Something that is read at once.
struct Now<'a> {
    h: Holds<'a>,
    names: &'a dyn Fn(&str) -> Known<Thing>,
}

impl Said {
    /// On one line, as `Holds::line` has it.
    pub fn line(&self, h: &Holds) -> Option<String> {
        Some(match self {
            Said::Thing(t) => return h.line(t),
            Said::Number { v, .. } => v.to_string(),
            Said::Float(v) => v.to_string(),
            Said::Yes(v) => v.to_string(),
            Said::Text(t) => format!("\"{t}\""),
        })
    }

    /// The number that it is, as it is written in the language of the source. A yes or no is none.
    pub fn number(&self, h: &Holds) -> Option<String> {
        let ty = if let Said::Thing(t) = self { Some(h.types.strip(&t.ty)) } else { None };
        match Now::plain(h, self.clone()).ok()? {
            _ if matches!(ty, Some(Type::Prim(Prim::Bool(_)))) => None,
            Said::Number { v, .. } if matches!(ty, Some(Type::Pointer(_))) => Some(format!("0x{v:X}")),
            Said::Number { v, .. } => Some(v.to_string()),
            Said::Float(v) => Some(v.to_string()),
            _ => None,
        }
    }

    /// Whether it counts as yes.
    pub fn truth(&self, h: &Holds) -> Result<bool, String> {
        Ok(match Now::plain(h, self.clone())? {
            Said::Number { v, .. } => v != 0,
            Said::Float(v) => v != 0.0,
            Said::Yes(v) => v,
            Said::Text(_) | Said::Thing(_) => return Err(WORDS.into()),
        })
    }
}

impl Now<'_> {
    /// Something of the program as a number or a text, if it is one.
    fn plain(h: &Holds, v: Said) -> Result<Said, String> {
        let Said::Thing(t) = v else { return Ok(v) };
        const UNREAD: &str = "This cannot be read";
        let ty = h.types.strip(&t.ty);
        Ok(match ty {
            Type::Prim(Prim::Float(4)) => Said::Float(f32::from_bits(h.raw(&t).ok_or(UNREAD)? as u32) as f64),
            Type::Prim(Prim::Float(_)) => Said::Float(f64::from_bits(h.raw(&t).ok_or(UNREAD)?)),
            Type::Prim(Prim::Void | Prim::Guid) => return Err(MANY.into()),
            Type::Prim(_) | Type::Pointer(_) => Said::Number { v: h.number(&t).ok_or(UNREAD)?, big: big(h, ty) },
            Type::Named(n) if h.types.get(n).is_some_and(|d| matches!(d.kind, Kind::Enum { .. })) => Said::Number { v: h.number(&t).ok_or(UNREAD)?, big: false },
            _ => match (h.pointer(&t), h.inside(&t)) {
                (Some(p), _) => Said::Number { v: p as i128, big: true },
                (_, Some(inner)) => return Self::plain(h, Said::Thing(inner)),
                _ => return Err(MANY.into()),
            },
        })
    }

    fn whole(&self, v: Said) -> Result<Whole, String> {
        match Self::plain(&self.h, v)? {
            Said::Number { v, big } => Ok((v, big)),
            Said::Yes(v) => Ok((v as i128, false)),
            Said::Float(_) => Err("This needs a whole number".into()),
            Said::Text(_) | Said::Thing(_) => Err("A text cannot be calculated with".into()),
        }
    }

    fn thing(&self, n: &Node) -> Result<Thing, String> {
        match self.value(n)? {
            Said::Thing(t) => Ok(t),
            _ => Err("This is a value of its own and has no parts".into()),
        }
    }

    fn member(&self, mut t: Thing, name: &str) -> Result<Thing, String> {
        for _ in 0..8 {
            if let Some(m) = self.h.member(&t, name) {
                return Ok(m);
            }
            t = match self.h.inside(&t) {
                Some(inner) => inner,
                None if self.h.pointer(&t) == Some(0) => return Err("This leads nowhere, it is null".into()),
                None => break,
            };
        }
        Err(format!("It has no part '{name}'"))
    }

    fn value(&self, n: &Node) -> Result<Said, String> {
        Ok(match n {
            Node::Number(v) => Said::Number { v: *v, big: *v > i64::MAX as i128 },
            Node::Null => Said::Number { v: 0, big: false },
            Node::Float(v) => Said::Float(*v),
            Node::Text(t) => Said::Text(t.clone()),
            Node::Name(name) => match (self.names)(name)? {
                Some(t) => Said::Thing(t),
                None => enumerator(&self.h, name, None).map(|v| Said::Number { v, big: false }).ok_or_else(|| unknown(name))?,
            },
            Node::Member(of, name) => Said::Thing(self.member(self.thing(of)?, name)?),
            Node::Index(of, i) => {
                let (of, i) = (self.thing(of)?, self.whole(self.value(i)?)?.0);
                Said::Thing(self.h.index(&of, i).ok_or_else(|| format!("It has nothing at {i}"))?)
            }
            Node::Leads(of) => Said::Thing(self.h.inside(&self.thing(of)?).ok_or("This leads nowhere")?),
            Node::Address(of) => Said::Number { v: self.thing(of)?.at.ok_or("This is in a register and has no address")? as i128, big: true },
            Node::Not(x) => Said::Yes(!self.value(x)?.truth(&self.h)?),
            Node::Negate(x) => match Self::plain(&self.h, self.value(x)?)? {
                Said::Float(v) => Said::Float(-v),
                v => number(calculate(Op::Sub, (0, false), self.whole(v)?)?),
            },
            Node::Count(of) => {
                let mut t = self.thing(of)?;
                while let Some(inner) = self.h.count(&t).is_none().then(|| self.h.inside(&t)).flatten() {
                    t = inner;
                }
                Said::Number { v: self.h.count(&t).ok_or("Nobody knows how many this holds")? as i128, big: true }
            }
            Node::Binary(Op::And, a, b) => Said::Yes(self.value(a)?.truth(&self.h)? && self.value(b)?.truth(&self.h)?),
            Node::Binary(Op::Or, a, b) => Said::Yes(self.value(a)?.truth(&self.h)? || self.value(b)?.truth(&self.h)?),
            Node::Binary(op, a, b) => {
                let (x, y) = (self.beside(a, b)?, self.beside(b, a)?);
                // One text, or both.
                let words = |v: &Said| match v {
                    Said::Text(t) => Some((t.clone(), false)),
                    Said::Thing(t) => self.h.text(t),
                    _ => None,
                };
                let literal = [&x, &y].iter().any(|v| matches!(v, Said::Text(_)));
                let texts = [&x, &y].iter().all(|v| matches!(v, Said::Text(_)) || matches!(v, Said::Thing(t) if self.h.count(t).is_some()));
                if literal || texts {
                    if !matches!(op, Op::Eq | Op::Ne) {
                        return Err(if compares(*op) { "Texts can only be equal or not".into() } else { "A text cannot be calculated with".into() });
                    }
                    // A pointer to no text is not equal to one.
                    if literal && [&x, &y].iter().any(|v| matches!(v, Said::Thing(t) if self.h.pointer(t) == Some(0))) {
                        return Ok(Said::Yes(*op == Op::Ne));
                    }
                    let ((a, more), (b, even)) = (words(&x).ok_or(WORDS)?, words(&y).ok_or(WORDS)?);
                    if a.chars().count().min(b.chars().count()) > LONGEST && literal || more && even {
                        return Err("This text is too long to be compared".into());
                    }
                    return Ok(Said::Yes((a == b && more == even) == (*op == Op::Eq)));
                }
                let of = |v: &Said, other: &Node| if let Said::Thing(t) = v { self.h.width(&t.ty, t.bits).filter(|_| other.written()).map(|n| (n, self.h.signed(&t.ty))) } else { None };
                let (of_x, of_y) = (of(&x, b), of(&y, a));
                let (x, y) = (Self::plain(&self.h, x)?, Self::plain(&self.h, y)?);
                if matches!(x, Said::Float(_)) || matches!(y, Said::Float(_)) {
                    let float = |v: &Said| match v {
                        Said::Float(v) => *v,
                        Said::Number { v, .. } => *v as f64,
                        Said::Yes(v) => *v as u8 as f64,
                        Said::Text(_) | Said::Thing(_) => f64::NAN,
                    };
                    let (a, b) = (float(&x), float(&y));
                    return Ok(match op {
                        Op::Add => Said::Float(a + b),
                        Op::Sub => Said::Float(a - b),
                        Op::Mul => Said::Float(a * b),
                        Op::Div => Said::Float(a / b),
                        Op::Rem => Said::Float(a % b),
                        op if compares(*op) => Said::Yes(a.partial_cmp(&b).map_or(*op == Op::Ne, |o| ordered(*op, o))),
                        _ => return Err("This needs whole numbers".into()),
                    });
                }
                let (a, b) = (self.whole(x)?, self.whole(y)?);
                if !compares(*op) {
                    return Ok(number(calculate(*op, a, b)?));
                }
                let meant = |v: i128, written: i128, (bits, signed)| match against(*op, written, bits, signed) {
                    (true, w) => (v & ((1 << bits) - 1), w),
                    (false, w) => (v, w),
                };
                let (a, b) = match (of_x, of_y) {
                    (Some(of), _) => meant(a.0, b.0, of),
                    (_, Some(of)) => {
                        let (b, a) = meant(b.0, a.0, of);
                        (a, b)
                    }
                    _ => (a.0, b.0),
                };
                Said::Yes(ordered(*op, a.cmp(&b)))
            }
        })
    }

    /// One side of a comparison. The name of an enumerator can be short beside something of its type.
    fn beside(&self, n: &Node, other: &Node) -> Result<Said, String> {
        let v = self.value(n);
        if let (Err(_), Node::Name(name)) = (&v, n)
            && let Ok(Said::Thing(t)) = self.value(other)
            && let Some(v) = enumerator(&self.h, name, Some(&t.ty))
        {
            return Ok(Said::Number { v, big: false });
        }
        v
    }
}

fn number((v, big): Whole) -> Said {
    Said::Number { v, big }
}

fn big(h: &Holds, ty: &Type) -> bool {
    !h.signed(ty) && h.types.size_of(ty) == 8 || matches!(ty, Type::Pointer(_))
}

// ---------------------------------------------------------------- Asking the engine

/// Written in hexed's language.
enum Low {
    /// 64 bits. `known` is a constant, `plain` one that is never below zero.
    Number { text: String, big: bool, plain: bool, known: Option<i128> },
    /// Something in memory at an address.
    Place { at: String, ty: Type, bits: Option<(u8, u8)> },
    /// Something without an address.
    Value { text: String, ty: Type },
    Text(String),
}

/// What sets apart numbers below zero.
const TOP: &str = "0x8000000000000000";

struct Later<'a> {
    h: Holds<'a>,
    names: &'a dyn Fn(&str) -> Known<(Type, Spot)>,
}

fn plus(at: &str, by: u64) -> String {
    if by == 0 { at.into() } else { format!("({at} + 0x{by:X})") }
}

fn read(at: &str, size: u64) -> Result<String, String> {
    let word = match size {
        1 => "byte",
        2 => "word",
        4 => "dword",
        8 => "qword",
        _ => return Err(MANY.into()),
    };
    Ok(format!("{word} [{at}]"))
}

fn constant((v, big): Whole) -> Low {
    Low::Number { text: format!("0x{:X}", v as u64), big, plain: v >= 0, known: Some(v) }
}

/// So many bits of a number.
fn masked(text: String, bits: u32) -> String {
    if bits < 64 { format!("({text} & 0x{:X})", (1u64 << bits) - 1) } else { text }
}

fn yes(text: String) -> Low {
    Low::Number { text: format!("({text})"), big: false, plain: true, known: None }
}

impl Later<'_> {
    fn spot((ty, spot): (Type, Spot)) -> Low {
        match spot {
            Spot::At(at) => Low::Place { at, ty, bits: None },
            Spot::Value(text) => Low::Value { text, ty },
        }
    }

    /// Where a member of something at `at` is, and its type.
    fn way(&self, at: &str, ty: &Type, way: &str) -> Option<(String, Type)> {
        // At zero, the address of a member is how far it is from the start.
        let t = self.h.way(&Thing::at(ty.clone(), 0), way)?;
        Some((plus(at, t.at?), t.ty))
    }

    fn word(&self, at: &str, ty: &Type, way: &str) -> Option<String> {
        let (at, ty) = self.way(at, ty, way)?;
        read(&at, self.h.types.size_of(&ty)).ok()
    }

    /// The number in `text`, which has the size and sign of a type.
    fn number(&self, text: String, ty: &Type, bits: Option<(u8, u8)>) -> Result<Low, String> {
        let ty = self.h.types.strip(ty);
        match ty {
            Type::Prim(Prim::Float(_)) => return Err("The debugger cannot ask about numbers with a decimal point yet".into()),
            Type::Prim(Prim::Void | Prim::Guid) | Type::Array(..) | Type::Function => return Err(MANY.into()),
            _ => {}
        }
        let mut text = text;
        let mut width = self.h.types.size_of(ty) as u32 * 8;
        if let Some((from, n)) = bits {
            text = format!("({text} >> 0x{from:X} & 0x{:X})", if n >= 64 { u64::MAX } else { (1u64 << n) - 1 });
            width = n as u32;
        }
        let signed = self.h.signed(ty);
        if signed && (1..64).contains(&width) {
            let top = 1u64 << (width - 1);
            text = format!("(({text} ^ 0x{top:X}) - 0x{top:X})");
        }
        let big = !signed && width == 64;
        Ok(Low::Number { text, big, plain: !signed, known: None })
    }

    /// Something as a number: `(text, big, plain, known)`.
    fn whole(&self, v: Low) -> Result<(String, bool, bool, Option<i128>), String> {
        let v = match v {
            Low::Place { at, ty, bits } => {
                let (at, ty) = match self.pointer(&at, &ty) {
                    Some((at, ty)) => (at, ty),
                    None => (at, ty),
                };
                let own = matches!(self.h.types.strip(&ty), Type::Named(n) if self.h.types.get(n).is_none_or(|d| !matches!(d.kind, Kind::Enum { .. })));
                if own {
                    return Err(match self.h.inside(&Thing::at(ty, 0)) {
                        Some(_) => "What this holds can be shown, but the debugger cannot ask about it yet".into(),
                        None => MANY.into(),
                    });
                }
                self.number(read(&at, self.h.types.size_of(&ty))?, &ty, bits)?
            }
            Low::Value { text, ty } => self.number(text, &ty, None)?,
            v => v,
        };
        match v {
            Low::Number { text, big, plain, known } => Ok((text, big, plain, known)),
            _ => Err("A text cannot be calculated with".into()),
        }
    }

    /// Where the address in a pointer of the library lies, with its type as a plain pointer.
    fn pointer(&self, at: &str, ty: &Type) -> Option<(String, Type)> {
        let Type::Named(n) = self.h.types.strip(ty) else { return None };
        let way = [("std::unique_ptr<", "_Mypair._Myval2"), ("std::shared_ptr<", "_Ptr"), ("std::weak_ptr<", "_Ptr")];
        let way = way.iter().find(|w| n.starts_with(w.0))?.1;
        self.way(at, ty, way).filter(|x| matches!(self.h.types.strip(&x.1), Type::Pointer(_)))
    }

    /// What a pointer leads to.
    fn through(&self, v: &Low) -> Option<Low> {
        let (text, ty) = match v {
            Low::Place { at, ty, .. } => {
                // `Rc` leads to what it holds with two counts before it.
                if matches!(self.h.types.strip(ty), Type::Named(n) if n.starts_with("alloc::rc::Rc<") || n.starts_with("alloc::sync::Arc<")) {
                    let (at, ty) = self.way(at, ty, "ptr.pointer")?;
                    let Type::Pointer(inner) = self.h.types.strip(&ty) else { return None };
                    let start = format!("[{at}]");
                    let (at, ty) = self.way(&start, inner, "value").or_else(|| self.way(&start, inner, "data"))?;
                    return Some(Low::Place { at, ty, bits: None });
                }
                let (at, ty) = self.pointer(at, ty).unwrap_or((at.clone(), ty.clone()));
                (format!("[{at}]"), ty)
            }
            Low::Value { text, ty } => (text.clone(), ty.clone()),
            _ => return None,
        };
        let Type::Pointer(to) = self.h.types.strip(&ty) else { return None };
        Some(Low::Place { at: text, ty: (**to).clone(), bits: None })
    }

    fn member(&self, mut v: Low, name: &str) -> Result<Low, String> {
        for _ in 0..8 {
            if let Low::Place { at, ty, .. } = &v
                && let Some(m) = self.h.member(&Thing::at(ty.clone(), 0), name)
            {
                return Ok(Low::Place { at: plus(at, m.at.unwrap_or(0)), ty: m.ty, bits: m.bits });
            }
            v = match self.through(&v) {
                Some(v) => v,
                None => break,
            };
        }
        Err(match v {
            Low::Value { .. } => "This is kept in a register, and the debugger cannot ask for a part of it".into(),
            _ => format!("It has no part '{name}'"),
        })
    }

    /// Where the elements begin that lie one after the other, and their type.
    fn elements(&self, v: &Low) -> Option<(String, Type)> {
        let Low::Place { at, ty, .. } = v else { return None };
        match self.h.types.strip(ty) {
            Type::Array(each, _) => return Some((at.clone(), (**each).clone())),
            Type::Named(n) if n.starts_with("alloc::vec::Vec<") => {
                let each = self.h.named(argument(n, 0)?)?;
                let first = ["buf.inner.ptr.pointer.pointer", "buf.inner.ptr.pointer", "buf.ptr.pointer.pointer"].iter().find_map(|w| self.word(at, ty, w))?;
                return Some((first, each));
            }
            _ => {}
        }
        if let Some((at, ty)) = self.way(at, ty, "_Elems") {
            return self.elements(&Low::Place { at, ty, bits: None });
        }
        let (at, ty) = self.way(at, ty, "_Mypair._Myval2._Myfirst").or_else(|| self.way(at, ty, "data_ptr"))?;
        let Type::Pointer(each) = self.h.types.strip(&ty) else { return None };
        Some((format!("[{at}]"), (**each).clone()))
    }

    fn count(&self, mut v: Low) -> Result<Low, String> {
        const WAYS: [&str; 9] = ["_Mysize", "_Mypair._Myval2._Mysize", "_Mypair._Myval2._Myval2._Mysize", "_List._Mypair._Myval2._Mysize", "len", "length", "vec.len", "base.table.table.items", "base.map.table.table.items"];
        for _ in 0..8 {
            if let Low::Place { at, ty, .. } = &v {
                if let Type::Array(_, n) = self.h.types.strip(ty) {
                    return Ok(constant((*n as i128, true)));
                }
                let own = matches!(self.h.types.strip(ty), Type::Named(n) if ["std::", "alloc::", "&"].iter().any(|p| n.starts_with(p)));
                if let Some(text) = WAYS.iter().filter(|_| own).find_map(|w| self.word(at, ty, w)) {
                    return Ok(Low::Number { text, big: true, plain: true, known: None });
                }
                if let (Some(last), Some((first, each))) = (self.word(at, ty, "_Mypair._Myval2._Mylast"), self.elements(&v)) {
                    return Ok(Low::Number { text: format!("(({last} - {first}) / 0x{:X})", self.h.types.size_of(&each).max(1)), big: true, plain: true, known: None });
                }
                if let Some((at, ty)) = self.way(at, ty, "_Elems") {
                    v = Low::Place { at, ty, bits: None };
                    continue;
                }
            }
            v = self.through(&v).ok_or("Nobody knows how many this holds")?;
        }
        Err("Nobody knows how many this holds".into())
    }

    /// Whether the bytes at an address are these.
    fn same(at: &str, bytes: &[u8]) -> Vec<String> {
        let mut out = vec![];
        let mut from = 0;
        while from < bytes.len() {
            let size = [8, 4, 2, 1].into_iter().find(|n| from + n <= bytes.len()).unwrap();
            let v = bytes[from..from + size].iter().rev().fold(0u64, |v, b| v << 8 | *b as u64);
            out.push(format!("{} == 0x{v:X}", read(&plus(at, from as u64), size as u64).unwrap()));
            from += size;
        }
        out
    }

    /// Whether something is this very text.
    fn is(&self, v: &Low, text: &str) -> Result<String, String> {
        if text.chars().count() > LONGEST {
            return Err("This text is too long to be compared".into());
        }
        let bytes = |unit: u64| -> Vec<u8> {
            match unit {
                1 => text.bytes().collect(),
                2 => text.encode_utf16().flat_map(u16::to_le_bytes).collect(),
                _ => text.chars().flat_map(|c| (c as u32).to_le_bytes()).collect(),
            }
        };
        let letter = |ty: &Type| if let Type::Pointer(t) | Type::Array(t, _) = self.h.types.strip(ty) { Some(self.h.types.size_of(t)).filter(|n| matches!(n, 1 | 2 | 4)) } else { None };
        let and = |mut all: Vec<String>, more: Vec<String>| {
            all.extend(more);
            all.join(" && ")
        };
        if let Low::Place { at, ty, .. } = v {
            if let (Some(len), Some((small, buffer)), Some((large, _)), Some(room)) = (self.word(at, ty, "_Mypair._Myval2._Mysize"), self.way(at, ty, "_Mypair._Myval2._Bx._Buf"), self.way(at, ty, "_Mypair._Myval2._Bx._Ptr"), self.word(at, ty, "_Mypair._Myval2._Myres")) {
                let (Some(unit), Type::Array(_, n)) = (letter(&buffer), self.h.types.strip(&buffer)) else { return Err(WORDS.into()) };
                let b = bytes(unit);
                let len = format!("{len} == 0x{:X}", b.len() as u64 / unit);
                if b.is_empty() {
                    return Ok(len);
                }
                // Short ones are kept inside of the string itself.
                let (small, large) = (Self::same(&small, &b).join(" && "), Self::same(&format!("[{large}]"), &b).join(" && "));
                return Ok(format!("{len} && ({room} < 0x{n:X} && {small} || {room} >= 0x{n:X} && {large})"));
            }
            for (start, len) in TEXTS {
                if let (Some((start, to)), Some(len)) = (self.way(at, ty, start), self.word(at, ty, len)) {
                    let unit = letter(&to).ok_or(WORDS)?;
                    let b = bytes(unit);
                    return Ok(and(vec![format!("{len} == 0x{:X}", b.len() as u64 / unit)], Self::same(&format!("[{start}]"), &b)));
                }
            }
        }
        // Up to the zero at the end, one letter after the other, as nobody knows what lies behind it.
        let (start, ty, first) = match v {
            Low::Place { at, ty, .. } if matches!(self.h.types.strip(ty), Type::Array(..)) => (at.clone(), ty.clone(), vec![]),
            Low::Place { at, ty, .. } => (format!("[{at}]"), ty.clone(), vec![format!("[{at}] != 0")]),
            Low::Value { text, ty } => (text.clone(), ty.clone(), vec![format!("{text} != 0")]),
            _ => return Err(WORDS.into()),
        };
        let of = if let Type::Pointer(t) | Type::Array(t, _) = self.h.types.strip(&ty) { self.h.types.strip(t).clone() } else { return Err(WORDS.into()) };
        let Type::Prim(Prim::Char(unit)) = of else { return Err(WORDS.into()) };
        let unit = unit as u64;
        let mut b = bytes(unit);
        // An array can be full, and then has no zero.
        let whole = matches!(self.h.types.strip(&ty), Type::Array(_, n) if b.len() as u64 / unit == *n as u64);
        b.extend(std::iter::repeat_n(0, if whole { 0 } else { unit as usize }));
        if matches!(self.h.types.strip(&ty), Type::Array(_, n) if b.len() as u64 / unit > *n as u64) {
            return Ok("0 == 1".into());
        }
        let letters = b.chunks(unit as usize).enumerate().flat_map(|(i, c)| Self::same(&plus(&start, i as u64 * unit), c)).collect();
        Ok(and(first, letters))
    }

    /// Where the letters of a text begin, how many there are if something says so, and their size.
    fn letters(&self, v: &Low) -> Option<(String, Option<String>, u8)> {
        let unit = |ty: &Type| if let Type::Prim(Prim::Char(n)) = self.h.types.strip(ty) { Some(*n) } else { None };
        let of = |ty: &Type| if let Type::Pointer(t) | Type::Array(t, _) = self.h.types.strip(ty) { Some((**t).clone()) } else { None };
        let (at, ty) = match v {
            Low::Place { at, ty, .. } => (at, ty),
            Low::Value { text, ty } => return Some((text.clone(), None, unit(&of(ty)?)?)),
            _ => return None,
        };
        if let Type::Array(each, n) = self.h.types.strip(ty) {
            return Some((at.clone(), Some(format!("0x{n:X}")), unit(each)?));
        }
        let word = |way: &str| self.word(at, ty, way);
        if let (Some(len), Some((small, buffer)), Some(large), Some(room)) = (word("_Mypair._Myval2._Mysize"), self.way(at, ty, "_Mypair._Myval2._Bx._Buf"), word("_Mypair._Myval2._Bx._Ptr"), word("_Mypair._Myval2._Myres")) {
            let Type::Array(each, n) = self.h.types.strip(&buffer) else { return None };
            return Some((format!("({small} * ({room} < 0x{n:X}) + {large} * ({room} >= 0x{n:X}))"), Some(len), unit(each)?));
        }
        for (start, len) in TEXTS {
            if let (Some((start, to)), Some(len)) = (self.way(at, ty, start), word(len)) {
                // Those of Rust are numbers of one byte.
                return Some((format!("[{start}]"), Some(len), self.h.types.size_of(&of(&to)?) as u8));
            }
        }
        Some((format!("[{at}]"), None, unit(&of(ty)?)?))
    }

    /// The question for a line of the log, and what its answer stands for.
    fn told(&self, n: &Node) -> Result<(String, How), String> {
        let v = self.value(n)?;
        if let Some((start, long, unit)) = self.letters(&v) {
            let long = long.map(|l| Ask::parse(&l, self.h.types.ptr() as u32 * 8)).transpose().map_err(|e| e.text)?;
            return Ok((start, How::Letters(unit, long)));
        }
        let ty = match &v {
            Low::Place { at, ty, .. } => Some(self.pointer(at, ty).map_or_else(|| ty.clone(), |p| p.1)),
            Low::Value { ty, .. } => Some(ty.clone()),
            _ => None,
        };
        if let (Low::Place { at, .. }, Some(Type::Prim(Prim::Float(size)))) = (&v, ty.as_ref().map(|t| self.h.types.strip(t))) {
            return Ok((read(at, *size as u64)?, How::Float(*size)));
        }
        let (text, big, ..) = self.whole(v)?;
        let plain = if big { How::Unsigned } else { How::Signed };
        let text = if matches!(ty.as_ref().map(|t| self.h.types.strip(t)), Some(Type::Prim(Prim::Char(1)))) { masked(text, 8) } else { text };
        Ok((text, match ty.as_ref().map(|t| self.h.types.strip(t)) {
            Some(Type::Prim(Prim::Bool(_))) => How::Yes,
            Some(Type::Prim(Prim::Char(_))) => How::Letter,
            Some(Type::Pointer(_)) => How::Address,
            Some(ty @ Type::Named(n)) => match self.h.types.get(n).map(|d| (&d.kind, d.size * 8)) {
                Some((Kind::Enum { values, .. }, bits)) => How::Names(values.iter().map(|v| (v.0.clone(), self.h.extended(ty, v.1, bits) as u64)).collect()),
                _ => plain,
            },
            None if matches!(n, Node::Not(_)) || matches!(n, Node::Binary(op, ..) if compares(*op) || matches!(op, Op::And | Op::Or)) => How::Yes,
            None if matches!(n, Node::Address(_)) => How::Address,
            _ => plain,
        }))
    }

    fn truth(&self, n: &Node) -> Result<String, String> {
        match self.value(n)? {
            Low::Text(_) => Err(WORDS.into()),
            v => Ok(self.whole(v)?.0),
        }
    }

    fn value(&self, n: &Node) -> Result<Low, String> {
        Ok(match n {
            Node::Number(v) => constant((*v, *v > i64::MAX as i128)),
            Node::Null => constant((0, false)),
            Node::Float(_) => return Err("The debugger cannot ask about numbers with a decimal point yet".into()),
            Node::Text(t) => Low::Text(t.clone()),
            Node::Name(name) => match (self.names)(name)? {
                Some(at) => Self::spot(at),
                None => constant((enumerator(&self.h, name, None).ok_or_else(|| unknown(name))?, false)),
            },
            Node::Member(of, name) => self.member(self.value(of)?, name)?,
            Node::Index(of, i) => {
                let (mut of, (i, _, _, known)) = (self.value(of)?, self.whole(self.value(i)?)?);
                for _ in 0..8 {
                    let found = self.elements(&of).or_else(|| match self.through(&of) {
                        Some(Low::Place { at, ty, .. }) if !matches!(self.h.types.strip(&ty), Type::Named(n) if n.starts_with("std::") || n.starts_with("alloc::")) => Some((at, ty)),
                        _ => None,
                    });
                    if let Some((first, each)) = found {
                        let size = self.h.types.size_of(&each);
                        let at = match known {
                            Some(v) if v >= 0 => plus(&first, (v as u64).wrapping_mul(size)),
                            _ => format!("({first} + {i} * 0x{size:X})"),
                        };
                        return Ok(Low::Place { at, ty: each, bits: None });
                    }
                    of = match self.through(&of) {
                        Some(v) => v,
                        None => break,
                    };
                }
                return Err("Only the elements of an array or a vector can be asked for by their number".into());
            }
            Node::Leads(of) => self.through(&self.value(of)?).ok_or("This leads nowhere")?,
            Node::Address(of) => match self.value(of)? {
                Low::Place { at, .. } => Low::Number { text: at, big: true, plain: true, known: None },
                _ => return Err("This has no address".into()),
            },
            Node::Not(x) => yes(format!("!({})", self.truth(x)?)),
            Node::Negate(x) => self.arithmetic(Op::Sub, constant((0, false)), self.value(x)?)?,
            Node::Count(of) => self.count(self.value(of)?)?,
            Node::Binary(op @ (Op::And | Op::Or), a, b) => yes(format!("({}) {} ({})", self.truth(a)?, if *op == Op::And { "&&" } else { "||" }, self.truth(b)?)),
            Node::Binary(op, a, b) => {
                let (x, y) = (self.beside(a, b)?, self.beside(b, a)?);
                match (x, y) {
                    (Low::Text(a), Low::Text(b)) if matches!(op, Op::Eq | Op::Ne) => constant((((a == b) == (*op == Op::Eq)) as i128, false)),
                    (Low::Text(t), v) | (v, Low::Text(t)) => match op {
                        Op::Eq => yes(self.is(&v, &t)?),
                        Op::Ne => yes(format!("!({})", self.is(&v, &t)?)),
                        op => return Err(if compares(*op) { "Texts can only be equal or not".into() } else { "A text cannot be calculated with".into() }),
                    },
                    (x, y) if compares(*op) => {
                        let (x, y) = if b.written() { self.meant(*op, x, y)? } else { (x, y) };
                        let (y, x) = if a.written() { self.meant(*op, y, x)? } else { (y, x) };
                        self.compare(*op, x, y)?
                    }
                    (x, y) => self.arithmetic(*op, x, y)?,
                }
            }
        })
    }

    fn beside(&self, n: &Node, other: &Node) -> Result<Low, String> {
        let v = self.value(n);
        if let (Err(_), Node::Name(name)) = (&v, n)
            && let Ok(Low::Place { ty, .. } | Low::Value { ty, .. }) = self.value(other)
            && let Some(v) = enumerator(&self.h, name, Some(&ty))
        {
            return Ok(constant((v, false)));
        }
        v
    }

    /// A number of the program and one that is written out, as they are compared: see `against`.
    fn meant(&self, op: Op, v: Low, written: Low) -> Result<(Low, Low), String> {
        let (Low::Place { ty, .. } | Low::Value { ty, .. }, Low::Number { known: Some(w), .. }) = (&v, &written) else { return Ok((v, written)) };
        let bits = if let Low::Place { bits, .. } = v { bits } else { None };
        let (Some(bits), signed) = (self.h.width(ty, bits), self.h.signed(ty)) else { return Ok((v, written)) };
        let (bare, w) = against(op, *w, bits, signed);
        let v = if bare { Low::Number { text: masked(self.whole(v)?.0, bits), big: bits == 64, plain: true, known: None } } else { v };
        Ok((v, constant((w, w > i64::MAX as i128))))
    }

    /// hexed's language knows no signs, so numbers with one are moved up before they are compared.
    fn compare(&self, op: Op, a: Low, b: Low) -> Result<Low, String> {
        let ((a, abig, aplain, x), (b, bbig, bplain, y)) = (self.whole(a)?, self.whole(b)?);
        if let (Some(x), Some(y)) = (x, y) {
            return Ok(constant((ordered(op, x.cmp(&y)) as i128, false)));
        }
        let less = |(a, abig, aplain): (&str, bool, bool), (b, bbig, bplain): (&str, bool, bool)| match (aplain, bplain) {
            (true, true) => format!("{a} < {b}"),
            // Below zero is less than anything that has no sign.
            (false, true) if bbig => format!("({a} >= {TOP} || {a} < {b})"),
            (true, false) if abig => format!("({b} < {TOP} && {a} < {b})"),
            _ => format!("({a} ^ {TOP}) < ({b} ^ {TOP})"),
        };
        let equal = match (aplain, bplain) {
            (false, true) if bbig => format!("({a} < {TOP} && {a} == {b})"),
            (true, false) if abig => format!("({b} < {TOP} && {a} == {b})"),
            _ => format!("{a} == {b}"),
        };
        let (one, other) = ((&*a, abig, aplain), (&*b, bbig, bplain));
        Ok(yes(match op {
            Op::Eq => equal,
            Op::Ne => format!("!({equal})"),
            Op::Lt => less(one, other),
            Op::Gt => less(other, one),
            Op::Le => format!("!({})", less(other, one)),
            _ => format!("!({})", less(one, other)),
        }))
    }

    fn arithmetic(&self, op: Op, a: Low, b: Low) -> Result<Low, String> {
        let steps = |v: &Low| matches!(v, Low::Place { ty, .. } | Low::Value { ty, .. } if matches!(self.h.types.strip(ty), Type::Pointer(_)));
        if steps(&a) || steps(&b) {
            return Err(POINTER.into());
        }
        let ((a, abig, aplain, x), (b, bbig, bplain, y)) = (self.whole(a)?, self.whole(b)?);
        if let (Some(x), Some(y)) = (x, y) {
            return Ok(constant(calculate(op, (x, abig), (y, bbig))?));
        }
        let big = abig || bbig;
        let made = |text: String, plain: bool| Low::Number { text, big, plain: plain || big, known: None };
        let sign = |v: &str, plain: bool| if plain || big { "0".to_string() } else { format!("(0 - ({v} >> 0x3F))") };
        Ok(match op {
            Op::Add => made(format!("({a} + {b})"), false),
            Op::Sub => made(format!("({a} - {b})"), false),
            Op::Mul => made(format!("({a} * {b})"), false),
            Op::BitAnd => made(format!("({a} & {b})"), aplain && bplain),
            Op::BitOr => made(format!("({a} | {b})"), aplain && bplain),
            Op::Xor => made(format!("({a} ^ {b})"), aplain && bplain),
            Op::Shl => made(format!("({a} << {b})"), false),
            Op::Shr if aplain || big => made(format!("({a} >> {b})"), true),
            Op::Shr => made(format!("((({a} ^ {TOP}) >> {b}) - ({TOP} >> {b}))"), false),
            Op::Div | Op::Rem if big || aplain && bplain => made(format!("({a} {} {b})", if op == Op::Div { "/" } else { "%" }), true),
            // Without their signs, which are put back afterwards.
            _ => {
                let (m, n) = (sign(&a, aplain), sign(&b, bplain));
                let (a, b) = (format!("(({a} ^ {m}) - {m})"), format!("(({b} ^ {n}) - {n})"));
                if op == Op::Div { made(format!("(({a} / {b} ^ ({m} ^ {n})) - ({m} ^ {n}))"), false) } else { made(format!("(({a} % {b} ^ {m}) - {m})"), false) }
            }
        })
    }
}

/// Where strings keep their letters and how many there are, besides `std::string`.
const TEXTS: [(&str, &str); 5] = [("_Mydata", "_Mysize"), ("data_ptr", "length"), ("vec.buf.inner.ptr.pointer.pointer", "vec.len"), ("vec.buf.inner.ptr.pointer", "vec.len"), ("vec.buf.ptr.pointer.pointer", "vec.len")];
const POINTER: &str = "Write p[1] for what lies behind the place that a pointer leads to";

fn short(text: String, h: &Holds) -> Result<String, String> {
    Ask::parse(&text, h.types.ptr() as u32 * 8).map_err(|_| "This is too long for the debugger to ask")?;
    Ok(text)
}

impl Say {
    /// What it comes to now. `names` has the variables.
    pub fn value(&self, h: Holds, names: &dyn Fn(&str) -> Known<Thing>) -> Result<Said, String> {
        Now { h, names }.value(&self.node)
    }

    /// The same as a question for the engine: see `core::ask`. Of what is more than a number it is the
    /// address, as for an array in C. `names` says where the variables are.
    pub fn asked(&self, h: Holds, names: &dyn Fn(&str) -> Known<(Type, Spot)>) -> Result<String, String> {
        // Nothing is read for it: what the question is about is another moment.
        let h = Holds { read: &|_, _| false, ..h };
        let later = Later { h, names };
        let text = match later.value(&self.node)? {
            Low::Place { at, ty, .. } if later.pointer(&at, &ty).is_none() && (!matches!(h.types.strip(&ty), Type::Prim(_) | Type::Pointer(_) | Type::Named(_)) || matches!(h.types.strip(&ty), Type::Named(n) if h.types.get(n).is_none_or(|d| !matches!(d.kind, Kind::Enum { .. })))) => at,
            Low::Text(_) => return Err("This is only a text".into()),
            v => later.whole(v)?.0,
        };
        short(text, &h)
    }

    /// The same for a line of the log, and how the answer is written there.
    pub fn told(&self, h: Holds, names: &dyn Fn(&str) -> Known<(Type, Spot)>) -> Result<(String, How), String> {
        let h = Holds { read: &|_, _| false, ..h };
        let (text, how) = Later { h, names }.told(&self.node)?;
        Ok((short(text, &h)?, how))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        core::ask::{self, Func, Scope, Value},
        re::types::{Types, parse},
    };
    use std::sync::Arc;

    /// A little memory, and variables at places in it.
    struct Small {
        types: Types,
        bytes: Vec<u8>,
        names: Vec<(&'static str, Type, u64)>,
    }

    impl Scope for Small {
        fn name(&self, _: &str) -> Option<Value> {
            None
        }
        fn read(&self, va: u64, out: &mut [u8]) -> usize {
            let Some(b) = va.checked_sub(0x1000).and_then(|at| self.bytes.get(at as usize..)) else { return 0 };
            let n = b.len().min(out.len());
            out[..n].copy_from_slice(&b[..n]);
            n
        }
        fn call(&self, _: &Func, _: &Value) -> Option<Value> {
            None
        }
    }

    impl Small {
        /// The answer now, and that of the engine to the same question.
        fn both(&self, text: &str) -> (Result<bool, String>, Result<bool, String>) {
            let say = Say::parse(text).unwrap_or_else(|e| panic!("{text}: {e}"));
            let h = Holds { types: &self.types, read: &|va, out| Scope::read(self, va, out) == out.len() };
            let find = |n: &str| self.names.iter().find(|x| x.0 == n);
            let now = say.value(h, &|n| Ok(find(n).map(|x| Thing::at(x.1.clone(), x.2)))).and_then(|v| v.truth(&h));
            let later = say.asked(h, &|n| Ok(find(n).map(|x| (x.1.clone(), Spot::At(format!("0x{:X}", x.2))))));
            (now, later.and_then(|q| ask::Ask::parse(&q, 64).unwrap_or_else(|e| panic!("{text}: {q}: {e}")).holds(self)))
        }
    }

    fn small() -> Small {
        let source = "enum Tiny : char { Low = 0xFE, High = 3 }; enum Mood { Calm, Angry }; struct Player { int health; short level; unsigned low : 3; int high : 5; Mood mood; Player* next; char name[8]; const char* title; };";
        let mut lib = parse::c("t", source, 8, &Types::default()).unwrap();
        lib.signed.insert("Tiny".into());
        let types = Types { libs: vec![Arc::new(lib)] };
        let player = types.get("Player").unwrap().clone();
        let Kind::Struct(fields) = &player.kind else { panic!() };
        let at = |n: &str| fields.iter().find(|f| *f.name == *n).unwrap().offset as usize;
        let mut b = vec![0; 0x200];
        let mut put = |at: usize, v: &[u8]| b[at..at + v.len()].copy_from_slice(v);
        put(at("health"), &(-5i32).to_le_bytes());
        put(at("level"), &(-300i16).to_le_bytes());
        put(at("low"), &(5u32 | (0b11101 << 3)).to_le_bytes());
        put(at("mood"), &1u32.to_le_bytes());
        put(at("next"), &0x1000u64.to_le_bytes());
        put(at("name"), b"Ada\0");
        put(at("title"), &0x1180u64.to_le_bytes());
        put(0x180, b"queen\0");
        put(0x100, &12i32.to_le_bytes());
        put(0x108, &u64::MAX.to_le_bytes());
        put(0x110, &(-1i64).to_le_bytes());
        put(0x118, &0.5f64.to_le_bytes());
        put(0x120, &[200]);
        put(0x124, &0x80004005u32.to_le_bytes());
        put(0x128, &u32::MAX.to_le_bytes());
        put(0x12C, &[0xFF, 0xFE]);
        let int = |n, s| Type::Prim(Prim::Int(n, s));
        let names = vec![("p", Type::Named("Player".into()), 0x1000), ("i", int(4, true), 0x1100), ("huge", int(8, false), 0x1108), ("minus", int(8, true), 0x1110), ("half", Type::Prim(Prim::Float(8)), 0x1118), ("byte", int(1, false), 0x1120), ("hr", int(4, true), 0x1124), ("dword", int(4, false), 0x1128), ("neg", Type::Prim(Prim::Char(1)), 0x112C), ("tiny", Type::Named("Tiny".into()), 0x112D)];
        Small { types, bytes: b, names }
    }

    #[test]
    fn both_give_the_same_answer() {
        let s = small();
        for (text, want) in [
            ("i == 12", true),
            ("i == 0xC", true),
            ("i == 18", false),
            ("p.health > 5", false),
            ("p.health < 5", true),
            ("p.health == -5", true),
            ("p.health <= -5 && p.health >= -5", true),
            ("p.next->next->health != -5", false),
            ("(*p.next).level == -300", true),
            ("p.next[0].health + 3 == -2", true),
            ("p.low == 5", true),
            ("p.high == -3", true),
            ("p.high < p.low", true),
            ("p.mood == Mood::Angry", true),
            ("p.mood == Angry", true),
            ("Calm == p.mood", false),
            ("p.name == \"Ada\"", true),
            ("p.name == \"Adam\"", false),
            ("p.name == \"Ad\"", false),
            ("p.name != \"\"", true),
            ("p.title == \"queen\"", true),
            ("p.title != \"queens\"", true),
            ("p.name[1] == 'd'", true),
            ("p.next == null", false),
            ("!p.next || p.next == &p", true),
            ("huge > minus", true),
            ("minus < huge", true),
            ("huge == minus", false),
            ("huge == 0xFFFFFFFFFFFFFFFF", true),
            ("minus == -1", true),
            ("minus < 0", true),
            ("huge < 0", false),
            ("byte > 100", true),
            ("byte - 201 == minus", true),
            ("p.health / 2 == -2", true),
            ("p.health % 2 == -1", true),
            ("p.health / -2 == 2", true),
            ("p.health >> 1 == -3", true),
            ("i & 4 == 4", true),
            ("i << 2 == 48", true),
            ("-i == -12", true),
            ("1 + 2 * 3 == 7", true),
            ("true && !false", true),
            ("p.health", true),
            // What is written out can stand for the bits of a number.
            ("hr == 0x80004005", true),
            ("0x80004005 == hr", true),
            ("hr != 0x80004005", false),
            ("hr == 0x80004006", false),
            ("hr < 0", true),
            ("dword == -1", true),
            ("dword == 0 - 1", true),
            ("dword > -1", true),
            ("dword < -1", false),
            ("dword == i", false),
            ("byte == -56", true),
            ("huge == -1", true),
            ("minus == 0xFFFFFFFFFFFFFFFF", true),
            ("p.high == 0x1D", true),
            ("neg == -1", true),
            ("neg == 0xFF", true),
            ("neg < 0", true),
            ("tiny == Tiny::Low", true),
            ("tiny == -2", true),
            ("tiny == 0xFE", true),
            ("tiny < 0", true),
            ("tiny < High", true),
        ] {
            assert_eq!(s.both(text), (Ok(want), Ok(want)), "{text}");
        }
        // Not yet.
        assert_eq!(s.both("half == 0.5").0, Ok(true));
        assert!(s.both("half == 0.5").1.unwrap_err().contains("decimal point"));
        for text in ["nobody == 1", "p == 1", "p.nobody", "p.name < \"x\"", "p.name + 1 == 2 && p.name == 3", "i / 0", "*i", "p[1]"] {
            let (now, later) = s.both(text);
            assert!(now.is_err() && later.is_err(), "{text}: {now:?} {later:?}");
        }
    }

    #[test]
    fn mistakes_are_told_where_they_are() {
        for (text, at, says) in [
            ("", 0..0, "nothing"),
            ("i = 5", 2..3, "=="),
            ("sum(1)", 0..3, "run the program"),
            ("v.push(1)", 2..6, "run the program"),
            ("i == 1z", 5..7, "decimal"),
            ("i ==", 4..4, "missing"),
            ("(i", 2..2, "closing )"),
            ("v[1", 3..3, "closing ]"),
            ("\"open", 0..5, "closing \""),
            ("'ab'", 0..4, "One letter"),
            ("a b", 2..3, "not expected"),
            ("a.", 2..2, "name"),
        ] {
            let e = Say::parse(text).unwrap_err();
            assert!(e.at == at && e.text.contains(says), "{text}: {e:?}");
        }
        assert!(Say::parse(&"(".repeat(5000)).is_err() && Say::parse(&"-".repeat(5000)).is_err() && Say::parse(&"a.".repeat(5000)).is_err());
        assert_eq!(Say::parse("world.first->health as health").unwrap().name.as_deref(), Some("health"));
    }
}
