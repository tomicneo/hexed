//! One signature for every function, and calls put into words.
use super::{
    eval::Values,
    phrase::{Link, Tone, Word},
    sym::derive::api,
    types::{Kind, Origin, Prim, Type, Types, parse, win32},
};
use crate::{
    core::ask::{Ask, Part, Template},
    dbg::{Entry, What},
};
use iced_x86::Register;
use std::{collections::BTreeMap, sync::Arc};

#[derive(Clone, PartialEq, Debug)]
pub struct Sig {
    pub name: String,
    pub ret: Form,
    /// The type behind it, as far as somebody wrote it down.
    pub returns: Option<Type>,
    /// In 32-bit code one for each word on the stack.
    pub params: Vec<Arg>,
    /// Failure sets the thread's last error.
    pub last_error: bool,
    /// Who removes the arguments in 32-bit code. `Unknown` for 64-bit code, where nobody has to.
    pub bits32: Conv,
    pub origin: Origin,
}

/// Signatures of a file's functions, by address.
pub type Sigs = BTreeMap<u64, Arc<Sig>>;

#[derive(Clone, PartialEq, Debug)]
pub struct Arg {
    /// Empty where it is the rest of the one before, which takes two words of the stack.
    pub name: String,
    pub form: Form,
    /// The type behind it, as far as somebody wrote it down.
    pub ty: Option<Type>,
    /// Filled in by the function.
    pub out: bool,
}

const NONE: u8 = u8::MAX;

impl Arg {
    /// Whether it is the second half of the one before, on the stack of 32-bit code.
    pub fn goes_on(&self) -> bool {
        self.name.is_empty()
    }
    /// Whether it is not one argument but stands for any number of further ones, as in `printf`.
    /// There is one at most, at the end.
    pub fn more(&self) -> bool {
        self.name == MORE
    }
    fn new(name: &str, form: Form) -> Self {
        Self { name: name.into(), form, ty: None, out: false }
    }
    fn rest() -> Self {
        Self::new("", Form::Any)
    }
}

const MORE: &str = "...";

