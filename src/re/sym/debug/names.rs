//! Readable names from mangled ones, kept short.
use super::msvc::{self, Parts};
use std::fmt::{self, Write};

/// Compilers stop at 4096 characters. Longer names are not worth the time, and usually hostile.
const LONGEST: usize = 4096;

/// Demangle, with the signature or type apart from the name.
pub fn parts(raw: &str) -> Option<Parts> {
    // Pointers to imported functions keep the mangled name of the function.
    let raw = raw.strip_prefix("__imp_").unwrap_or(raw);
    if raw.len() > LONGEST || !raw.starts_with(['?', '_', '.', 'R', 'Z']) {
        return None;
    }
    if raw.starts_with(['?', '.']) {
        let p = msvc::demangle(raw)?;
        return Some(Parts { name: compact(&p.name), detail: compact(&p.detail) });
    }
    // ELF: `name@plt`, `name@@GLIBCXX_3.4`.
    let (raw, version) = raw.split_at(raw.find('@').unwrap_or(raw.len()));
    let tail = if version == "@plt" { version } else { "" };
    if let Ok(d) = rustc_demangle::try_demangle(raw) {
        // The alternate form leaves out the hash.
        let mut w = Limited::default();
        write!(w, "{d:#}").ok()?;
        return Some(Parts { name: compact(&w.0) + tail, detail: String::new() });
    }
    // Mach-O puts an underscore in front of everything.
    let raw = if raw.starts_with("__Z") { &raw[1..] } else { raw };
    if !raw.starts_with("_Z") {
        return None;
    }
    // GCC and LLVM append things such as `.cold` and `.constprop.0`.
    let raw = raw.split_once('.').map_or(raw, |r| r.0);
    let symbol = cpp_demangle::BorrowedSymbol::with_tail_and_options(raw.as_bytes(), &cpp_demangle::ParseOptions::default().recursion_limit(96)).ok().filter(|s| s.1.is_empty())?.0;
    let text = |options: cpp_demangle::DemangleOptions| {
        let mut w = Limited::default();
        symbol.structured_demangle(&mut w, &options.recursion_limit(96)).ok().map(|_| w.0)
    };
    let name = text(cpp_demangle::DemangleOptions::new().no_params().no_return_type())?;
    // The full form is `return name(params)`; what is around the name is its signature.
    let detail = text(cpp_demangle::DemangleOptions::new()).and_then(|f| f.contains(&name).then(|| f.replacen(&name, " ", 1))).unwrap_or_default();
    Some(Parts { name: compact(&name) + tail, detail: compact(detail.trim()) })
}

/// A string that refuses to grow without end.
#[derive(Default)]
struct Limited(String);

impl Write for Limited {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        if self.0.len() + s.len() > 1 << 16 {
            return Err(fmt::Error);
        }
        self.0.push_str(s);
        Ok(())
    }
}

/// 32-bit Windows decorates C names: `_name`, `_name@8`, `@name@8`.
pub fn undecorate(raw: &str) -> &str {
    let Some(name) = raw.strip_prefix(['_', '@']) else { return raw };
    match name.rsplit_once('@') {
        Some((n, size)) if !n.is_empty() && size.bytes().all(|c| c.is_ascii_digit()) => n.trim_end_matches('@'),
        _ if raw.starts_with('_') && !name.is_empty() => name,
        _ => raw,
    }
}

/// Names the compiler or linker made up for its own use.
pub fn junk(name: &str) -> bool {
    const PREFIXES: &[&str] = &["$LN", "$L", "$pdata$", "$unwind$", "$chain$", "$cppxdata$", "$stateUnwindMap$", "$tryMap$", "$handlerMap$", "$ip2state$", "$xdatasym", "__NULL_IMPORT_DESCRIPTOR", "\x7f", "LNK4", "anon.", ".L", "$d", "$x", "$t", "$a"];
    const SUFFIXES: &[&str] = &["_NULL_THUNK_DATA", "_NULL_THUNK_DATA_DLA"];
    name.is_empty() || PREFIXES.iter().any(|p| name.starts_with(p) && (p.len() > 2 || name.len() == 2 || name[2..].starts_with(|c: char| c.is_ascii_digit() || c == '.'))) || SUFFIXES.iter().any(|s| name.ends_with(s))
}

