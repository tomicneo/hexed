//! Undoes MSVC C++ name mangling.
//!
//! Written out here because names come from hostile files: a mangled name of 100 bytes can
//! stand for gigabytes of text, so both depth and output are limited.

/// A readable name, and the type or signature that goes with it.
pub struct Parts {
    pub name: String,
    pub detail: String,
}

/// A type in two halves, around where a name would go: `void (*` and `)(int)`.
#[derive(Clone, Default)]
struct Ty {
    pre: String,
    post: String,
    /// A function or array, which needs brackets before `*` can apply to it.
    bare: bool,
}

impl Ty {
    fn new(s: impl Into<String>) -> Self {
        Self { pre: s.into(), ..Default::default() }
    }
    fn text(&self) -> String {
        format!("{}{}", self.pre, self.post)
    }
    fn is_pointer(&self) -> bool {
        self.pre.ends_with(['*', '&']) || self.pre.ends_with(" const")
    }
    fn constant(mut self, c: bool) -> Self {
        if c && self.is_pointer() {
            if !self.pre.ends_with(" const") {
                self.pre.push_str(" const");
            }
        } else if c && !self.bare && !self.pre.starts_with("const ") {
            self.pre.insert_str(0, "const ");
        }
        self
    }
    fn pointer(mut self, mark: &str) -> Self {
        if self.bare {
            self.pre.push_str(if self.post.starts_with('[') { " (" } else { "(" });
            self.post.insert(0, ')');
            self.bare = false;
        }
        self.pre.push_str(mark);
        self
    }
}

struct Reader<'a> {
    s: &'a [u8],
    names: Vec<String>,
    types: Vec<Ty>,
    depth: u32,
    /// Characters that may still be produced.
    budget: usize,
}

type Res<T> = Option<T>;

const OPERATORS: &[(&str, &str)] = &[
    ("2", "operator new"),
    ("3", "operator delete"),
    ("4", "operator="),
    ("5", "operator>>"),
    ("6", "operator<<"),
    ("7", "operator!"),
    ("8", "operator=="),
    ("9", "operator!="),
    ("A", "operator[]"),
    ("C", "operator->"),
    ("D", "operator*"),
    ("E", "operator++"),
    ("F", "operator--"),
    ("G", "operator-"),
    ("H", "operator+"),
    ("I", "operator&"),
    ("J", "operator->*"),
    ("K", "operator/"),
    ("L", "operator%"),
    ("M", "operator<"),
    ("N", "operator<="),
    ("O", "operator>"),
    ("P", "operator>="),
    ("Q", "operator,"),
    ("R", "operator()"),
    ("S", "operator~"),
    ("T", "operator^"),
    ("U", "operator|"),
    ("V", "operator&&"),
    ("W", "operator||"),
    ("X", "operator*="),
    ("Y", "operator+="),
    ("Z", "operator-="),
    ("_0", "operator/="),
    ("_1", "operator%="),
    ("_2", "operator>>="),
    ("_3", "operator<<="),
    ("_4", "operator&="),
    ("_5", "operator|="),
    ("_6", "operator^="),
    ("_7", "`vftable'"),
    ("_8", "`vbtable'"),
    ("_9", "`vcall'"),
    ("_A", "`typeof'"),
    ("_B", "`static guard'"),
    ("_D", "`vbase destructor'"),
    ("_E", "`vector deleting destructor'"),
    ("_F", "`default constructor closure'"),
    ("_G", "`scalar deleting destructor'"),
    ("_H", "`vector constructor iterator'"),
    ("_I", "`vector destructor iterator'"),
    ("_J", "`vector vbase constructor iterator'"),
    ("_K", "`virtual displacement map'"),
    ("_L", "`eh vector constructor iterator'"),
    ("_M", "`eh vector destructor iterator'"),
    ("_N", "`eh vector vbase constructor iterator'"),
    ("_O", "`copy constructor closure'"),
    ("_S", "`local vftable'"),
    ("_T", "`local vftable constructor closure'"),
    ("_U", "operator new[]"),
    ("_V", "operator delete[]"),
    ("_X", "`placement delete closure'"),
    ("_Y", "`placement delete[] closure'"),
    ("__A", "`managed vector constructor iterator'"),
    ("__B", "`managed vector destructor iterator'"),
    ("__C", "`eh vector copy constructor iterator'"),
    ("__D", "`eh vector vbase copy constructor iterator'"),
    ("__G", "`vector copy constructor iterator'"),
    ("__H", "`vector vbase copy constructor iterator'"),
    ("__I", "`managed vector copy constructor iterator'"),
    ("__J", "`static thread guard'"),
    ("__L", "operator co_await"),
    ("__M", "operator<=>"),
];