/// How a value is read.
#[derive(Clone, PartialEq, Debug, Default)]
pub enum Form {
    /// As wide as a register.
    #[default]
    Any,
    /// Not wider than 32 bits, so that the rest of a register means nothing.
    Number,
    /// Of 4 or 8 bytes, which 64-bit code passes in registers of their own.
    Float(u8),
    Text,
    Wide,
    Handle,
    Status,
    Bool,
    /// Name of the set of constants. `ERROR` stands for the error codes of Windows.
    Flags(&'static str),
    /// Pointer to a type.
    To(String),
    /// The function returns nothing.
    Nothing,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Conv {
    Caller,
    /// This many bytes.
    Callee(u16),
    /// The function too, but two at most are in ecx and edx instead: which ones, or `NONE`.
    Fast(u16, [u8; 2]),
    #[default]
    Unknown,
}

/// The signature of a Windows function, from the table in `sym/derive/calls.txt`.
/// Called by `Evidence::sig` for names that nothing better is known about.
pub fn windows(name: &str, bits: u32) -> Option<Sig> {
    let name = name.rsplit_once('!').map_or(name, |n| n.1);
    let name = name.strip_prefix("__imp_").unwrap_or(name);
    let known = |n: &str| api::sig(n).map(|s| (n.to_string(), s));
    let (name, sig) = known(name)
        // `_CreateFileW@28`, as 32-bit code decorates it.
        .or_else(|| known(name.strip_prefix('_')?.rsplit_once('@')?.0))
        // The same function by another name: ntdll's `Zw`, psapi's `K32`, and what api sets of the runtime add.
        .or_else(|| known(&format!("Nt{}", name.strip_prefix("Zw")?)))
        .or_else(|| known(name.strip_prefix("K32").or(name.strip_prefix("_o_"))?))?;
    let (ret, last_error) = sig.returns();
    let mut params = vec![];
    for w in sig.written() {
        params.push(Arg { out: w.out, ..Arg::new(w.name, form(&w.kind)) });
        if bits == 32 && matches!(&*w.kind, "q" | "d") {
            params.push(Arg::rest());
        }
    }
    let bits32 = conv(bits, !sig.cdecl, params.len());
    params.extend(sig.open().then(|| Arg::new(MORE, Form::Any)));
    Some(Sig { name, ret: ret.map_or(Form::Nothing, |r| form(&r.kind)), returns: None, params, last_error, bits32, origin: Origin::Known })
}

fn conv(bits: u32, callee: bool, slots: usize) -> Conv {
    match (bits, callee) {
        (32, true) => Conv::Callee(slots as u16 * 4),
        (32, false) => Conv::Caller,
        _ => Conv::Unknown,
    }
}

fn form(kind: &str) -> Form {
    match kind.split_at(1) {
        ("n" | "x", _) => Form::Number,
        ("s", _) => Form::Text,
        ("w", _) => Form::Wide,
        ("h", _) => Form::Handle,
        ("e", _) => Form::Status,
        ("b", _) => Form::Bool,
        ("f", _) => Form::Float(4),
        ("d", _) => Form::Float(8),
        ("#", set) => api::set(set).map_or(Form::Flags("ERROR"), |s| Form::Flags(s.title)),
        ("*" | "^", to) => Form::To(to.into()),
        _ => Form::Any,
    }
}

/// Read a C prototype such as `int check(char *key, int len)`.
/// Called by `know::assemble` for `Project::protos`, and by `session::act` before it keeps one.
pub fn parse(prototype: &str, types: &Types, bits: u32) -> Result<Sig, String> {
    let words = words(prototype)?;
    let (mut callee, mut this, mut fast, mut status) = (false, false, false, false);
    let mut front = vec![];
    let mut at = 0;
    // Up to the name, which the parameters follow.
    let name = loop {
        let Some(&w) = words.get(at) else { return Err("Write a function with its arguments, such as int check(char *key, int len)".into()) };
        let group = words.get(at + 1) == Some(&"(");
        match w {
            "__stdcall" | "_stdcall" | "WINAPI" | "APIENTRY" | "APIPRIVATE" | "NTAPI" | "CALLBACK" | "PASCAL" | "WSAAPI" | "STDMETHODCALLTYPE" | "STDAPICALLTYPE" => callee = true,
            "__thiscall" => (callee, this) = (true, true),
            "__fastcall" if bits == 32 => (callee, fast) = (true, true),
            "__vectorcall" if bits == 32 => return Err(format!("{w} passes arguments in registers of its own, which is not supported in 32-bit code")),
            // `STDAPI name(` and `STDAPI_(BOOL) name(`.
            "STDAPI" => (callee, status) = (true, true),
            "STDAPI_" if group => {
                let end = after(&words, at + 1)?;
                front.extend(&words[at + 2..end - 1]);
                (callee, at) = (true, end);
                continue;
            }
            _ if decoration(w) => {
                at = if group { after(&words, at + 1)? } else { at + 1 };
                continue;
            }
            "(" => return Err("Write the function's name before the (".into()),
            _ if group && word(w) && !TYPE.contains(&w) => break w,
            _ => front.push(w),
        }
        at += 1;
    };
    let end = after(&words, at + 1)?;
    if let Some(more) = words[end..].iter().find(|w| !matches!(**w, ";" | "const" | "noexcept" | "override" | "final" | "volatile") && !decoration(w)) {
        return Err(format!("Nothing can follow the arguments, but there is {more}"));
    }
    if front.is_empty() && !status {
        return Err("Write what it returns first, such as int or void".into());
    }
    let mut sig = Sig { name: name.into(), ret: if status { Form::Status } else { Form::Nothing }, returns: None, params: vec![], last_error: false, bits32: Conv::Unknown, origin: Origin::User };
    if !front.is_empty() {
        let (ty, form) = of(&front, types)?;
        if !matches!(types.strip(&ty), Type::Prim(Prim::Void)) {
            // What does not fit into registers is written to where the caller says.
            let whole = matches!(form, Form::To(_)) && !matches!(types.strip(&ty), Type::Pointer(_));
            if whole && !(matches!(types.size_of(&ty), 1 | 2 | 4 | 8)) {
                sig.params.push(Arg { ty: Some(Type::Pointer(Box::new(ty.clone()))), out: true, ..Arg::new("result", form.clone()) });
            }
            (sig.ret, sig.returns) = (form, Some(ty));
        }
    }
    let inside = &words[at + 2..end - 1];
    let mut open = false;
    for p in split(inside) {
        if p == ["..."] {
            open = true;
            continue;
        }
        if p == ["void"] || p == ["VOID"] {
            continue;
        }
        let (mut arg, slots) = param(p, types, bits)?;
        if arg.name.is_empty() {
            arg.name = format!("arg{}", sig.params.iter().filter(|p| !p.goes_on()).count() + 1);
        }
        sig.params.push(arg);
        sig.params.extend((1..slots).map(|_| Arg::rest()));
    }
    // It is first, even before the place for what is returned.
    if let Some(at) = sig.params.iter().take(2).position(|p| p.name == "this") {
        sig.params.swap(0, at);
    } else if this {
        sig.params.insert(0, Arg::new("this", Form::Any));
    }
    // The object of a member function comes in a register.
    let slots = sig.params.len() - (bits == 32 && this) as usize;
    sig.bits32 = conv(bits, callee && !open, slots);
    if fast && !open {
        let whole = |t: &Type| matches!(types.strip(t), Type::Named(n) if types.get(n).is_some_and(|d| matches!(d.kind, Kind::Struct(_) | Kind::Union(_))));
        let one = |i: usize, p: &Arg| !p.goes_on() && !sig.params.get(i + 1).is_some_and(Arg::goes_on) && !matches!(p.form, Form::Float(_)) && !p.ty.as_ref().is_some_and(whole);
        let mut fit = sig.params.iter().enumerate().filter(|(i, p)| one(*i, p)).map(|(i, _)| i as u8);
        let registers = [(); 2].map(|_| fit.next().unwrap_or(NONE));
        sig.bits32 = Conv::Fast((slots - registers.iter().filter(|r| **r != NONE).count()) as u16 * 4, registers);
    }
    sig.params.extend(open.then(|| Arg::new(MORE, Form::Any)));
    Ok(sig)
}

/// Words that are part of a type and never a name.
const TYPE: &[&str] = &["const", "volatile", "struct", "union", "enum", "class", "unsigned", "signed", "int", "long", "short", "char", "bool", "float", "double", "void", "wchar_t", "__int8", "__int16", "__int32", "__int64", "CONST", "VOLATILE"];

fn word(w: &str) -> bool {
    w.starts_with(|c: char| c.is_alphabetic() || matches!(c, '_' | '$' | '?' | '~'))
}

/// What headers write around types that says nothing about them. It may have arguments of its own.
fn decoration(w: &str) -> bool {
    let annotation = w.len() > 2 && w.starts_with('_') && w.ends_with('_') && w.as_bytes()[1].is_ascii_uppercase();
    annotation
        || ["__in", "__out", "__drv_", "__deref", "__reserved", "__declspec", "__check", "__success", "_CRT", "_ACRT", "_VCRT", "DECLSPEC", "__unaligned", "__restrict", "__forceinline", "__inline", "__cdecl", "_cdecl", "__fastcall", "__vectorcall", "_WINSOCK_DEPRECATED"].iter().any(|p| w.starts_with(p)) && w != "__int64"
        || w.ends_with("API") && w.len() > 3 && w != "STDAPI"
        || w.ends_with("_LINKAGE")
        || matches!(w, "extern" | "static" | "inline" | "virtual" | "EXTERN_C" | "FORCEINLINE" | "IN" | "OUT" | "OPTIONAL" | "__callback" | "__analysis_noreturn" | "FAR" | "NEAR" | "WINAPIV" | "CDECL" | "UNALIGNED" | "RPC_ENTRY" | "NOT_BUILD_WINDOWS_DEPRECATE" | "WINADVAPI" | "\"C\"")
}

/// Whether an annotation says that the function writes there.
fn fills(w: &str) -> bool {
    w.starts_with("_Out") || w.starts_with("_Inout") || w.starts_with("__out") || w.starts_with("__inout") || matches!(w, "OUT" | "_COM_Outptr_" | "_Deref_out_")
}

fn words(text: &str) -> Result<Vec<&str>, String> {
    let (mut out, mut rest) = (vec![], text.trim_start());
    while let Some(c) = rest.chars().next() {
        let len = match c {
            '/' if rest.starts_with("/*") => {
                rest = rest.split_once("*/").map_or("", |r| r.1).trim_start();
                continue;
            }
            '/' if rest.starts_with("//") => {
                rest = rest.split_once('\n').map_or("", |r| r.1).trim_start();
                continue;
            }
            '.' if rest.starts_with("...") => 3,
            '"' => rest[1..].find('"').map(|n| n + 2).ok_or("A closing quote is missing")?,
            _ if c.is_alphanumeric() || matches!(c, '_' | '$' | '?' | '@' | '~' | ':') => rest.find(|c: char| !c.is_alphanumeric() && !matches!(c, '_' | '$' | '?' | '@' | '~' | ':')).unwrap_or(rest.len()),
            // What annotations are made of.
            _ => c.len_utf8(),
        };
        out.push(&rest[..len]);
        rest = rest[len..].trim_start();
    }
    Ok(out)
}

/// The index after the bracket that closes the one at `open`.
fn after(words: &[&str], open: usize) -> Result<usize, String> {
    let mut depth = 0;
    for (i, w) in words.iter().enumerate().skip(open) {
        depth += (*w == "(") as i32 - (*w == ")") as i32;
        if depth == 0 {
            return Ok(i + 1);
        }
    }
    Err("A closing ) is missing".into())
}

fn split<'a, 'b>(words: &'b [&'a str]) -> impl Iterator<Item = &'b [&'a str]> {
    let (mut round, mut pointed) = (0, 0);
    words
        .split(move |w| {
            round += matches!(*w, "(" | "[" | "{") as i32 - matches!(*w, ")" | "]" | "}") as i32;
            // Within others they compare: `_When_((count) < -1, …)`.
            pointed += (round == 0) as i32 * ((*w == "<") as i32 - (*w == ">") as i32);
            *w == "," && round == 0 && pointed == 0
        })
        .filter(|p| !p.is_empty())
}