/// `__real@3ff0000000000000`: a floating point constant the compiler pooled.
pub fn pooled(name: &str) -> Option<String> {
    let hex = name.strip_prefix("__real@").or_else(|| name.strip_prefix("_real@"))?;
    let n = u64::from_str_radix(hex, 16).ok()?;
    match hex.len() {
        8 => Some(format!("{:?}f", f32::from_bits(n as u32))),
        16 => Some(format!("{:?}", f64::from_bits(n))),
        _ => None,
    }
}

/// The same name with the parts nobody reads left out: default allocators and the like,
/// `class` and `struct`, and rustc's spelling of its own types. `enum2$<…>` and so on are
/// how rustc has to write them for debuggers that only know C++.
pub fn compact(name: &str) -> String {
    let short = full(name);
    if short.len() <= 160 || name.len() > LONGEST {
        return cut(short);
    }
    // Still long: give up the innermost arguments first.
    (0..4).rev().map(|d| squeeze(name, d)).find(|s| s.len() <= 160).unwrap_or_else(|| cut(squeeze(name, 0)))
}

/// The start of a text too long to show.
pub fn cut(mut s: String) -> String {
    if s.len() > 160 && let Some((i, _)) = s.char_indices().nth(160) {
        s.truncate(i);
        s.push('…');
        s.shrink_to_fit();
    }
    s
}

/// `compact`, but never leaving out what tells two names apart.
pub fn full(name: &str) -> String {
    if name.len() <= LONGEST && (name.contains(['<', ' ', '$']) || name.contains("::__1::") || name.contains("__cxx11")) { squeeze(name, usize::MAX) } else { name.into() }
}

fn squeeze(name: &str, deepest: usize) -> String {
    const DEFAULTS: &[&str] = &["std::allocator<", "std::char_traits<", "std::less<", "std::equal_to<", "std::hash<", "std::default_delete<", "alloc::alloc::Global"];
    const WORDS: &[&str] = &["class ", "struct ", "enum ", "union ", "__cdecl ", "__thiscall ", "__stdcall ", "__ptr64 ", "__ptr64", "__1::", "__cxx11::"];
    struct Open {
        /// Where the name before `<` starts, the first argument, and the current one.
        name: usize,
        first: usize,
        arg: usize,
        /// Brackets of other kinds open inside this argument.
        round: i32,
    }
    let ident = |c: char| c.is_alphanumeric() || matches!(c, '_' | '$' | ':' | '~');
    let mut out = String::with_capacity(name.len());
    let mut open: Vec<Open> = vec![];
    let mut rest = name;
    let finish = |out: &mut String, o: &Open| {
        let arg = out[o.arg..].trim();
        if o.arg > o.first && DEFAULTS.iter().any(|d| arg.starts_with(d)) {
            out.truncate(o.arg);
            let n = out.trim_end().trim_end_matches(',').len();
            out.truncate(n);
        } else {
            out.truncate(out.trim_end().len());
        }
    };
    while let Some(c) = rest.chars().next() {
        let fresh = !out.ends_with(ident) || out.ends_with(':');
        if fresh && let Some(w) = WORDS.iter().find(|w| rest.starts_with(**w)) {
            rest = &rest[w.len()..];
            continue;
        }
        if fresh && rest.starts_with("operator") {
            // `operator<`, `operator->` and friends do not open or close anything,
            // but in `operator<<int>` the last one does.
            let run = rest[8..].find(|c: char| !"<>=-*".contains(c)).unwrap_or(rest.len() - 8);
            let more = !rest[8 + run..].is_empty() && !rest[8 + run..].starts_with(['(', ' ']);
            let n = 8 + run - (run > 1 && more && rest[..8 + run].ends_with('<')) as usize;
            out.push_str(&rest[..n]);
            rest = &rest[n..];
            continue;
        }
        rest = &rest[c.len_utf8()..];
        match c {
            '<' => {
                let name = out.trim_end_matches(ident).len();
                out.push('<');
                let at = out.len();
                open.push(Open { name, first: at, arg: at, round: 0 });
            }
            '(' | '[' | '{' => {
                if let Some(o) = open.last_mut() {
                    o.round += 1;
                }
                out.push(c);
            }
            ')' | ']' | '}' => {
                if let Some(o) = open.last_mut() {
                    o.round -= 1;
                }
                out.push(c);
            }
            ',' if open.last().is_some_and(|o| o.round <= 0) => {
                let o = open.last_mut().unwrap();
                finish(&mut out, o);
                if out.len() > o.first {
                    out.push_str(", ");
                }
                o.arg = out.len();
                rest = rest.trim_start_matches(' ');
            }
            '>' if !out.ends_with('-') && !open.is_empty() => {
                let o = open.pop().unwrap();
                finish(&mut out, &o);
                if out.ends_with(", ") {
                    out.truncate(out.len() - 2);
                }
                if open.len() >= deepest {
                    out.truncate(o.first);
                    out.push('…');
                }
                out.push('>');
                rename(&mut out, o.name, o.first);
            }
            _ => out.push(c),
        }
    }
    if out.contains('$') { ["str", "vtable", "vtable_type"].iter().fold(out.replace("never$", "!"), |o, w| o.replace(&format!("{w}$"), w)) } else { out }
}