/// Names filled in once the class around them is known.
const CTOR: &str = "\u{1}";
const DTOR: &str = "\u{2}";
const CONVERSION: &str = "\u{3}";

pub fn demangle(raw: &str) -> Option<Parts> {
    let mut r = Reader { s: raw.as_bytes(), names: vec![], types: vec![], depth: 0, budget: 1 << 16 };
    // Type names as RTTI stores them.
    if r.eat(".?A") {
        let name = r.ty()?.text();
        return Some(Parts { name, detail: "type descriptor".into() });
    }
    if let Some(s) = raw.strip_prefix("??_C@") {
        return literal(s);
    }
    let p = r.symbol()?;
    // Linkers append things after a dot, such as `.llvm.123` or `$filt$0`.
    (r.s.is_empty() || matches!(r.s[0], b'.' | b'$' | b'@')).then_some(p)
}

/// The text of a string literal, which its name spells out up to 32 bytes.
fn literal(s: &str) -> Option<Parts> {
    let wide = s.starts_with("_1");
    if !wide && !s.starts_with("_0") {
        return None;
    }
    let mut r = Reader { s: &s.as_bytes()[2..], names: vec![], types: vec![], depth: 0, budget: 1 << 10 };
    let len = r.number()?;
    r.until_at()?; // hash
    let mut bytes = vec![];
    loop {
        bytes.push(match r.next()? {
            b'@' => break,
            b'?' => match r.next()? {
                b'$' => {
                    let mut nibble = || r.next()?.checked_sub(b'A').filter(|n| *n < 16);
                    nibble()? << 4 | nibble()?
                }
                c @ b'0'..=b'9' => b",/\\:. \n\t'-"[(c - b'0') as usize],
                c @ (b'a'..=b'z' | b'A'..=b'Z') => c | 0x80,
                _ => return None,
            },
            c => c,
        });
        if bytes.len() > 64 {
            return None;
        }
    }
    // The length counts a zero at the end that newer compilers do not spell out.
    let cut = bytes.len() + if wide { 2 } else { 1 } < len.max(0) as usize;
    let text = if wide { String::from_utf16_lossy(&bytes.as_chunks::<2>().0.iter().map(|c| u16::from_be_bytes(*c)).collect::<Vec<_>>()) } else { String::from_utf8_lossy(&bytes).into_owned() };
    let text = text.trim_end_matches(['\0', '\u{FFFD}']).escape_debug().to_string();
    let name = format!("{}\"{text}{}\"", if wide { "L" } else { "" }, if cut { "…" } else { "" });
    Some(Parts { name, detail: "string".into() })
}