/// One parameter, and how many words it takes on the stack of 32-bit code.
fn param(words: &[&str], types: &Types, bits: u32) -> Result<(Arg, usize), String> {
    let mut out = false;
    let mut left = vec![];
    let mut at = 0;
    while let Some(&w) = words.get(at) {
        if w == "=" {
            break;
        }
        if decoration(w) || fills(w) {
            out |= fills(w);
            at = if words.get(at + 1) == Some(&"(") && !matches!(w, "__cdecl" | "IN" | "OUT") { after(words, at + 1)? } else { at + 1 };
            continue;
        }
        left.push(w);
        at += 1;
    }
    // `int (*compare)(const void *, const void *)`
    if let Some(i) = left.iter().position(|w| *w == "(") {
        let name = left[i..].iter().find(|w| word(w) && !TYPE.contains(w) && !matches!(**w, "__stdcall" | "WINAPI" | "CALLBACK" | "NTAPI"));
        return Ok((Arg::new(name.map_or("", |n| n), Form::Any), 1));
    }
    let mut array = false;
    while left.last() == Some(&"]") {
        let open = left.iter().rposition(|w| *w == "[").ok_or("An opening [ is missing")?;
        left.truncate(open);
        array = true;
    }
    let named = left.last().is_some_and(|w| word(w) && !TYPE.contains(w)) && left[..left.len() - 1].iter().any(|w| !matches!(*w, "const" | "CONST" | "volatile" | "struct" | "union" | "enum" | "class"));
    let name = if named { left.pop().unwrap_or_default().to_string() } else { String::new() };
    if array || left.last() == Some(&"&") {
        left.retain(|w| *w != "&");
        left.push("*");
    }
    if left.is_empty() {
        return Err("An argument needs a type, such as int len".into());
    }
    let (ty, mut form) = of(&left, types)?;
    let constant = left.iter().any(|w| matches!(*w, "const" | "CONST")) || left[0].contains("PC");
    let (slots, by_place) = match types.strip(&ty) {
        Type::Pointer(to) => {
            // A pointer to a plain value that may be changed is there to be filled in.
            out |= !constant && !matches!(types.strip(to), Type::Prim(Prim::Char(_) | Prim::Void) | Type::Function | Type::Named(_));
            (1, true)
        }
        Type::Prim(_) => ((types.size_of(&ty) as usize).div_ceil(4), false),
        _ if bits == 64 => (1, !matches!(types.size_of(&ty), 1 | 2 | 4 | 8)),
        _ => ((types.size_of(&ty) as usize).div_ceil(4), false),
    };
    // A structure passed as it is.
    if !by_place && matches!(form, Form::To(_)) {
        form = Form::Any;
    }
    Ok((Arg { name, form, ty: Some(ty), out: out && by_place }, if bits == 32 { slots.max(1) } else { 1 }))
}