/// Give a finished `name<args>` its everyday spelling.
fn rename(out: &mut String, start: usize, first: usize) {
    let args = &out[first..out.len() - 1];
    let new = match &out[start..first - 1] {
        "std::basic_string" => match args {
            "char" => "std::string".into(),
            "wchar_t" => "std::wstring".into(),
            _ => return,
        },
        "std::basic_string_view" => match args {
            "char" => "std::string_view".into(),
            "wchar_t" => "std::wstring_view".into(),
            _ => return,
        },
        "ref$" => format!("&{args}"),
        "ref_mut$" => format!("&mut {args}"),
        "ptr_const$" => format!("*const {args}"),
        "ptr_mut$" => format!("*mut {args}"),
        "slice2$" | "slice$" => format!("[{args}]"),
        "tuple$" => format!("({args})"),
        "enum2$" | "enum$" => args.into(),
        "dyn$" => format!("dyn {}", split(args).join(" + ")),
        "assoc$" => split(args).join(" = "),
        // The type a method belongs to, and the trait if it comes from one.
        "impl$" => format!("<{}>", split(args).join(" as ")),
        "array$" => match args.rsplit_once(", ") {
            Some((t, n)) => format!("[{t}; {n}]"),
            None => return,
        },
        _ => return,
    };
    out.truncate(start);
    out.push_str(&new);
}