impl<'a> Reader<'a> {
    fn peek(&self) -> u8 {
        self.s.first().copied().unwrap_or(0)
    }
    fn next(&mut self) -> Res<u8> {
        let (c, rest) = self.s.split_first()?;
        self.s = rest;
        Some(*c)
    }
    fn eat(&mut self, p: &str) -> bool {
        match self.s.strip_prefix(p.as_bytes()) {
            Some(rest) => {
                self.s = rest;
                true
            }
            None => false,
        }
    }
    fn need(&mut self, p: &str) -> Res<()> {
        self.eat(p).then_some(())
    }
    fn until_at(&mut self) -> Res<&'a str> {
        let n = self.s.iter().position(|c| *c == b'@')?;
        let (a, b) = self.s.split_at(n);
        self.s = &b[1..];
        std::str::from_utf8(a).ok()
    }
    fn spend(&mut self, n: usize) -> Res<()> {
        self.budget = self.budget.checked_sub(n + 1)?;
        Some(())
    }
    /// Run a part that can contain itself.
    fn nested<T>(&mut self, f: impl FnOnce(&mut Self) -> Res<T>) -> Res<T> {
        if self.depth > 48 {
            return None;
        }
        self.depth += 1;
        let r = f(self);
        self.depth -= 1;
        r
    }
    fn digit(&mut self) -> Option<usize> {
        let d = self.peek().checked_sub(b'0').filter(|d| *d < 10)?;
        self.s = &self.s[1..];
        Some(d as usize)
    }
    fn number(&mut self) -> Res<i64> {
        let neg = self.eat("?");
        let n = match self.digit() {
            Some(d) => d as i64 + 1,
            None => {
                let mut n = 0u64;
                loop {
                    match self.next()? {
                        b'@' => break n as i64,
                        c @ b'A'..=b'P' => n = n << 4 | (c - b'A') as u64,
                        _ => return None,
                    }
                }
            }
        };
        Some(if neg { n.wrapping_neg() } else { n })
    }

    // Names

    fn remember(&mut self, name: &str) {
        if self.names.len() < 10 && !self.names.iter().any(|n| n == name) {
            self.names.push(name.into());
        }
    }
    fn recall(&mut self) -> Option<Res<String>> {
        let d = self.digit()?;
        let n = self.names.get(d).cloned();
        Some(n.and_then(|n| self.spend(n.len()).map(|_| n)))
    }
    fn simple(&mut self) -> Res<String> {
        let n = self.until_at()?;
        self.spend(n.len())?;
        self.remember(n);
        (!n.is_empty()).then(|| n.into())
    }
    fn template(&mut self) -> Res<String> {
        self.nested(|r| {
            let (names, types) = (std::mem::take(&mut r.names), std::mem::take(&mut r.types));
            let name = if r.eat("?") { r.operator()? } else { r.simple()? };
            let args = r.template_args()?;
            (r.names, r.types) = (names, types);
            let text = format!("{name}<{args}>");
            r.spend(text.len())?;
            Some(text)
        })
    }
    /// The code after `?` for functions without an ordinary name.
    fn operator(&mut self) -> Res<String> {
        for (code, name) in [("0", CTOR), ("1", DTOR), ("B", CONVERSION)] {
            if self.eat(code) {
                return Some(name.into());
            }
        }
        if self.eat("__K") {
            return Some(format!("operator\"\" {}", self.simple()?));
        }
        // Longest codes first would only matter if one were a prefix of another; none is.
        let (code, name) = OPERATORS.iter().find(|(c, _)| self.s.starts_with(c.as_bytes()))?;
        self.s = &self.s[code.len()..];
        Some(name.to_string())
    }
    /// One enclosing scope, after the name itself.
    fn scope(&mut self) -> Res<String> {
        if let Some(n) = self.recall() {
            return n;
        }
        if self.eat("?$") {
            let t = self.template()?;
            self.remember(&t);
            return Some(t);
        }
        if self.eat("?A") {
            let id = self.until_at()?;
            self.remember(&format!("`anonymous namespace'\u{4}{id}"));
            return Some("`anonymous namespace'".into());
        }
        if self.eat("?Q") {
            let n = self.simple()?;
            self.need("@")?;
            return Some(n);
        }
        if self.eat("?") {
            // Inside a function: `?1??f@@YAXXZ@` is the second block of `f`.
            self.number()?;
            self.need("?")?;
            return self.nested(|r| Some(r.symbol()?.name));
        }
        self.simple()
    }
    /// Scopes up to `@`, put in front of `name`.
    fn scoped(&mut self, name: String) -> Res<String> {
        let mut parts = vec![];
        while !self.eat("@") {
            let s = self.scope()?;
            parts.push(s.split('\u{4}').next().unwrap_or("").to_string());
        }
        let class = parts.first().map_or("", |p| base(p));
        let special = |s: &str| s.replace(CTOR, class).replace(DTOR, &format!("~{class}"));
        let mut out = String::new();
        for p in parts.iter().rev() {
            out.push_str(p);
            out.push_str("::");
        }
        out.push_str(&special(&name));
        self.spend(out.len())?;
        Some(out)
    }
    fn type_name(&mut self) -> Res<String> {
        let n = match self.recall() {
            Some(n) => n?,
            None if self.eat("?$") => {
                let t = self.template()?;
                self.remember(&t);
                t
            }
            None => self.simple()?,
        };
        self.scoped(n)
    }

    // Whole symbols

    fn symbol(&mut self) -> Res<Parts> {
        self.need("?")?;
        let name = if self.eat("?") {
            if self.eat("@") {
                return None; // an MD5 of a name that was too long
            }
            if self.eat("_R") {
                return self.rtti();
            }
            for (code, what) in [("__E", "initializer"), ("__F", "atexit destructor")] {
                if self.eat(code) {
                    let of = if self.peek() == b'?' {
                        let n = self.nested(|r| r.symbol())?.name;
                        self.eat("@");
                        self.eat("@");
                        n
                    } else {
                        let n = self.simple()?;
                        self.scoped(n)?
                    };
                    self.encoding(&mut String::new())?;
                    return Some(Parts { name: format!("`dynamic {what} for '{of}''"), detail: "runs at start or exit".into() });
                }
            }
            if self.eat("_P") {
                let n = self.operator()?;
                self.scoped(format!("{n} `udt returning'"))?
            } else if self.eat("$") {
                let t = self.template()?;
                self.scoped(t)?
            } else {
                let n = self.operator()?;
                self.scoped(n)?
            }
        } else if self.eat("$TSS") {
            self.until_at()?;
            let n = self.simple()?;
            let n = self.scoped(n)?;
            self.need("4HA")?;
            return Some(Parts { name: format!("{n} `thread safe guard'"), detail: "int".into() });
        } else {
            let n = match self.recall() {
                Some(n) => n?,
                None => self.simple()?,
            };
            self.scoped(n)?
        };
        let mut name = name;
        let detail = self.encoding(&mut name)?;
        self.spend(name.len() + detail.len())?;
        Some(Parts { name, detail })
    }

    fn rtti(&mut self) -> Res<Parts> {
        let kind = self.digit()?;
        if kind == 0 {
            self.eat("?A");
            let t = self.ty()?.text();
            self.need("@8")?;
            return Some(Parts { name: format!("{t} `RTTI Type Descriptor'"), detail: String::new() });
        }
        if kind == 1 {
            for _ in 0..4 {
                self.number()?;
            }
        }
        let what = ["", "`RTTI Base Class Descriptor'", "`RTTI Base Class Array'", "`RTTI Class Hierarchy Descriptor'", "`RTTI Complete Object Locator'"].get(kind)?;
        let mut name = self.scoped(what.to_string())?;
        self.encoding(&mut name)?;
        Some(Parts { name, detail: String::new() })
    }

    /// Everything after the name: a type for variables, a signature for functions.
    fn encoding(&mut self, name: &mut String) -> Res<String> {
        let Some(c) = self.next() else { return Some(String::new()) };
        match c {
            b'0'..=b'4' => {
                let t = self.ty()?;
                let c = self.qualifiers(true)?;
                // For pointers this repeats what is known about the target.
                Some(if t.is_pointer() { t } else { t.constant(c) }.text())
            }
            b'5' => {
                if !self.s.is_empty() {
                    self.number()?;
                }
                Some(String::new())
            }
            b'6' | b'7' => {
                self.qualifiers(false)?;
                let mut of = vec![];
                while !self.s.is_empty() && !self.eat("@") {
                    of.push(self.type_name()?);
                }
                if !of.is_empty() {
                    name.push_str(&format!(" for {}", of.join(" in ")));
                }
                Some(String::new())
            }
            b'8' | b'9' => Some(String::new()),
            b'$' if self.eat("B") => {
                let at = self.number()?;
                self.need("A")?;
                self.next()?;
                name.push_str(&format!(" at {at}"));
                Some(String::new())
            }
            c => {
                let (mut member, mut adjust) = (true, 0);
                match c {
                    b'Y' | b'Z' | b'C' | b'D' | b'K' | b'L' | b'S' | b'T' => member = false,
                    b'G' | b'H' | b'O' | b'P' | b'W' | b'X' => adjust = 1,
                    b'$' => adjust = if self.eat("R") { 4 } else { 2 },
                    b'A'..=b'V' => {}
                    _ => return None,
                }
                if c == b'$' {
                    self.digit()?;
                }
                for _ in 0..adjust {
                    self.number()?;
                }
                if adjust > 0 {
                    name.push_str(" `adjustor'");
                }
                if member {
                    self.this()?;
                }
                let (ret, params) = self.signature()?;
                if name.contains(CONVERSION) {
                    *name = name.replace(CONVERSION, &format!("operator {}", ret.text()));
                    self.spend(name.len())?;
                }
                let ret = ret.text();
                Some(if ret.is_empty() { format!("({params})") } else { format!("{ret} ({params})") })
            }
        }
    }

    // Types

    /// Qualifiers of `this`.
    fn this(&mut self) -> Res<()> {
        while matches!(self.peek(), b'E' | b'F' | b'G' | b'H' | b'I') {
            self.next();
        }
        matches!(self.next()?, b'A'..=b'D').then_some(())
    }
    /// Pointer extensions and `const`. `end` allows them to be missing.
    fn qualifiers(&mut self, end: bool) -> Res<bool> {
        while matches!(self.peek(), b'E' | b'F' | b'I') {
            self.next();
        }
        match self.peek() {
            c @ b'A'..=b'D' => {
                self.next();
                Some(c == b'B' || c == b'D')
            }
            c @ b'Q'..=b'T' => {
                self.next();
                self.type_name()?;
                Some(c == b'R' || c == b'T')
            }
            _ => end.then_some(false),
        }
    }
    /// Calling convention, return type, parameters.
    fn signature(&mut self) -> Res<(Ty, String)> {
        self.nested(|r| {
            matches!(r.next()?, b'A'..=b'Z' | b'w').then_some(())?;
            let ret = if r.eat("@") {
                Ty::default()
            } else {
                let c = r.eat("?") && r.qualifiers(false)?;
                r.ty()?.constant(c)
            };
            let params = r.params()?;
            if !r.eat("_E") {
                r.need("Z")?;
            }
            Some((ret, params))
        })
    }
    fn params(&mut self) -> Res<String> {
        if self.eat("X") {
            return Some(String::new());
        }
        let mut out = String::new();
        loop {
            if self.eat("@") {
                break;
            }
            if !out.is_empty() {
                out.push_str(", ");
            }
            if self.peek() == b'Z' {
                self.next();
                out.push_str("...");
                break;
            }
            let t = match self.digit() {
                Some(d) => self.types.get(d)?.clone(),
                None => {
                    let before = self.s.len();
                    let t = self.ty()?;
                    // One letter types gain nothing from being referred to.
                    if before - self.s.len() > 1 && self.types.len() < 10 {
                        self.types.push(t.clone());
                    }
                    t
                }
            };
            out.push_str(&t.text());
            self.spend(t.pre.len() + t.post.len() + 2)?;
        }
        Some(out)
    }
    fn ty(&mut self) -> Res<Ty> {
        let t = self.nested(Self::ty_inner)?;
        self.spend(t.pre.len() + t.post.len())?;
        Some(t)
    }
    fn ty_inner(&mut self) -> Res<Ty> {
        let mark = match self.next()? {
            b'C' => return Some(Ty::new("signed char")),
            b'D' => return Some(Ty::new("char")),
            b'E' => return Some(Ty::new("unsigned char")),
            b'F' => return Some(Ty::new("short")),
            b'G' => return Some(Ty::new("unsigned short")),
            b'H' => return Some(Ty::new("int")),
            b'I' => return Some(Ty::new("unsigned int")),
            b'J' => return Some(Ty::new("long")),
            b'K' => return Some(Ty::new("unsigned long")),
            b'M' => return Some(Ty::new("float")),
            b'N' => return Some(Ty::new("double")),
            b'O' => return Some(Ty::new("long double")),
            b'X' => return Some(Ty::new("void")),
            b'_' => {
                return Some(Ty::new(match self.next()? {
                    b'D' => "__int8",
                    b'E' => "unsigned __int8",
                    b'F' => "__int16",
                    b'G' => "unsigned __int16",
                    b'H' => "__int32",
                    b'I' => "unsigned __int32",
                    b'J' => "__int64",
                    b'K' => "unsigned __int64",
                    b'L' => "__int128",
                    b'M' => "unsigned __int128",
                    b'N' => "bool",
                    b'P' => "auto",
                    b'Q' => "char8_t",
                    b'S' => "char16_t",
                    b'T' => "decltype(auto)",
                    b'U' => "char32_t",
                    b'W' => "wchar_t",
                    _ => return None,
                }));
            }
            b'T' | b'U' | b'V' => return Some(Ty::new(self.type_name()?)),
            b'W' => {
                self.digit()?;
                return Some(Ty::new(self.type_name()?));
            }
            b'Y' => return self.array(),
            b'?' => {
                let c = self.qualifiers(false)?;
                return Some(self.ty()?.constant(c));
            }
            b'$' => {
                self.need("$")?;
                match self.next()? {
                    b'A' => {
                        let member = self.next()? == b'8';
                        if member {
                            self.need("@@")?;
                            self.this()?;
                        }
                        return self.function();
                    }
                    b'B' => return self.ty(),
                    b'C' => {
                        let c = self.qualifiers(false)?;
                        return Some(self.ty()?.constant(c));
                    }
                    b'T' => return Some(Ty::new("nullptr_t")),
                    b'Q' | b'R' => "&&",
                    _ => return None,
                }
            }
            b'A' | b'B' => "&",
            b'P' | b'R' => "*",
            b'Q' | b'S' => "* const",
            _ => return None,
        };
        while matches!(self.peek(), b'E' | b'F' | b'I') {
            self.next();
        }
        match self.peek() {
            b'6' | b'7' => {
                self.next();
                Some(self.function()?.pointer(mark))
            }
            b'8' | b'9' => {
                self.next();
                let class = self.type_name()?;
                self.this()?;
                Some(self.function()?.pointer(&format!("{class}::{mark}")))
            }
            c => {
                let konst = matches!(c, b'B' | b'D' | b'R' | b'T');
                match c {
                    b'A'..=b'D' => {
                        self.next();
                        Some(self.ty()?.constant(konst).pointer(mark))
                    }
                    b'Q'..=b'T' => {
                        self.next();
                        let class = self.type_name()?;
                        Some(self.ty()?.constant(konst).pointer(&format!(" {class}::{mark}")))
                    }
                    _ => None,
                }
            }
        }
    }
    fn function(&mut self) -> Res<Ty> {
        let (ret, params) = self.signature()?;
        Some(Ty { pre: format!("{} ", ret.pre), post: format!("({params}){}", ret.post), bare: true })
    }
    fn array(&mut self) -> Res<Ty> {
        let dims = self.number()?;
        if !(1..=16).contains(&dims) {
            return None;
        }
        let mut post = String::new();
        for _ in 0..dims {
            post.push_str(&format!("[{}]", self.number()?));
        }
        let t = self.ty()?;
        Some(Ty { pre: t.pre, post: post + &t.post, bare: true })
    }

    fn template_args(&mut self) -> Res<String> {
        let mut out = vec![];
        while !self.eat("@") {
            if ["$$$V", "$$V", "$$Z", "$S"].iter().any(|e| self.eat(e)) {
                continue;
            }
            let text = if self.eat("$$Y") {
                self.type_name()?
            } else if self.eat("$0") {
                self.number()?.to_string()
            } else if self.eat("$M") {
                // A value whose type is spelled out first.
                self.ty()?;
                self.value()?
            } else if self.s.starts_with(b"$") && !self.s.starts_with(b"$$") {
                self.next();
                self.value()?
            } else {
                self.ty()?.text()
            };
            self.spend(text.len())?;
            out.push(text);
        }
        Some(out.join(", "))
    }
    fn value(&mut self) -> Res<String> {
        self.nested(|r| {
            Some(match r.next()? {
                b'0' => r.number()?.to_string(),
                b'1' => format!("&{}", r.symbol()?.name),
                b'E' => r.symbol()?.name,
                c @ (b'H' | b'I' | b'J') => {
                    let name = r.symbol()?.name;
                    for _ in 0..=c - b'H' {
                        r.number()?;
                    }
                    format!("&{name}")
                }
                c @ (b'F' | b'G') => {
                    let v = (0..=(c - b'F') + 1).map(|_| r.number().map(|n| n.to_string())).collect::<Option<Vec<_>>>()?;
                    format!("{{{}}}", v.join(", "))
                }
                b'D' => format!("`template parameter {}'", r.number()?),
                _ => return None,
            })
        })
    }
}

/// `Foo` of `Foo<int>`: what constructors are called. `<lambda_1>` stays whole.
fn base(name: &str) -> &str {
    name.char_indices().find(|c| c.0 > 0 && c.1 == '<').map_or(name, |c| &name[..c.0])
}