/// A type as written, and how a value of it is read.
fn of(words: &[&str], types: &Types) -> Result<(Type, Form), String> {
    let stars = words.iter().rev().take_while(|w| matches!(**w, "*" | "const" | "&")).filter(|w| **w != "const").count();
    let base: Vec<&str> = words.iter().copied().filter(|w| !matches!(*w, "const" | "volatile" | "CONST" | "VOLATILE" | "struct" | "union" | "enum" | "class" | "*" | "&")).collect();
    let name = base.concat();
    let text = format!("{}{}", base.join(" "), "*".repeat(stars));
    let ty = match parse::expr(&text, types) {
        Ok(t) => t,
        // Only an address passes, whatever it is that lies there.
        Err(_) if stars > 0 && base.len() == 1 => return Ok((Type::Pointer(Box::new(Type::Prim(Prim::Void))), Form::To(name + &"*".repeat(stars - 1)))),
        // Headers write the names of handles, pointers, callbacks and enumerations in capitals.
        Err(_) if stars == 0 && base.len() == 1 && (name == "va_list" || name.len() > 3 && !name.contains(char::is_lowercase)) => {
            return Ok((Type::Pointer(Box::new(Type::Prim(Prim::Void))), if name.starts_with('H') { Form::Handle } else { Form::Any }));
        }
        Err(e) => return Err(e),
    };
    let form = match (stars, name.as_str(), types.strip(&ty)) {
        (0, "HRESULT" | "NTSTATUS" | "SCODE", _) => Form::Status,
        (0, "LSTATUS" | "WSTATUS" | "WIN32_ERROR" | "RPC_STATUS" | "NET_API_STATUS", _) => Form::Flags("ERROR"),
        (_, _, Type::Pointer(to)) => match types.strip(to) {
            Type::Prim(Prim::Char(1)) => Form::Text,
            Type::Prim(Prim::Char(2)) => Form::Wide,
            Type::Prim(Prim::Void) | Type::Function => Form::Any,
            Type::Prim(p) if stars == 0 => Form::To(plain(*p).into()),
            Type::Named(n) if stars == 0 => Form::To(n.to_string()),
            _ => Form::To(name + &"*".repeat(stars.saturating_sub(1))),
        },
        (_, _, Type::Prim(Prim::Bool(_))) => Form::Bool,
        (_, _, Type::Prim(Prim::Float(n))) => Form::Float(*n),
        (_, _, Type::Prim(Prim::Hex(n))) if *n == types.ptr() && name.starts_with(['H', 'S']) && name != "SIZE_T" => Form::Handle,
        (_, _, t @ Type::Named(n)) => match types.get(n).map(|d| &d.kind) {
            Some(Kind::Struct(_) | Kind::Union(_)) => Form::To(n.to_string()),
            _ if types.size_of(t) <= 4 => Form::Number,
            _ => Form::Any,
        },
        (_, _, t) if types.size_of(t) <= 4 => Form::Number,
        _ => Form::Any,
    };
    Ok((ty, form))
}

fn plain(p: Prim) -> &'static str {
    match p {
        Prim::Int(1, _) => "BYTE",
        Prim::Int(2, true) => "short",
        Prim::Int(2, false) => "WORD",
        Prim::Int(4, true) => "int",
        Prim::Int(4, false) | Prim::Hex(4) => "DWORD",
        Prim::Int(_, true) => "LONGLONG",
        Prim::Int(..) => "ULONGLONG",
        Prim::Bool(4) => "BOOL",
        Prim::Bool(_) => "bool",
        Prim::Float(4) => "float",
        Prim::Float(_) => "double",
        Prim::Guid => "GUID",
        Prim::FileTime => "FILETIME",
        Prim::Hex(8) => "HANDLE",
        _ => "DWORD",
    }
}

/// Where an argument is when the call is made.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Home {
    Register(Register),
    /// So far from the stack pointer.
    Stack(u64),
}

/// Where argument `n` is, counted from 0.
pub fn home(n: usize, sig: Option<&Sig>, bits: u32) -> Home {
    if bits == 64 {
        // The first four have room on the stack all the same.
        return match [Register::RCX, Register::RDX, Register::R8, Register::R9].get(n) {
            Some(&r) => Home::Register(r),
            None => Home::Stack(n as u64 * 8),
        };
    }
    if let Some(Conv::Fast(_, registers)) = sig.map(|s| s.bits32) {
        return match registers.iter().position(|&r| r as usize == n) {
            Some(i) => Home::Register([Register::ECX, Register::EDX][i]),
            None => Home::Stack((n - registers.iter().filter(|&&r| (r as usize) < n).count()) as u64 * 4),
        };
    }
    match n.checked_sub(sig.is_some_and(member) as usize) {
        Some(slot) => Home::Stack(slot as u64 * 4),
        None => Home::Register(Register::ECX),
    }
}

/// Argument `n`, counted from 0. `entry`: the function begins here, else a call is about to be made.
/// Called for `arg(1)` in questions, by `eval::read` and by the card.
pub fn argument(n: usize, sig: Option<&Sig>, entry: bool, with: &dyn Values, bits: u32) -> Option<u64> {
    let size = bits as usize / 8;
    match home(n, sig, bits) {
        Home::Register(_) if sig.is_some_and(|s| apart(s, n, bits)) => None,
        Home::Register(r) => with.register(r),
        Home::Stack(by) => {
            let sp = with.register(if bits == 64 { Register::RSP } else { Register::ESP })?;
            // The return address is on top by then.
            let at = sp.wrapping_add(by + if entry { size as u64 } else { 0 });
            let mut out = [0; 8];
            (with.read(if bits == 64 { at } else { at as u32 as u64 }, &mut out[..size]) == size).then(|| u64::from_le_bytes(out))
        }
    }
}

/// Whether argument `n` is a number with a fraction in a register of its own, which nobody asks for
/// here. A further argument is in the usual one too.
fn apart(sig: &Sig, n: usize, bits: u32) -> bool {
    matches!(home(n, Some(sig), bits), Home::Register(_)) && sig.params.get(n).is_some_and(|p| matches!(p.form, Form::Float(_)))
}

/// The arguments of one call. Where any number can follow, those take its place that the format
/// text asks for; it stays if that is unknown or cut off. `text`: what argument `n` leads to.
pub fn arguments(sig: &Sig, bits: u32, text: &dyn Fn(usize, &Form) -> Option<String>) -> Vec<Arg> {
    let mut all = sig.params.clone();
    // What `scanf` fills in is not there yet.
    let Some(n) = all.len().checked_sub(2).filter(|_| all.last().is_some_and(Arg::more) && !sig.name.contains("scanf")) else { return all };
    let format = all[n].clone();
    let Some(t) = Some(n).filter(|_| matches!(format.form, Form::Text | Form::Wide) && !format.out).and_then(|n| text(n, &format.form)) else { return all };
    let more = all.pop();
    let sure = asked(&t, format.form == Form::Wide, bits, &mut all);
    all.extend(more.filter(|_| !sure));
    all
}