/// Arguments between the outermost commas.
fn split(args: &str) -> Vec<&str> {
    let (mut out, mut from, mut depth) = (vec![], 0, 0);
    for (i, c) in args.char_indices() {
        match c {
            '<' | '(' | '[' => depth += 1,
            '>' if !args[..i].ends_with('-') => depth -= 1,
            ')' | ']' => depth -= 1,
            ',' if depth == 0 => {
                out.push(args[from..i].trim());
                from = i + 1;
            }
            _ => {}
        }
    }
    out.push(args[from..].trim());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(raw: &str) -> String {
        parts(raw).map_or("-".into(), |p| p.name)
    }
    fn both(raw: &str) -> String {
        parts(raw).map_or("-".into(), |p| format!("{} : {}", p.name, p.detail))
    }

    #[test]
    fn msvc_names_and_signatures() {
        for (raw, want) in [
            ("?foo@@YAHXZ", "foo : int ()"),
            ("?bar@ns@@YAXHPEBD@Z", "ns::bar : void (int, const char*)"),
            ("??0Foo@ns@@QEAA@XZ", "ns::Foo::Foo : ()"),
            ("??1Foo@ns@@UEAA@XZ", "ns::Foo::~Foo : ()"),
            ("??_7Foo@@6B@", "Foo::`vftable' : "),
            ("??_7Foo@@6BBase@@@", "Foo::`vftable' for Base : "),
            ("??_R4Foo@@6B@", "Foo::`RTTI Complete Object Locator' : "),
            ("??_R0?AVFoo@@@8", "Foo `RTTI Type Descriptor' : "),
            ("??_R1A@?0A@EA@Foo@@8", "Foo::`RTTI Base Class Descriptor' : "),
            ("?g_x@@3HA", "g_x : int"),
            ("?table@@3QBHB", "table : const int* const"),
            ("?cb@@3P6AHPEAX@ZEA", "cb : int (*)(void*)"),
            ("??BFoo@@QEBAHXZ", "Foo::operator int : int ()"),
            ("??MFoo@@QEBA_NAEBV0@@Z", "Foo::operator< : bool (const Foo&)"),
            ("??$max@H@std@@YAAEBHAEBH0@Z", "std::max<int> : const int& (const int&, const int&)"),
            ("?size@?$basic_string@DU?$char_traits@D@std@@V?$allocator@D@2@@std@@QEBA_KXZ", "std::string::size : unsigned __int64 ()"),
            ("?n@?1??f@@YAHXZ@4HA", "f::n : int"),
            ("?f@?A0x12345678@@YAXXZ", "`anonymous namespace'::f : void ()"),
            ("??__Eg@@YAXXZ", "`dynamic initializer for 'g'' : runs at start or exit"),
            (".?AVFoo@ns@@", "ns::Foo : type descriptor"),
            ("??_C@_0M@LACCCNMM@hello?5world?$AA@", "\"hello world\" : string"),
            ("??_C@_0BG@KEINJHAP@a?5literal?5with?5spaces@", "\"a literal with spaces\" : string"),
            ("??_C@_0CK@AAAAAAAA@0123456789012345678901234567890@", "\"0123456789012345678901234567890…\" : string"),
            ("??_C@_15KNBIKKIN@?$AAA?$AAB?$AA?$AA@", "L\"AB\" : string"),
            ("?vf@Foo@@W7EAAXXZ", "Foo::vf `adjustor' : void ()"),
        ] {
            assert_eq!(both(raw), want, "{raw}");
        }
    }

    #[test]
    fn itanium_and_rust_names() {
        for (raw, want) in [
            ("_Z3fooiPKc", "foo : (int, char const*)"),
            ("__ZN2ns3Foo3barEv", "ns::Foo::bar : ()"),
            ("_ZNKSt6vectorIiSaIiEE4sizeEv", "std::vector<int>::size : () const"),
            ("_ZTV3Foo", "vtable for Foo : "),
            ("_ZN4core3fmt5write17h0123456789abcdefE", "core::fmt::write : "),
            ("_ZN4core3fmt5write17h0123456789abcdefE.llvm.123", "core::fmt::write : "),
            ("_RNvC6_123foo3bar", "123foo::bar : "),
            ("_ZNSt6vectorIiSaIiEE4sizeEv@@GLIBCXX_3.4", "std::vector<int>::size : ()"),
            ("_Z3foov@plt", "foo@plt : ()"),
        ] {
            assert_eq!(both(raw), want, "{raw}");
        }
        for plain in ["", "main", "_main", "__security_cookie", "RtlInitUnicodeString", "?", "??", "??_", "_Z", "_R", "ZwClose", ".text", "_ZZZZ"] {
            assert_eq!(name(plain), "-", "{plain}");
        }
    }

    #[test]
    fn compact_forms() {
        for (long, short) in [
            ("std::map<int,std::basic_string<char,std::char_traits<char>,std::allocator<char> >,std::less<int>,std::allocator<std::pair<int const ,int> > >", "std::map<int, std::string>"),
            ("class std::vector<struct Foo,class std::allocator<struct Foo> >::size", "std::vector<Foo>::size"),
            ("Foo::operator<", "Foo::operator<"),
            ("Foo::operator<<int>", "Foo::operator<<int>"),
            ("Foo::operator->", "Foo::operator->"),
            ("std::operator<<<std::char_traits<char> >", "std::operator<<<std::char_traits<char>>"),
            ("alloc::vec::Vec<enum2$<core::option::Option<ref$<str$> > >,alloc::alloc::Global>::push", "alloc::vec::Vec<core::option::Option<&str>>::push"),
            ("core::ptr::drop_in_place<tuple$<array$<u8,4>,slice2$<u16> > >", "core::ptr::drop_in_place<([u8; 4], [u16])>"),
            ("a > b", "a > b"),
            ("impl$<alloc::vec::Vec<u8,alloc::alloc::Global>, core::fmt::Debug>::vtable$", "<alloc::vec::Vec<u8> as core::fmt::Debug>::vtable"),
            ("ptr_const$<dyn$<core::ops::Fn<tuple$<u8,u16>,assoc$<Output,u8> >,core::marker::Send> >", "*const dyn core::ops::Fn<(u8, u16), Output = u8> + core::marker::Send"),
            ("<unnamed-tag>", "<unnamed-tag>"),
        ] {
            assert_eq!(compact(long), short);
        }
        let deep = format!("{}int{}", "Outer<Inner<".repeat(40), ">>".repeat(40));
        assert!(compact(&deep).len() <= 160, "{}", compact(&deep));
        assert!(compact(&"tuple$<".repeat(20000)).chars().count() <= 161);
    }

    #[test]
    fn decorations_and_junk() {
        assert_eq!(["_main", "_CreateFileW@28", "@fast@8", "plain", "_", "@x"].map(undecorate), ["main", "CreateFileW", "fast", "plain", "_", "@x"]);
        assert!(["$LN12", "$pdata$main", "\x7fKERNEL32_NULL_THUNK_DATA", ""].iter().all(|n| junk(n)));
        assert!(["main", "$start", "$data", "anonymous", "LNKfoo"].iter().all(|n| !junk(n)));
        assert_eq!(pooled("__real@3ff0000000000000").as_deref(), Some("1.0"));
        assert_eq!(pooled("__real@3f000000").as_deref(), Some("0.5f"));
    }

    /// Names that would take gigabytes to write out, or a very deep stack.
    #[test]
    fn hostile_names_are_refused_quickly() {
        let t = std::time::Instant::now();
        let mut bombs = vec![
            format!("?x@@3{}HA", "PEA".repeat(2000)),
            format!("?x@@3{}", "V?$A@".repeat(1500)),
            format!("?f@@YAX{}", "P6AX".repeat(1500)),
            format!("?f@@YAX{}{}@Z", "V?$A@".repeat(1), "0".repeat(5000)),
            format!("_Z{}", "N".repeat(8000)),
            format!("_Z1f{}i", "P".repeat(8000)),
            format!("_ZN{}E", "1aIi".repeat(1500)),
            format!("_R{}", "NvNv".repeat(1500)),
            format!("_RNvC1a{}", "I".repeat(5000)),
            "?".repeat(8000),
        ];
        // Each parameter is a function taking the one before it ten times over.
        let mut s = String::from("?f@@YAXP6AXHH@Z");
        for i in 0..9 {
            s += &format!("P6AX{}@Z", i.to_string().repeat(10));
        }
        bombs.push(s + &"9".repeat(4000) + "@Z");
        // The same through Itanium substitutions.
        bombs.push(format!("_Z1fPFviiE{}", "PFvS_S_S_S_S_S_E".repeat(400)));
        for b in &bombs {
            if let Some(p) = parts(b) {
                assert!(p.name.len() < 1 << 17);
            }
        }
        // Every short corruption of a real name.
        let real = "?size@?$basic_string@DU?$char_traits@D@std@@V?$allocator@D@2@@std@@QEBA_KP6AHPEAX@Z0@Z";
        for i in 0..real.len() {
            parts(&real[..i]);
            for c in ["?", "@", "$", "0", "9", "A", "Z", "_"] {
                parts(&format!("{}{c}{}", &real[..i], &real[i + 1..]));
            }
        }
        assert!(t.elapsed().as_secs() < 10, "{:?}", t.elapsed());
    }
}
