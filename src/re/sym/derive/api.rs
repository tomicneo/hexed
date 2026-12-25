//! What is known about Windows functions: their arguments and results, and the constants those take.
use std::{borrow::Cow, collections::HashMap, sync::LazyLock};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Param {
    Any,
    /// Text of 1 or 2 byte characters, and the kind of thing it names, if any.
    Text(bool, &'static str),
    Number,
    /// 64 bits by value: two stack slots on x86.
    Wide,
    Set(&'static Set),
    /// Points to one of these.
    To(&'static str),
    /// Address of a function with this role.
    Role(&'static str),
}

#[derive(PartialEq, Debug)]
pub struct Set {
    pub title: &'static str,
    combine: bool,
    pub values: Vec<(&'static str, u32)>,
}

#[derive(Debug)]
pub struct Sig {
    pub params: Vec<Param>,
    pub cdecl: bool,
    /// The line of the table after the name, and the letter chosen, for what `re/call.rs` reads.
    text: &'static str,
    letter: &'static str,
}

/// An argument or result as the table writes it.
pub struct Written {
    /// Empty where the table gives none, and for results.
    pub name: &'static str,
    /// The kind, such as `h` or `*MSG`, with the letter for `t` and `~` filled in.
    pub kind: Cow<'static, str>,
    /// Filled in by the function.
    pub out: bool,
}

impl Sig {
    /// First stack slot of each parameter in 32-bit code, then the total.
    pub fn slot(&self, i: usize) -> usize {
        self.params[..i].iter().map(|p| 1 + (*p == Param::Wide) as usize).sum()
    }

    pub fn written(&self) -> impl Iterator<Item = Written> + '_ {
        self.text.split(')').next().unwrap_or_default().split_whitespace().filter(|w| *w != "...").map(|w| self.word(w))
    }

    /// Whether any number of further arguments can follow.
    pub fn open(&self) -> bool {
        self.text.split(')').next().is_some_and(|t| t.ends_with("..."))
    }

    /// `None` when it returns nothing or the table does not say; and whether failure sets the last error.
    pub fn returns(&self) -> (Option<Written>, bool) {
        let kind = self.text.split_once("-> ").map_or("", |t| t.1);
        let bare = kind.trim_end_matches('!');
        ((!bare.is_empty()).then(|| self.word(bare)), bare.len() < kind.len())
    }

    fn word(&self, w: &'static str) -> Written {
        let at = w.find(['=', '>']);
        let (name, kind) = at.map_or(("", w), |i| (&w[..i], &w[i + 1..]));
        let kind = match (kind, self.letter) {
            ("t", "W") => "w".into(),
            ("t", _) => "s".into(),
            _ if kind.starts_with('t') => format!("{}{}", if self.letter == "W" { 'w' } else { 's' }, &kind[1..]).into(),
            _ if kind.ends_with('~') => kind.replace('~', self.letter).into(),
            _ => kind.into(),
        };
        Written { name, kind, out: at.is_some_and(|i| w.as_bytes()[i] == b'>') }
    }
}

impl Set {
    /// How a programmer would have written `v`. `None` if this is not a value of the set.
    pub fn name(&self, v: u32) -> Option<String> {
        if let Some(n) = self.values.iter().find(|x| x.1 == v) {
            return Some(n.0.into());
        }
        if !self.combine || v == 0 {
            return None;
        }
        let (mut left, mut names) = (v, vec![]);
        for (n, bit) in &self.values {
            if v & bit == *bit {
                left &= !bit;
                names.push(*n);
            }
        }
        (left == 0).then(|| names.join(" | "))
    }
}

#[derive(Default)]
struct Table {
    sigs: HashMap<String, Sig>,
    sets: HashMap<&'static str, &'static Set>,
    sizes: HashMap<&'static str, (u32, u32)>,
}

pub fn sig(name: &str) -> Option<&'static Sig> {
    TABLE.sigs.get(name)
}

pub fn set(name: &str) -> Option<&'static Set> {
    TABLE.sets.get(name).copied()
}

/// Functions that programs commonly import by number; these numbers never change.
pub fn by_number(dll: &str, n: u16) -> Option<&'static str> {
    let list: &[(u16, &str)] = match dll {
        "ws2_32" | "wsock32" => WINSOCK,
        "oleaut32" => AUTOMATION,
        _ => return None,
    };
    list.iter().find(|x| x.0 == n).map(|x| x.1)
}

const WINSOCK: &[(u16, &str)] = &[
    (1, "accept"), (2, "bind"), (3, "closesocket"), (4, "connect"), (5, "getpeername"), (6, "getsockname"), (7, "getsockopt"), (8, "htonl"), (9, "htons"), (10, "ioctlsocket"),
    (11, "inet_addr"), (12, "inet_ntoa"), (13, "listen"), (14, "ntohl"), (15, "ntohs"), (16, "recv"), (17, "recvfrom"), (18, "select"), (19, "send"), (20, "sendto"),
    (21, "setsockopt"), (22, "shutdown"), (23, "socket"), (51, "gethostbyaddr"), (52, "gethostbyname"), (57, "gethostname"), (111, "WSAGetLastError"), (112, "WSASetLastError"), (115, "WSAStartup"), (116, "WSACleanup"), (151, "__WSAFDIsSet"),
];
const AUTOMATION: &[(u16, &str)] = &[
    (2, "SysAllocString"), (3, "SysReAllocString"), (4, "SysAllocStringLen"), (5, "SysReAllocStringLen"), (6, "SysFreeString"), (7, "SysStringLen"), (8, "VariantInit"), (9, "VariantClear"), (10, "VariantCopy"), (11, "VariantCopyInd"), (12, "VariantChangeType"),
];

/// Size of a structure in 32 or 64-bit code.
pub fn size(ty: &str, ptr: usize) -> Option<u32> {
    if let Some(d) = crate::re::types::win32::lib(ptr as u8).get(ty) {
        return Some(d.size).filter(|&n| n > 0);
    }
    TABLE.sizes.get(ty).map(|s| if ptr == 8 { s.1 } else { s.0 })
}

static TABLE: LazyLock<Table> = LazyLock::new(|| {
    let mut t = Table::default();
    for line in include_str!("calls.txt").lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        let mut words = line.split(' ');
        match words.next().unwrap_or_default() {
            kind @ ("set" | "flags") => {
                let name = words.next().unwrap_or_default();
                let values = words.filter_map(|w| w.split_once('=')).filter_map(|(n, v)| Some((n, number(v)?))).collect();
                // The table lives as long as the program.
                t.sets.insert(name, Box::leak(Box::new(Set { title: name, combine: kind == "flags", values })));
            }
            "size" => {
                if let (Some(n), Some(a), Some(b)) = (words.next(), words.next().and_then(number), words.next().and_then(number)) {
                    t.sizes.insert(n, (a, b));
                }
            }
            _ => {
                let cdecl = line.starts_with("cdecl ");
                let Some((name, text)) = line.trim_start_matches("cdecl ").split_once('(') else { continue };
                let both: &[&'static str] = if name.ends_with("[AW]") { &["A", "W"] } else { &[""] };
                for letter in both {
                    let mut sig = Sig { params: vec![], cdecl, text, letter };
                    sig.params = sig.written().map(|w| param(w.kind, &t.sets)).collect();
                    t.sigs.insert(format!("{}{letter}", name.trim_end_matches("[AW]")), sig);
                }
            }
        }
    }
    t
});

fn number(s: &str) -> Option<u32> {
    match s.strip_prefix("0x") {
        Some(h) => u32::from_str_radix(h, 16).ok(),
        None => s.parse().ok(),
    }
}

fn param(kind: Cow<'static, str>, sets: &HashMap<&str, &'static Set>) -> Param {
    let kind = match kind {
        Cow::Borrowed(k) => k,
        Cow::Owned(k) => k.leak(),
    };
    let (kind, rest) = kind.split_at(1);
    match kind {
        "s" | "w" => Param::Text(kind == "w", rest.trim_start_matches(':')),
        "n" | "z" => Param::Number,
        "q" => Param::Wide,
        "#" => sets.get(rest).map_or(Param::Any, |s| Param::Set(s)),
        "&" => Param::Role(rest),
        "*" => Param::To(rest),
        _ => Param::Any,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_is_well_formed() {
        assert!(TABLE.sigs.len() > 3000, "{}", TABLE.sigs.len());
        let params = || TABLE.sigs.values().flat_map(|s| &s.params);
        assert!(params().all(|p| !matches!(p, Param::Set(s) if s.values.is_empty())));
        let unknown: std::collections::BTreeSet<_> = params().filter_map(|p| if let Param::To(t) = p { Some(*t) } else { None }).filter(|t| size(t, 4).is_none() || size(t, 8).is_none()).collect();
        assert!(unknown.is_empty(), "no size of {unknown:?}");
        for line in include_str!("calls.txt").lines().filter(|l| l.contains('(') && !l.starts_with(['#', ' '])) {
            for w in line.split(['(', ' ', ')', '=', '>', '!']).filter_map(|w| w.strip_prefix('#')) {
                assert!(w == "ERROR" || set(w).is_some(), "{line}: no set {w}");
            }
            for w in line.split(['(', ')']).nth(1).unwrap().split(' ').filter(|w| !w.is_empty() && *w != "...") {
                let kind = w.split_once(['=', '>']).map_or(w, |w| w.1);
                assert!("., s, w, t, x, n, z, b, h, e, q, d, f".split(", ").any(|k| k == kind) || kind.starts_with(['#', '&', '*', '^']) || kind[1..].starts_with(':'), "{line}: {w}");
                assert!(kind != "d" || line.starts_with("cdecl "), "{line}: two stack slots that `slot` does not count");
            }
        }
    }

    /// Files import them by number, so that counting names misses them.
    #[test]
    fn what_has_a_number_is_in_the_table() {
        let missing: Vec<_> = WINSOCK.iter().chain(AUTOMATION).filter(|f| sig(f.1).is_none()).collect();
        assert!(missing.is_empty(), "{missing:?}");
        assert_eq!(sig("recv").unwrap().written().map(|w| w.out).collect::<Vec<_>>(), [false, true, false, false]);
        assert!(sig("recv").unwrap().returns().1);
    }

    #[test]
    fn a_line_with_and_without_its_optional_parts() {
        let sig = |text, letter| Sig { params: vec![], cdecl: false, text, letter };
        let read = |s: &Sig| s.written().map(|w| (w.name, w.kind.to_string(), w.out)).collect::<Vec<_>>();
        assert_eq!(read(&sig("t #DISP *MSG~)", "W")), [("", "w".into(), false), ("", "#DISP".into(), false), ("", "*MSGW".into(), false)]);
        let named = sig("path=t event=t:event size>^DWORD ...) -> h!", "A");
        assert_eq!(read(&named), [("path", "s".into(), false), ("event", "s:event".into(), false), ("size", "^DWORD".into(), true)]);
        assert!(named.open() && !sig("s s) -> n", "").open());
        assert!(matches!(named.returns(), (Some(Written { kind: Cow::Borrowed("h"), .. }), true)));
        assert!(matches!(sig("s s) -> n", "").returns(), (Some(Written { kind: Cow::Borrowed("n"), .. }), false)));
        assert!(matches!(sig("x)", "").returns(), (None, false)));
    }

    #[test]
    fn constants_read_as_written() {
        let Some(Param::Set(page)) = sig("VirtualAlloc").map(|s| s.params[3]) else { panic!() };
        assert_eq!(page.name(0x40).as_deref(), Some("PAGE_EXECUTE_READWRITE"));
        let Param::Set(mem) = sig("VirtualAlloc").unwrap().params[2] else { panic!() };
        assert_eq!(mem.name(0x3000).as_deref(), Some("MEM_COMMIT | MEM_RESERVE"));
        assert_eq!(mem.name(0x3001), None);
        assert_eq!(sig("CreateWindowExW").unwrap().params.len(), 12);
        assert_eq!(sig("RegisterClassExA").unwrap().params[0], Param::To("WNDCLASSEXA"));
        assert_eq!(sig("SetFilePointerEx").unwrap().slot(4), 5);
    }
}