/// What `%d of %s` wants, each named as it is written there. `false` if there may be more.
fn asked(format: &str, wide: bool, bits: u32, out: &mut Vec<Arg>) -> bool {
    let mut rest = format;
    while let Some(at) = rest.find('%') {
        let one = &rest[at..];
        let Some(end) = one[1..].find(|c: char| !matches!(c, '-' | '+' | ' ' | '#' | '.' | '*' | '0'..='9' | 'h' | 'l' | 'L' | 'q' | 'j' | 'z' | 't' | 'w' | 'I')).map(|n| n + 1) else { return false };
        let letter = one[end..].chars().next().unwrap_or_default();
        rest = &one[end + letter.len_utf8()..];
        let length = one[1..end].trim_start_matches(|c: char| !c.is_ascii_alphabetic());
        if letter == '%' {
            continue;
        }
        out.extend(one[..end].matches('*').map(|_| Arg::new("*", Form::Number)));
        let long = matches!(length, "ll" | "L" | "q" | "j" | "I64") || bits == 64 && matches!(length, "z" | "t" | "I");
        let form = match letter {
            'd' | 'i' | 'u' | 'o' | 'x' | 'X' if !long => Form::Number,
            'c' | 'C' => Form::Number,
            'd' | 'i' | 'u' | 'o' | 'x' | 'X' | 'p' | 'n' | 'Z' => Form::Any,
            'e' | 'E' | 'f' | 'F' | 'g' | 'G' | 'a' | 'A' => Form::Float(8),
            // A capital one is of the other width than the format.
            's' | 'S' if matches!(length, "l" | "w") || length != "h" && wide == (letter == 's') => Form::Wide,
            's' | 'S' => Form::Text,
            _ => return false,
        };
        let twice = bits == 32 && (form == Form::Float(8) || long && form == Form::Any);
        out.push(Arg { out: letter == 'n', ..Arg::new(&one[..end + 1], form) });
        out.extend(twice.then(Arg::rest));
    }
    !format.ends_with('…')
}

/// Whether the first argument comes in ecx.
pub fn member(sig: &Sig) -> bool {
    let others = sig.params.len().saturating_sub(1);
    sig.params.first().is_some_and(|p| p.name == "this") && sig.bits32 == Conv::Callee(others as u16 * 4)
}

/// A value in words, as an argument or a result. `text` is what it leads to, if that is known.
pub fn shown(value: u64, form: &Form, text: Option<&str>) -> Word {
    let low = value as u32;
    let number = |v: u64| match v {
        u64::MAX => Word::new("-1", Tone::Number),
        _ => Word::new(format!("{v:X}"), Tone::Number),
    };
    // Low numbers are never addresses.
    let link = |w: Word| if value > 0xFFFF && value != u64::MAX { w.to(Link::Address(value)) } else { w };
    if let (Some(t), Form::Any | Form::Text | Form::Wide | Form::To(_)) = (text, form) {
        let t = t.escape_debug().to_string().replace("\\'", "'");
        return link(Word::new(format!("\"{t}\""), Tone::Text));
    }
    match form {
        Form::Bool => Word::new(if low == 0 { "false" } else { "true" }, Tone::Number),
        Form::Number | Form::Status if low == u32::MAX => number(u64::MAX),
        Form::Number | Form::Status | Form::Flags("ERROR") => number(low as u64),
        // With its point, since numbers without one are hexadecimal.
        Form::Float(4) => Word::new(format!("{:?}", f32::from_bits(low)), Tone::Number),
        Form::Float(_) => Word::new(format!("{:?}", f64::from_bits(value)), Tone::Number),
        Form::Flags(set) => api::set(set).and_then(|s| s.name(low)).map_or_else(|| number(low as u64), |n| Word::new(n, Tone::Name)),
        Form::Text | Form::Wide | Form::To(_) if value == 0 => Word::new("null", Tone::Number),
        Form::Any | Form::Handle if value == u32::MAX as u64 => number(u64::MAX),
        _ => link(number(value)),
    }
}

/// Whether a result says that the function failed.
pub fn failed(sig: &Sig, value: u64) -> bool {
    match sig.ret {
        Form::Status => (value as i32) < 0,
        Form::Flags("ERROR") => value as u32 != 0,
        _ if !sig.last_error => false,
        Form::Bool => value as u32 == 0,
        _ => value == 0 || value == u64::MAX || value == u32::MAX as u64,
    }
}

/// The name of an error in words: `file not found`.
fn reason(code: u32, windows: bool) -> String {
    let name = match windows {
        true => win32::error(code),
        false if code >> 28 == 0xC => win32::ntstatus(code).or_else(|| win32::hresult(code)),
        false => win32::hresult(code).or_else(|| win32::ntstatus(code)),
    };
    match name.map(|n| ["ERROR_", "STATUS_"].iter().find_map(|p| n.strip_prefix(p)).ok_or(n)) {
        Some(Ok(n)) => n.to_lowercase().replace('_', " "),
        Some(Err(n)) => n.into(),
        None => format!("error {code:X}"),
    }
}

/// A call from the stream in words, with its result if it has returned. `short` leaves only the result.
/// Called by the log, remarks and the card.
pub fn say(e: &Entry, returned: Option<&Entry>, sig: Option<&Sig>, short: bool) -> Vec<Word> {
    let mut out = vec![];
    let What::Call { to, name, args, texts, .. } = &e.what else { return out };
    let quiet = |t: &str| Word::new(t, Tone::Quiet);
    // The entry does not say how wide the program is, so without its signature both of the table count.
    let table = |bits| name.as_deref().filter(|_| sig.is_none()).and_then(|n| windows(n, bits));
    let (wide, narrow) = (table(64), table(32));
    let sig = sig.or(wide.as_ref());
    if !short {
        let text = |i: usize| texts.iter().find(|t| t.0 as usize == i).map(|t| t.1.as_str());
        // `this` is not among the words of the stack that were kept.
        let from = sig.is_some_and(member) as usize;
        let of = |s: &Sig, bits| arguments(s, bits, &|n, _| text(n.checked_sub(from)?).map(Into::into)).split_off(from);
        let bits = if sig.is_some_and(|s| s.bits32 != Conv::Unknown) { 32 } else { 64 };
        let mut params = sig.map_or(vec![], |s| of(s, bits));
        let more = params.pop_if(|p| p.more()).is_some();
        let all = if sig.is_some() { params.len() } else { texts.iter().map(|t| t.0 as usize + 1).max().unwrap_or(0) };
        let sure = narrow.map_or(all, |n| params.iter().zip(&of(&n, 32)).take_while(|(a, b)| a == b).count());
        let mut list = vec![];
        for (i, &value) in args.iter().enumerate().take(sure) {
            let arg = params.get(i);
            if arg.is_some_and(Arg::goes_on) {
                continue;
            }
            let rest = params.get(i + 1).filter(|p| p.goes_on()).and_then(|_| args.get(i + 1)).map_or(0, |high| high << 32);
            list.push(match arg {
                Some(_) if sig.is_some_and(|s| apart(s, i + from, bits)) => quiet("a number"),
                Some(a) => shown(value | rest, &a.form, text(i).filter(|_| !a.out)),
                None => shown(value, &Form::Any, text(i)),
            });
        }
        if more || sure.min(args.len()) < all {
            list.push(quiet("…"));
        }
        let name = sig.map(|s| s.name.as_str()).or(name.as_deref()).unwrap_or("a function");
        out.extend([Word::new(name, Tone::Name).to(Link::Spot(*to, None)), quiet("(")]);
        for (i, w) in list.into_iter().enumerate() {
            out.extend((i > 0).then(|| quiet(", ")));
            out.push(w);
        }
        out.push(quiet(")"));
    }
    let Some(What::Return { value, error, .. }) = returned.map(|r| &r.what) else { return out };
    let form = sig.map_or(&Form::Any, |s| &s.ret);
    if matches!(form, Form::Nothing | Form::Float(_)) {
        return out;
    }
    let last_error = sig.is_some_and(|s| s.last_error);
    let failed = sig.is_some_and(|s| failed(s, *value));
    let result = shown(*value, form, None);
    out.extend([quiet(if short { "= " } else { " = " }), Word { tone: if failed { Tone::Bad } else { result.tone }, ..result }]);
    let why = match form {
        _ if last_error => (failed && *error != 0).then(|| reason(*error, true)),
        // 1 is `S_FALSE`.
        Form::Status => (*value as u32 > 1).then(|| reason(*value as u32, false)),
        Form::Flags("ERROR") => failed.then(|| reason(*value as u32, true)),
        _ => None,
    };
    if let Some(why) = why {
        out.extend([quiet(", "), Word::new(why, if failed { Tone::Bad } else { Tone::Plain })]);
    }
    out
}

/// What an empty log text means for a function: its name and arguments.
/// Called by `session::lower` when a breakpoint only logs.
pub fn template(sig: &Sig) -> Template {
    let bits = if sig.bits32 == Conv::Unknown { 64 } else { 32 };
    let (mut parts, mut text) = (vec![], format!("{}(", sig.name));
    // In a question `arg` knows no signature, so in 32-bit code it counts what is on the stack.
    for (i, p) in sig.params.iter().enumerate().filter(|(_, p)| !p.goes_on()) {
        text += if i > 0 { ", " } else { "" };
        if p.more() {
            text.push('…');
            break;
        }
        text = text + &p.name + " ";
        let ask = match home(i, Some(sig), bits) {
            Home::Register(r) if bits == 32 => format!("{r:?}").to_lowercase(),
            Home::Stack(by) if bits == 32 => format!("arg({:X})", by / 4 + 1),
            _ => format!("arg({:X})", i + 1),
        };
        let (ask, quote) = if matches!(p.form, Form::Text | Form::Wide) && !p.out { (format!("text({ask})"), "\"") } else { (ask, "") };
        match Ask::parse(&ask, bits) {
            Ok(a) if !matches!(p.form, Form::Float(_)) => {
                parts.extend([Part::Text(text + quote), Part::Value(a)]);
                text = quote.into();
            }
            _ => text.push('…'),
        }
    }
    parts.push(Part::Text(text + ")"));
    Template::of(parts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{core::ask, dbg::Spot, re::{phrase, types::recognise}};

    fn types(bits: u32) -> Types {
        let ptr = (bits / 8) as u8;
        Types { libs: vec![win32::lib(ptr), recognise::lib(ptr)] }
    }

    fn call(name: &str, args: &[u64], texts: &[(u8, &str)]) -> Entry {
        let mut all = [0; 6];
        all[..args.len()].copy_from_slice(args);
        let texts = texts.iter().map(|t| (t.0, t.1.to_string())).collect();
        Entry::of(1, Spot::bare(0x10), What::Call { to: Spot::bare(1), name: Some(name.into()), args: all, kinds: Default::default(), texts })
    }

    fn back(value: u64, error: u32) -> Entry {
        Entry::of(2, Spot::bare(0x10), What::Return { call: 1, value, kind: Default::default(), error })
    }

    fn said(name: &str, args: &[u64], texts: &[(u8, &str)], returned: Option<(u64, u32)>, bits: u32) -> String {
        let sig = windows(name, bits);
        phrase::plain(&say(&call(name, args, texts), returned.map(|r| back(r.0, r.1)).as_ref(), sig.as_ref(), false))
    }

    #[test]
    fn calls_with_their_results() {
        let open = [0x1_4000_2000, 0x8000_0000, 1, 0, 3, 0x80];
        for bits in [64, 32] {
            let args = &open.map(|a| if bits == 32 { a as u32 as u64 } else { a });
            let text = said("kernel32!CreateFileW", args, &[(0, r"C:\save.dat")], Some((0x1A4, 0)), bits);
            assert_eq!(text, r#"CreateFileW("C:\\save.dat", GENERIC_READ, FILE_SHARE_READ, null, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, …) = 1A4"#);
            // Nothing means success here, and the error is told because the function sets it.
            let none = if bits == 32 { u32::MAX as u64 } else { u64::MAX };
            assert!(said("CreateFileW", args, &[], Some((none, 2)), bits).ends_with(" = -1, file not found"));
        }
        assert_eq!(said("CloseHandle", &[0x1A4], &[], Some((1, 0x57)), 64), "CloseHandle(1A4) = true", "an error from earlier");
        assert_eq!(said("CloseHandle", &[0x1A4], &[], Some((0, 6)), 64), "CloseHandle(1A4) = false, invalid handle");
        assert_eq!(said("strcmp", &[0x1_0000, 0x2_0000], &[(0, "abc"), (1, "secret")], Some((0xFFFF_FFFF, 2)), 64), r#"strcmp("abc", "secret") = -1"#, "it never sets the last error");
        assert_eq!(said("NtClose", &[4], &[], Some((0xC000_0008, 0)), 64), "NtClose(4) = C0000008, invalid handle");
        assert_eq!(said("ExitProcess", &[3], &[], Some((3, 0)), 64), "ExitProcess(3)", "nothing is returned");
        assert_eq!(said("RegCloseKey", &[0x44], &[], Some((6, 0)), 64), "RegCloseKey(44) = 6, invalid handle");
        let short = say(&call("CloseHandle", &[4], &[]), Some(&back(0, 6)), windows("CloseHandle", 64).as_ref(), true);
        assert_eq!(phrase::plain(&short), "= false, invalid handle");
        assert_eq!(short[1].tone, Tone::Bad);
        // Nothing is known: only what leads to text, which somebody must have found worth keeping.
        assert_eq!(phrase::plain(&say(&call("game!check", &[0x1_0000, 7], &[(0, "key")]), Some(&back(1, 0)), None, false)), r#"game!check("key") = 1"#);
    }

    #[test]
    fn two_words_of_the_stack_are_one_number() {
        let sig = parse("BOOL WINAPI SetPosition(HANDLE file, LONGLONG to, double scale, DWORD how)", &types(32), 32).unwrap();
        assert_eq!(sig.bits32, Conv::Callee(24));
        let e = call("SetPosition", &[4, 0x10, 2, 0, 0, 1], &[]);
        assert_eq!(phrase::plain(&say(&e, None, Some(&sig), false)), "SetPosition(4, 200000010, 0.0, 1)");
        assert_eq!(template(&sig).write(&Nowhere), "SetPosition(file ?, to ?, scale …, how ?)");
    }

    /// As in the registers and on the stack: only the fifth of these can be known in 64-bit code.
    #[test]
    fn numbers_with_a_fraction() {
        let text = "void scale(float by, int n, float c, int m, float e, float g)";
        let one = 1.5f32.to_bits() as u64;
        let args = [one, 7, one, 0x10, 10f32.to_bits() as u64, one];
        for (bits, said) in [(64, "scale(a number, 7, a number, 10, 10.0, 1.5)"), (32, "scale(1.5, 7, 1.5, 10, 10.0, 1.5)")] {
            let sig = parse(text, &types(bits), bits).unwrap();
            assert_eq!(phrase::plain(&say(&call("scale", &args, &[]), None, Some(&sig), false)), said);
        }
    }

    #[test]
    fn any_number_of_arguments() {
        for bits in [64, 32] {
            let own = parse("int note(const char *format, ...)", &types(bits), bits).unwrap();
            assert!(own.params[1].more() && own.params.len() == 2 && windows("printf", bits).unwrap().params[1].more());
            assert_eq!(own.bits32, if bits == 64 { Conv::Unknown } else { Conv::Caller });
            assert_eq!(template(&own).write(&Nowhere), "note(format \"?\", …)");
            let said = |args: &[u64], texts: &[(u8, &str)]| phrase::plain(&say(&call("note", args, texts), None, Some(&own), false));
            assert_eq!(said(&[0x1_0000, 5, 0x2_0000, 0xFFFF_FFFF], &[(0, "%d of %-5s, 100%% (%08x)"), (2, "abc")]), r#"note("%d of %-5s, 100%% (%08x)", 5, "abc", -1)"#);
            assert_eq!(said(&[0x1_0000, 5], &[(0, "plain")]), r#"note("plain")"#);
            assert_eq!(said(&[0x1_0000, 5], &[]), "note(10000, …)", "nobody knows what it asks for");
            assert_eq!(said(&[0x1_0000, 5], &[(0, "%d and mo…")]), r#"note("%d and mo…", 5, …)"#);
        }
        // A copy of the fraction is in the usual register, and 32-bit code has it in two words.
        let half = 0.5f64.to_bits();
        assert_eq!(said("printf", &[0x1_0000, half, 7], &[(0, "%f %d")], None, 64), r#"printf("%f %d", 0.5, 7)"#);
        assert_eq!(said("printf", &[0x1_0000, half as u32 as u64, half >> 32, 7], &[(0, "%.2f %d")], None, 32), r#"printf("%.2f %d", 0.5, 7)"#);
        assert_eq!(said("sscanf", &[0x1_0000, 0x2_0000, 7], &[(0, "12"), (1, "%d")], None, 64), r#"sscanf("12", "%d", …)"#);
        let names = |format: &str, wide, bits| {
            let mut out = vec![];
            let sure = asked(format, wide, bits, &mut out);
            (out.iter().map(|a| (a.name.clone(), a.form.clone())).collect::<Vec<_>>(), sure)
        };
        let row = |all: &[(&str, Form)]| (all.iter().map(|a| (a.0.into(), a.1.clone())).collect::<Vec<_>>(), true);
        assert_eq!(names("%*d%ls%S%hs%I64u%c", false, 32), row(&[("*", Form::Number), ("%*d", Form::Number), ("%ls", Form::Wide), ("%S", Form::Wide), ("%hs", Form::Text), ("%I64u", Form::Any), ("", Form::Any), ("%c", Form::Number)]));
        assert_eq!(names("%s%S%lld%zu%p", true, 64), row(&[("%s", Form::Wide), ("%S", Form::Text), ("%lld", Form::Any), ("%zu", Form::Any), ("%p", Form::Any)]));
        assert_eq!(names("%d%", false, 64).1, false);
        assert_eq!(names("%y%d", false, 64), (vec![], false));
    }

    /// Knows nothing.
    struct Nowhere;
    impl ask::Scope for Nowhere {
        fn name(&self, _: &str) -> Option<ask::Value> {
            None
        }
        fn read(&self, _: u64, _: &mut [u8]) -> usize {
            0
        }
        fn call(&self, _: &ask::Func, _: &ask::Value) -> Option<ask::Value> {
            None
        }
    }

    struct Machine;
    impl Values for Machine {
        fn register(&self, r: Register) -> Option<u64> {
            Some(match r {
                Register::RSP | Register::ESP => 0x1000,
                r => 0x100 + r.number() as u64,
            })
        }
        fn flags(&self) -> Option<u32> {
            None
        }
        /// Every word holds its own place.
        fn read(&self, va: u64, out: &mut [u8]) -> usize {
            let n = out.len();
            out.copy_from_slice(&va.to_le_bytes()[..n]);
            n
        }
    }

    #[test]
    fn arguments_are_where_the_caller_puts_them() {
        let all = |sig: Option<&Sig>, entry, bits| [0, 1, 2, 3, 4, 5].map(|n| argument(n, sig, entry, &Machine, bits).unwrap());
        assert_eq!(all(None, false, 64), [0x101, 0x102, 0x108, 0x109, 0x1020, 0x1028]);
        assert_eq!(all(None, true, 64), [0x101, 0x102, 0x108, 0x109, 0x1028, 0x1030]);
        assert_eq!(all(None, false, 32), [0x1000, 0x1004, 0x1008, 0x100C, 0x1010, 0x1014]);
        assert_eq!(all(None, true, 32), [0x1004, 0x1008, 0x100C, 0x1010, 0x1014, 0x1018]);
        let method = parse("void __thiscall Player::hit(Player *this, int by)", &types(32), 32).unwrap();
        assert_eq!(all(Some(&method), true, 32)[..3], [0x101, 0x1004, 0x1008]);
        assert_eq!(method.bits32, Conv::Callee(4));
        let float = parse("void scale(float by, int n)", &types(64), 64).unwrap();
        assert_eq!([0, 1].map(|n| argument(n, Some(&float), true, &Machine, 64)), [None, Some(0x102)]);
    }

    #[test]
    fn names_as_programs_have_them() {
        for name in ["CreateFileW", "kernel32!CreateFileW", "__imp_CreateFileW", "_CreateFileW@28", "__imp__CreateFileW@28"] {
            assert_eq!(windows(name, 32).unwrap_or_else(|| panic!("{name}")).name, "CreateFileW");
        }
        assert_eq!(windows("ntdll!ZwClose", 64).unwrap().ret, Form::Status);
        assert_eq!(windows("K32EnumProcesses", 64).unwrap().params.len(), 3);
        assert_eq!(windows("Player::hit", 64), None);
        let sig = windows("CreateFileW", 32).unwrap();
        assert_eq!((sig.bits32, sig.last_error, &sig.ret), (Conv::Callee(28), true, &Form::Handle));
        assert_eq!(windows("strcmp", 32).unwrap().bits32, Conv::Caller);
        assert_eq!(windows("strcmp", 64).unwrap().bits32, Conv::Unknown);
    }

    #[test]
    fn an_empty_log_text() {
        for bits in [64, 32] {
            let t = template(&parse("int check(char *key, int len)", &types(bits), bits).unwrap());
            assert_eq!(t.write(&Nowhere), "check(key \"?\", len ?)");
        }
        assert_eq!(template(&parse("void tick(void)", &types(64), 64).unwrap()).write(&Nowhere), "tick()");
        /// Answers as `dbg/moment.rs` and the engine do, which know no signature.
        struct Entry;
        impl ask::Scope for Entry {
            fn name(&self, name: &str) -> Option<ask::Value> {
                (name == "ecx").then_some(ask::Value::Number { v: 0x111, bytes: 4 })
            }
            fn read(&self, _: u64, _: &mut [u8]) -> usize {
                0
            }
            fn call(&self, what: &ask::Func, x: &ask::Value) -> Option<ask::Value> {
                let (ask::Func::Arg, ask::Value::Number { v, .. }) = (what, x) else { return None };
                Some(ask::Value::Number { v: argument(*v as usize - 1, None, true, &Machine, 32)? as u128, bytes: 4 })
            }
        }
        // `this` comes in a register, the others are on the stack behind the return address.
        let method = parse("void __thiscall Player::hit(Player *this, int by, int kind)", &types(32), 32).unwrap();
        assert_eq!(template(&method).write(&Entry), "Player::hit(this 111, by 1004, kind 1008)");
        let fast = parse("void __fastcall hit(Player *who, __int64 far)", &types(32), 32).unwrap();
        assert_eq!(template(&fast).write(&Entry), "hit(who 111, far 1004)");
        let function = parse("void hit(Player *who, int by)", &types(32), 32).unwrap();
        assert_eq!(template(&function).write(&Entry), "hit(who 1004, by 1008)");
    }

    #[test]
    fn two_arguments_in_registers() {
        let homes = |text: &str| {
            let sig = parse(text, &types(32), 32).unwrap();
            ((0..sig.params.len()).map(|n| home(n, Some(&sig), 32)).collect::<Vec<_>>(), sig.bits32)
        };
        let (ecx, edx) = (Home::Register(Register::ECX), Home::Register(Register::EDX));
        assert_eq!(homes("int __fastcall f(int a, char *b, int c)"), (vec![ecx, edx, Home::Stack(0)], Conv::Fast(4, [0, 1])));
        // What takes two words or has a fraction goes over the stack, wherever it stands.
        assert_eq!(homes("int __fastcall f(float a, int b, __int64 c, int d)"), (vec![Home::Stack(0), ecx, Home::Stack(4), Home::Stack(8), edx], Conv::Fast(12, [1, 4])));
        assert_eq!(homes("int __fastcall f(int a)"), (vec![ecx], Conv::Fast(0, [0, NONE])));
        // The object comes before the place for a result that is too large.
        let sig = parse("IMAGE_DOS_HEADER __thiscall f(int a)", &types(32), 32).unwrap();
        assert_eq!((home(0, Some(&sig), 32), &*sig.params[1].name, sig.bits32), (ecx, "result", Conv::Callee(8)));
    }

    #[test]
    fn mistakes_in_prototypes() {
        let says = |text: &str| parse(text, &types(32), 32).unwrap_err();
        assert!(says("").starts_with("Write a function"));
        assert!(says("check").starts_with("Write a function"));
        assert_eq!(says("check(int a)"), "Write what it returns first, such as int or void");
        assert_eq!(says("int check(int a"), "A closing ) is missing");
        assert!(says("int check(Unknown a)").contains("Unknown"));
        assert!(says("int __vectorcall check(int a)").contains("registers of its own"));
        assert!(says("int check(int a) + 1").starts_with("Nothing can follow"));
    }
}
