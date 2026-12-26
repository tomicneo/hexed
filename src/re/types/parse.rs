//! Reads C declarations, so structs can be pasted from a header or from notes.
//!
//! Layout follows MSVC. Beyond plain C this takes what people really paste: SDK headers with
//! SAL and `#pragma pack`, IDA and Ghidra output, and simple C++ classes. Functions, templates
//! and other things without a layout are skipped.
use super::*;

/// Parse C source into a library named `name`. Unknown names are looked up in `known`.
/// The error starts with `line N: `.
pub fn c(name: &str, source: &str, ptr: u8, known: &Types) -> Result<TypeLib, String> {
    Parser::new(source, ptr, known, false).and_then(|mut p| {
        p.unit()?;
        p.finish(name)
    })
}

/// Like `c`, but skips what it cannot read. For whole SDK headers.
pub fn lenient(name: &str, source: &str, ptr: u8, known: &Types) -> (TypeLib, Vec<String>) {
    match Parser::new(source, ptr, known, true) {
        Ok(mut p) => {
            let end = p.unit().err();
            p.problems.extend(end);
            let lib = p.finish(name).unwrap_or_else(|_| TypeLib::new(name, ptr));
            (lib, p.problems)
        }
        Err(e) => (TypeLib::new(name, ptr), vec![e]),
    }
}

/// Every base type name understood without a declaration, with what it means.
pub fn builtins(ptr: u8) -> impl Iterator<Item = (&'static str, Type)> {
    BASE.iter().flat_map(|(_, names)| names.split_ascii_whitespace()).filter_map(move |n| Some((n, base(n, ptr)?)))
}

/// Parse a type expression: `UNICODE_STRING`, `LIST_ENTRY *`, `WCHAR[16]`.
pub fn expr(text: &str, known: &Types) -> Result<Type, String> {
    written(text, known, 0)
}

/// `depth` counts the offsets around it. Inside one there is a struct whose fields can give lengths.
fn written(text: &str, known: &Types, depth: u32) -> Result<Type, String> {
    // The innermost name may be anything a PDB contains, such as `std::pair<int [2],char *>`,
    // so take the declarators off the end instead of reading from the start.
    let mut rest = text.trim().trim_end_matches(';').trim_end();
    if rest.is_empty() {
        return Err("Type a name, such as UNICODE_STRING or WCHAR[16]".into());
    }
    enum Suffix {
        Pointer,
        Dim(Result<u32, Arc<str>>),
    }
    let find = |text: &str| led(text, known, depth).or_else(|| find(text, known).map(Ok));
    let mut suffixes = vec![];
    let mut core = find(rest);
    while core.is_none() {
        if suffixes.len() > 32 {
            return Err("Too many levels of pointers and arrays".into());
        }
        if let Some(r) = rest.strip_suffix('*').or(rest.strip_suffix('&')) {
            suffixes.push(Suffix::Pointer);
            rest = r.trim_end();
        } else if let Some(r) = ["const", "volatile", "__ptr64", "__ptr32", "__unaligned"].iter().find_map(|q| rest.strip_suffix(q)).filter(|r| r.ends_with([' ', '*', ']'])) {
            rest = r.trim_end();
        } else if let Some((r, dim)) = rest.strip_suffix(']').and_then(|r| r.rsplit_once('[')) {
            let length = |mut p: Parser| if depth > 0 { p.length() } else { p.count().map(Ok) };
            let n = if dim.trim().is_empty() { Ok(0) } else { Parser::new(dim, known.ptr(), known, false).and_then(length).map_err(|e| e.split_once(": ").map_or(e.clone(), |e| e.1.into()))? };
            suffixes.push(Suffix::Dim(n));
            rest = r.trim_end();
        } else {
            break;
        }
        core = find(rest);
    }
    let mut ty = match core.transpose()? {
        Some(t) => t,
        None if depth > 0 && matches!(rest, "void()" | "void ()") => Type::Function,
        None if rest.contains("(*") || rest.contains("__fastcall *") => Type::Pointer(Box::new(Type::Function)),
        None if rest.is_empty() => return Err("A type name must come first, such as LIST_ENTRY *".into()),
        None => return Err(match similar(rest, known) {
            Some(s) => format!("Unknown type '{rest}'. Did you mean {s}?"),
            None => format!("Unknown type '{rest}'"),
        }),
    };
    // `T[2][3]` is two rows of three: neighbouring dimensions apply innermost last.
    let mut i = suffixes.len();
    while i > 0 {
        i -= 1;
        match &suffixes[i] {
            Suffix::Pointer => ty = Type::Pointer(Box::new(ty)),
            Suffix::Dim(_) => {
                let mut j = i;
                while j > 0 && matches!(suffixes[j - 1], Suffix::Dim(_)) {
                    j -= 1;
                }
                for s in &suffixes[j..=i] {
                    if let Suffix::Dim(n) = s {
                        ty = array(ty, n.clone());
                    }
                }
                i = j;
            }
        }
    }
    if size(&ty, known).is_none() {
        return Err("That is far too large".into());
    }
    if known.size_of(&ty) == 0 && !matches!(ty, Type::Array(..)) && !matches!(known.strip(&ty), Type::Prim(Prim::Void) | Type::Function) && matches!(known.strip(&ty), Type::Named(_)) {
        return Err(format!("The contents of '{rest}' are not known, only its name"));
    }
    Ok(ty)
}

fn array(of: Type, length: Result<u32, Arc<str>>) -> Type {
    match length {
        Ok(n) => Type::Array(Box::new(of), n),
        Err(rule) => Type::Counted(Box::new(of), rule),
    }
}

/// An offset with what it leads to, `RVA(char[])`, or a list, `LIST_ENTRY(T, Links)`.
/// None if `text` is neither.
fn led(text: &str, known: &Types, depth: u32) -> Option<Result<Type, String>> {
    let (word, inside) = text.strip_suffix(')')?.split_once('(')?;
    let word = word.trim_end();
    if word == "LIST_ENTRY" {
        let (owner, field) = inside.rsplit_once(',')?;
        let Some(Type::Named(owner)) = find(owner.trim(), known) else { return Some(Err(format!("Unknown type '{}'", owner.trim()))) };
        return Some(Ok(Type::List(owner, field.trim().into())));
    }
    let &(_, anchor, size) = OFFSETS.iter().find(|o| o.0 == word)?;
    if depth > 32 {
        return Some(Err("Too many levels of offsets".into()));
    }
    Some(written(inside, known, depth + 1).map(|to| Type::Offset(anchor, size, Box::new(to))))
}

/// Size with overflow noticed.
fn size(ty: &Type, known: &Types) -> Option<u64> {
    match ty {
        Type::Array(t, n) => size(t, known)?.checked_mul(*n as u64).filter(|&s| s <= MAX_SIZE),
        t => Some(known.size_of(t)),
    }
}

/// A type by name in any usual spelling.
fn find(text: &str, known: &Types) -> Option<Type> {
    let named = |n: &str| known.get(n).map(|d| Type::Named(d.name.clone()));
    if let Some(t) = named(text) {
        return Some(t);
    }
    let mut name = text;
    while let Some(r) = ["struct ", "union ", "enum ", "class ", "const ", "volatile "].iter().find_map(|k| name.strip_prefix(k)) {
        name = r.trim_start();
    }
    let ptr = known.ptr();
    if let Some(t) = named(name).or_else(|| base(name, ptr)) {
        return Some(t);
    }
    if name.split_ascii_whitespace().count() > 1 && !name.contains(['*', '[', '<', '(']) {
        // `unsigned long long` and the like.
        let empty = Types::default();
        let mut p = Parser::new(name, ptr, &empty, false).ok()?;
        return p.specifiers(None).ok().filter(|s| matches!(s.ty, Type::Prim(_)) && p.peek() == T::End).map(|s| s.ty);
    }
    if let Some(t) = variants(name, |n| named(n).or_else(|| base(n, ptr))) {
        return Some(t);
    }
    // Any case. Prefer something with a shape over an alias to it.
    let mut hits = known.libs.iter().flat_map(|l| &l.defs).filter(|d| d.name.eq_ignore_ascii_case(name));
    if let Some(d) = hits.next() {
        return Some(Type::Named(d.name.clone()));
    }
    if let Some((_, t)) = builtins(ptr).find(|(n, _)| n.eq_ignore_ascii_case(name)) {
        return Some(t);
    }
    let up = name.to_ascii_uppercase();
    if let Some(t) = variants(&up, named) {
        return Some(t);
    }
    // `std::vector<Thing>` is laid out like any other vector.
    name.ends_with('>').then(|| name.split_once('<')).flatten().and_then(|(outer, _)| named(outer.trim_end()))
}

/// Header conventions: `_X` and `tagX` are X, `PX` and `LPX` point to it.
fn variants(name: &str, get: impl Fn(&str) -> Option<Type>) -> Option<Type> {
    let tag = |n: &str| {
        let bare = n.strip_prefix("tag").or(n.strip_prefix('_')).filter(|n| n.len() > 1);
        get(n).or_else(|| get(bare?)).or_else(|| get(&format!("_{n}")))
    };
    let own = tag(name).filter(|_| name.len() > 1);
    own.or_else(|| {
        let t = ["LPC", "PC", "LP", "NP", "P"].iter().find_map(|p| tag(name.strip_prefix(p).filter(|n| n.len() > 2)?))?;
        Some(Type::Pointer(Box::new(t)))
    })
}

fn similar(name: &str, known: &Types) -> Option<Arc<str>> {
    let want = name.to_ascii_lowercase();
    if want.len() < 4 {
        return None;
    }
    let close = |n: &str| {
        let n = n.to_ascii_lowercase();
        // One typo: equal but for one character changed, missing, extra or swapped.
        let head = want.bytes().zip(n.bytes()).take_while(|(a, b)| a == b).count();
        let room = want.len().min(n.len()) - head;
        let tail = want.bytes().rev().zip(n.bytes().rev()).take(room).take_while(|(a, b)| a == b).count();
        want.len().max(n.len()) - head - tail <= if want.len() == n.len() { 2 } else { 1 }
    };
    let defs = || known.libs.iter().flat_map(|l| &l.defs).map(|d| &d.name);
    defs().find(|n| n.len().abs_diff(want.len()) <= 1 && close(n)).or_else(|| defs().find(|n| n.len() > want.len() && n.to_ascii_lowercase().starts_with(&want))).cloned()
}

/// Meaning and spellings. `*` is pointer-sized; `->` points to what follows.
const BASE: &[(&str, &str)] = &[
    ("void", "VOID"),
    ("bool", "boolean BOOLEAN _Bool _BOOL1"),
    ("bool2", "VARIANT_BOOL"),
    ("bool4", "BOOL _BOOL4 WINBOOL"),
    ("char", "CHAR CCHAR"),
    ("wchar", "WCHAR wchar_t char16_t TCHAR OLECHAR wchar16 __wchar_t WCH"),
    ("char32", "char32_t"),
    ("i8", "int8_t INT8 sbyte"),
    ("i16", "int16_t SHORT INT16 short_t"),
    ("i32", "int32_t LONG INT INT32 LONG32 HRESULT NTSTATUS SCODE KPRIORITY LSTATUS"),
    ("i64", "int64_t LONGLONG LONG64 INT64 longlong off64_t __int64_t"),
    ("i*", "INT_PTR LONG_PTR SSIZE_T intptr_t ptrdiff_t ssize_t LPARAM LRESULT KSPIN_LOCK_S"),
    ("u8", "uint8_t BYTE UCHAR UINT8 byte uchar u_char _BYTE undefined undefined1 db"),
    ("u16", "uint16_t WORD USHORT UINT16 word ushort u_short _WORD undefined2 ATOM LANGID CLIPFORMAT WORD_BLOB_T VARTYPE dw"),
    ("u32", "uint32_t DWORD ULONG UINT UINT32 ULONG32 DWORD32 dword uint ulong u_int u_long _DWORD undefined4 LCID SOCKLEN_T dd CLONG WIN32_ERROR"),
    ("u64", "uint64_t ULONGLONG DWORDLONG ULONG64 DWORD64 UINT64 qword ulonglong _QWORD undefined8 QWORD dq off_t64 UINTLONGLONG"),
    ("u*", "UINT_PTR ULONG_PTR DWORD_PTR SIZE_T size_t uintptr_t KAFFINITY WPARAM UINTN RSIZE_T rsize_t"),
    ("x8", "hex8"),
    ("x16", "hex16"),
    ("x32", "hex32 ACCESS_MASK REGSAM COLORREF"),
    ("x64", "hex64 PHYSICAL_ADDRESS64"),
    ("x*", "HANDLE HWND HDC HMENU HICON HCURSOR HBRUSH HBITMAP HFONT HPEN HRGN HPALETTE HKEY HDESK HWINSTA HHOOK HGLOBAL HLOCAL HRSRC HACCEL HMONITOR HGDIOBJ HKL HENHMETAFILE HMETAFILE HDWP HTASK SC_HANDLE SERVICE_STATUS_HANDLE SOCKET HCRYPTPROV HCRYPTKEY HCRYPTHASH BCRYPT_HANDLE HDROP HIMAGELIST HTREEITEM HWINEVENTHOOK HCOLORSPACE HFILE_PTR EVENT_HANDLE"),
    ("f32", "FLOAT"),
    ("f64", "DOUBLE DATE LONGDOUBLE"),
    ("guid", "GUID UUID IID CLSID FMTID KNOWNFOLDERID uuid_t"),
    ("filetime", "filetime_t"),
    ("time32", "time32_t __time32_t"),
    ("time64", "time64_t __time64_t time_t"),
    
    ("rva", "RVA ImageBaseOffset32"),
    ("offset", "FILEOFFSET"),
    ("->void", "PVOID LPVOID LPCVOID PVOID64_ HMODULE HINSTANCE pointer PSECURITY_DESCRIPTOR PSID"),
    ("->char", "PSTR LPSTR LPCSTR PCSTR PCHAR LPCH PCH PSZ PCSZ LPCCH"),
    ("->wchar", "PWSTR LPWSTR LPCWSTR PCWSTR PWCHAR PWCH LPWCH LPCWCH LPTSTR LPCTSTR PTSTR PCTSTR LPOLESTR LPCOLESTR BSTR PCWCH NWPSTR"),
    ("->fn", "FARPROC NEARPROC PROC WNDPROC DLGPROC TIMERPROC HOOKPROC code PTHREAD_START_ROUTINE LPTHREAD_START_ROUTINE"),
];

fn prim(code: &str, ptr: u8) -> Option<Type> {
    let sized = |s: &str| if s == "*" { Some(ptr) } else { s.parse::<u8>().ok().map(|b| b / 8) };
    Some(Type::Prim(match code {
        "void" => Prim::Void,
        "bool" => Prim::Bool(1),
        "bool2" => Prim::Bool(2),
        "bool4" => Prim::Bool(4),
        "char" => Prim::Char(1),
        "wchar" => Prim::Char(2),
        "char32" => Prim::Char(4),
        "guid" => Prim::Guid,
        "filetime" => Prim::FileTime,
        "time32" => Prim::UnixTime(4),
        "time64" => Prim::UnixTime(8),
        
        "rva" => Prim::Rva,
        "offset" => Prim::FileOffset,
        "->fn" => return Some(Type::Pointer(Box::new(Type::Function))),
        _ if code.starts_with("->") => return Some(Type::Pointer(Box::new(prim(&code[2..], ptr)?))),
        _ => match code.split_at(1) {
            ("i", n) => Prim::Int(sized(n)?, true),
            ("u", n) => Prim::Int(sized(n)?, false),
            ("x", n) => Prim::Hex(sized(n)?),
            ("f", n) => Prim::Float(sized(n)?),
            _ => return None,
        },
    }))
}

fn base(name: &str, ptr: u8) -> Option<Type> {
    static INDEX: std::sync::LazyLock<HashMap<&'static str, &'static str>> = std::sync::LazyLock::new(|| BASE.iter().flat_map(|(code, names)| names.split_ascii_whitespace().map(move |n| (n, *code))).collect());
    if let Some(code) = INDEX.get(name) {
        return prim(code, ptr);
    }
    Some(match name {
        "void" => Type::Prim(Prim::Void),
        "char" => Type::Prim(Prim::Char(1)),
        "bool" => Type::Prim(Prim::Bool(1)),
        "short" => Type::Prim(Prim::Int(2, true)),
        "int" | "long" | "__int32" => Type::Prim(Prim::Int(4, true)),
        "__int64" => Type::Prim(Prim::Int(8, true)),
        "__int16" => Type::Prim(Prim::Int(2, true)),
        "__int8" => Type::Prim(Prim::Char(1)),
        "unsigned" => Type::Prim(Prim::Int(4, false)),
        "float" => Type::Prim(Prim::Float(4)),
        "double" => Type::Prim(Prim::Float(8)),
        "_OWORD" | "__m128i" | "__m128" | "__m128d" | "undefined16" => Type::Array(Box::new(Type::Prim(Prim::Hex(8))), 2),
        "_TBYTE" | "float10" => Type::Array(Box::new(Type::Prim(Prim::Int(1, false))), 10),
        "undefined3" | "undefined5" | "undefined6" | "undefined7" => Type::Array(Box::new(Type::Prim(Prim::Int(1, false))), name.as_bytes()[9] as u32 - 48),
        _ => return None,
    })
}

/// Constants from headers that structs are commonly sized with.
const CONSTANTS: &[(&str, u64)] = &[
    ("ANYSIZE_ARRAY", 1),
    ("MAX_PATH", 260),
    ("_MAX_PATH", 260),
    ("MAX_MODULE_NAME32", 255),
    ("IMAGE_SIZEOF_SHORT_NAME", 8),
    ("IMAGE_SIZEOF_SYMBOL", 18),
    ("IMAGE_NUMBEROF_DIRECTORY_ENTRIES", 16),
    ("EXCEPTION_MAXIMUM_PARAMETERS", 15),
    ("MAXIMUM_SUPPORTED_EXTENSION", 512),
    ("SIZE_OF_80387_REGISTERS", 80),
    ("TLS_MINIMUM_AVAILABLE", 64),
    ("TLS_EXPANSION_SLOTS", 1024),
    ("FLS_MAXIMUM_AVAILABLE", 128),
    ("RTL_MAX_DRIVE_LETTERS", 32),
    ("GDI_BATCH_BUFFER_SIZE", 310),
    ("STATIC_UNICODE_BUFFER_LENGTH", 261),
    ("WIN32_CLIENT_INFO_LENGTH", 62),
    ("GDI_HANDLE_BUFFER_SIZE32", 34),
    ("GDI_HANDLE_BUFFER_SIZE64", 60),
    ("LF_FACESIZE", 32),
    ("CCHDEVICENAME", 32),
    ("CCHFORMNAME", 32),
    ("WSADESCRIPTION_LEN", 256),
    ("WSASYS_STATUS_LEN", 128),
    ("SID_MAX_SUB_AUTHORITIES", 15),
    ("UNW_FLAG_NHANDLER", 0),
    ("UCHAR_MAX", 255),
    ("USHRT_MAX", 65535),
    ("INT_MAX", 0x7FFF_FFFF),
    ("UINT_MAX", 0xFFFF_FFFF),
    ("TRUE", 1),
    ("FALSE", 0),
    ("true", 1),
    ("false", 0),
];

/// Largest type, and so largest offset, accepted.
const MAX_SIZE: u64 = 1 << 31;
const MAX_DEPTH: usize = 64;

#[derive(Clone, Copy, PartialEq, Debug)]
enum T<'a> {
    Id(&'a str),
    Num(u64),
    /// A string literal.
    Text(&'a str),
    Op(&'a str),
    /// `#pragma pack(...)` with everything up to the closing parenthesis.
    Pack(&'a str),
    End,
}

/// The preprocessor, to the extent that pasted snippets need one.
struct Lexer<'a> {
    src: &'a str,
    at: usize,
    line: u32,
    toks: Vec<(T<'a>, u32)>,
    defines: HashMap<&'a str, &'a str>,
    /// For each open `#if`: is this branch read, and was any so far?
    conditions: Vec<(bool, bool)>,
    ptr: u8,
}

fn ident(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'$' | b'@') || b >= 0x80
}

impl<'a> Lexer<'a> {
    fn new(src: &'a str, ptr: u8) -> Self {
        Self { src, at: 0, line: 1, toks: Vec::with_capacity(src.len() / 5 + 4), defines: HashMap::new(), conditions: vec![], ptr }
    }

    /// Up to the end of the line, joining lines that end in a backslash.
    fn rest_of_line(&mut self) -> &'a str {
        let from = self.at;
        let b = self.src.as_bytes();
        while self.at < b.len() {
            match b[self.at] {
                b'\n' if b[..self.at].ends_with(b"\\") || b[..self.at].ends_with(b"\\\r") => self.line += 1,
                b'\n' => break,
                b'/' if b[self.at..].starts_with(b"/*") => {
                    // A comment may run past the end of the line.
                    let to = self.at;
                    self.comment();
                    if b[to..self.at].contains(&b'\n') {
                        return &self.src[from..to];
                    }
                    continue;
                }
                _ => {}
            }
            self.at += 1;
        }
        let s = &self.src[from..self.at];
        s.split("//").next().unwrap_or(s).trim()
    }

    fn comment(&mut self) {
        let len = self.src[self.at + 2..].find("*/").map_or(self.src.len() - self.at, |n| n + 4);
        self.line += self.src.as_bytes()[self.at..self.at + len].iter().filter(|&&b| b == b'\n').count() as u32;
        self.at += len;
    }

    fn directive(&mut self) -> Result<(), String> {
        let line = self.line;
        let text = self.rest_of_line().trim_start_matches([' ', '\t']);
        let (word, rest) = text.split_at(text.bytes().position(|b| !ident(b)).unwrap_or(text.len()));
        let rest = rest.trim();
        let name = &rest[..rest.bytes().position(|b| !ident(b)).unwrap_or(rest.len())];
        let reading = self.reading();
        match word {
            "if" | "ifdef" | "ifndef" => {
                let yes = reading
                    && match word {
                        "if" => self.condition(rest),
                        _ => self.defined(name) == (word == "ifdef"),
                    };
                self.conditions.push((yes, yes || !reading));
                if self.conditions.len() > MAX_DEPTH {
                    return Err(format!("line {line}: too many nested #if"));
                }
            }
            "elif" | "else" => {
                let Some((_, any)) = self.conditions.pop() else { return Err(format!("line {line}: #{word} without #if")) };
                let yes = !any && (word == "else" || self.condition(rest));
                self.conditions.push((yes, any || yes));
            }
            "endif" => {
                self.conditions.pop().ok_or_else(|| format!("line {line}: #endif without #if"))?;
            }
            _ if !reading => {}
            "define" => {
                // Function-like macros have their parenthesis right after the name.
                let body = &rest[name.len()..];
                if !name.is_empty() && !body.starts_with('(') {
                    self.defines.insert(name, body.trim());
                }
            }
            "undef" => {
                self.defines.remove(name);
            }
            "pragma" if name == "pack" => {
                let args = rest[4..].trim().trim_start_matches('(');
                self.toks.push((T::Pack(args.split(')').next().unwrap_or("")), line));
            }
            "include" => {
                // The SDK sets packing with tiny headers.
                let file = rest.trim_matches(['<', '>', '"']).rsplit(['/', '\\']).next().unwrap_or("").to_ascii_lowercase();
                let op = match &*file {
                    "pshpack1.h" => "push,1",
                    "pshpack2.h" => "push,2",
                    "pshpack4.h" => "push,4",
                    "pshpack8.h" => "push,8",
                    "poppack.h" => "pop",
                    _ => return Ok(()),
                };
                self.toks.push((T::Pack(op), line));
            }
            "line" => {}
            _ => {}
        }
        Ok(())
    }

    fn reading(&self) -> bool {
        self.conditions.last().is_none_or(|c| c.0)
    }

    fn predefined(&self, name: &str) -> Option<u64> {
        let x64 = self.ptr == 8;
        Some(match name {
            "_WIN32" | "UNICODE" | "_UNICODE" | "_MSC_EXTENSIONS" | "NTDDI" => 1,
            "_WIN64" if x64 => 1,
            "_M_X64" | "_M_AMD64" | "_AMD64_" | "__x86_64__" if x64 => 100,
            "_M_IX86" | "_X86_" | "__i386__" if !x64 => 600,
            "_MSC_VER" => 1950,
            "_WIN32_WINNT" | "WINVER" => 0x0A00,
            "NTDDI_VERSION" => 0x0A00_0010,
            _ => return None,
        })
    }

    fn defined(&self, name: &str) -> bool {
        self.defines.contains_key(name) || self.predefined(name).is_some()
    }

    fn condition(&self, text: &'a str) -> bool {
        let known = Types::default();
        let mut inner = Lexer::new(text, self.ptr);
        if inner.run().is_err() {
            return false;
        }
        let mut toks: Vec<(T, u32)> = vec![];
        let mut i = 0;
        // Settle names first: what remains is plain arithmetic.
        while let Some(&(t, line)) = inner.toks.get(i) {
            i += 1;
            let t = match t {
                T::Id("defined") => {
                    let open = inner.toks.get(i).is_some_and(|t| t.0 == T::Op("("));
                    i += open as usize;
                    let name = if let Some((T::Id(n), _)) = inner.toks.get(i) { *n } else { "" };
                    i += 1 + open as usize;
                    T::Num(self.defined(name) as u64)
                }
                // A macro such as WINAPI_FAMILY_PARTITION(...): assume a desktop program.
                T::Id(_) if inner.toks.get(i).is_some_and(|t| t.0 == T::Op("(")) => {
                    let mut depth = 0;
                    while let Some((t, _)) = inner.toks.get(i) {
                        i += 1;
                        depth += (*t == T::Op("(")) as i32 - (*t == T::Op(")")) as i32;
                        if depth == 0 {
                            break;
                        }
                    }
                    T::Num(1)
                }
                T::Id(n) if !self.defines.contains_key(n) => T::Num(self.predefined(n).unwrap_or(0)),
                t => t,
            };
            toks.push((t, line));
        }
        let mut p = Parser::raw(toks, self.ptr, &known, false);
        p.defines = self.defines.clone();
        p.expression().is_ok_and(|v| v != 0)
    }

    fn run(&mut self) -> Result<(), String> {
        let b = self.src.as_bytes();
        let mut fresh = true;
        while let Some(&c) = b.get(self.at) {
            let from = self.at;
            match c {
                b'\n' => {
                    self.line += 1;
                    self.at += 1;
                    fresh = true;
                    continue;
                }
                b' ' | b'\t' | b'\r' | b'\\' | 0 | 0x0B | 0x0C => {
                    self.at += 1;
                    continue;
                }
                b'/' if b[from..].starts_with(b"/*") => {
                    self.comment();
                    continue;
                }
                b'/' if b[from..].starts_with(b"//") => {
                    self.at += b[from..].iter().position(|&b| b == b'\n').unwrap_or(b.len() - from);
                    continue;
                }
                b'#' if fresh => {
                    self.at += 1;
                    self.directive()?;
                    continue;
                }
                _ if !self.reading() => {
                    self.at += b[from..].iter().position(|&b| b == b'\n').unwrap_or(b.len() - from);
                    continue;
                }
                _ => {}
            }
            fresh = false;
            let tok = if c.is_ascii_digit() {
                self.number()?
            } else if ident(c) {
                self.at += b[from..].iter().position(|&b| !ident(b)).unwrap_or(b.len() - from);
                let word = &self.src[from..self.at];
                if matches!(b.get(self.at), Some(b'"' | b'\'')) && matches!(word, "L" | "u" | "U" | "u8" | "R") {
                    continue;
                }
                T::Id(word)
            } else if c == b'"' || c == b'\'' {
                self.quoted(c)?
            } else {
                const LONG: [&str; 14] = ["...", "<<", ">>", "::", "->", "&&", "||", "==", "!=", "<=", ">=", "##", "[[", "]]"];
                let rest = &self.src[from..];
                // `[[` only opens a C++ attribute when nothing could be indexed.
                let op = LONG.iter().find(|o| rest.starts_with(**o) && !(matches!(**o, "[[" | "]]")));
                self.at += op.map_or(1, |o| o.len());
                T::Op(&self.src[from..self.at])
            };
            self.toks.push((tok, self.line));
            if self.toks.len() > 20_000_000 {
                return Err(format!("line {}: too much source", self.line));
            }
        }
        Ok(())
    }

    fn number(&mut self) -> Result<T<'a>, String> {
        let from = self.at;
        let b = self.src.as_bytes();
        while self.at < b.len() && (b[self.at].is_ascii_alphanumeric() || matches!(b[self.at], b'.' | b'\'' | b'_')) {
            self.at += 1;
        }
        let text = &self.src[from..self.at];
        let clean: String = text.chars().filter(|c| !matches!(c, '\'' | '_')).collect::<String>().to_ascii_lowercase();
        let (digits, radix) = match clean.as_bytes() {
            [b'0', b'x', ..] => (&clean[2..], 16),
            [b'0', b'b', ..] => (&clean[2..], 2),
            [b'0', _, ..] => (&clean[1..], 8),
            _ => (&clean[..], 10),
        };
        let end = digits.find(|c: char| !c.is_digit(radix)).unwrap_or(digits.len());
        let suffix = &digits[end..];
        let ok = matches!(suffix.trim_start_matches('u'), "" | "l" | "ll" | "lu" | "llu" | "i64" | "i32" | "i16" | "i8" | "z") || suffix.starts_with('.') || suffix.starts_with('e') || suffix.starts_with('f');
        let value = if end == 0 && radix == 8 { Some(0) } else { u64::from_str_radix(&digits[..end], radix).ok() };
        match value {
            Some(v) if ok => Ok(T::Num(v)),
            _ => Err(format!("line {}: '{text}' is not a number", self.line)),
        }
    }

    fn quoted(&mut self, quote: u8) -> Result<T<'a>, String> {
        let b = self.src.as_bytes();
        let from = self.at + 1;
        let mut i = from;
        while b.get(i).is_some_and(|&c| c != quote && c != b'\n') {
            i += 1 + (b[i] == b'\\') as usize;
        }
        if b.get(i) != Some(&quote) {
            return Err(format!("line {}: a {} is never closed", self.line, if quote == b'"' { "string" } else { "character" }));
        }
        self.at = i + 1;
        let text = self.src.get(from..i).unwrap_or("");
        if quote == b'"' {
            return Ok(T::Text(text));
        }
        let raw = text.as_bytes();
        Ok(T::Num(match raw {
            [b'\\', rest @ ..] => match rest.first() {
                Some(b'n') => 10,
                Some(b'r') => 13,
                Some(b't') => 9,
                Some(b'0') if rest.len() == 1 => 0,
                Some(b'x') => u64::from_str_radix(&text[2..], 16).unwrap_or(0),
                Some(&c) => c as u64,
                None => 0,
            },
            // 'abcd' has its first character on top.
            _ => raw.iter().take(8).fold(0, |v, &c| v << 8 | c as u64),
        }))
    }
}

#[derive(Clone, Debug)]
struct RawField<'a> {
    name: &'a str,
    ty: Type,
    bits: Option<u64>,
    align: u32,
    line: u32,
}

#[derive(Clone, Debug)]
enum RawKind<'a> {
    Record { union: bool, fields: Vec<RawField<'a>>, bases: Vec<(Type, u32)>, vtable: bool },
    Enum { flags: bool, values: Vec<(Arc<str>, u64)>, size: u32 },
    Alias(Type),
    /// Declared, not defined.
    Opaque,
}

#[derive(Clone, Debug)]
struct Raw<'a> {
    name: Arc<str>,
    kind: RawKind<'a>,
    pack: u32,
    align: u32,
    line: u32,
    /// How far it goes as a base, once it has been laid out. 0 if that is all of it.
    core: u64,
}

enum State {
    Waiting,
    Busy,
    Done(Box<Def>),
    Failed,
}

struct Specifiers {
    ty: Type,
    typedef: bool,
    skip: bool,
    align: u32,
    /// Index of a struct or enum without a tag, still to be named.
    unnamed: Option<usize>,
    /// Defined a tagged type here.
    defined: bool,
}

struct Parser<'a, 'k> {
    toks: Vec<(T<'a>, u32)>,
    at: usize,
    ptr: u8,
    known: &'k Types,
    lenient: bool,
    problems: Vec<String>,
    defines: HashMap<&'a str, &'a str>,
    consts: HashMap<Arc<str>, u64>,
    raw: Vec<Raw<'a>>,
    index: HashMap<Arc<str>, usize>,
    state: Vec<State>,
    pack: u32,
    packs: Vec<(u32, &'a str)>,
    depth: usize,
}

fn round(v: u64, align: u32) -> u64 {
    v.next_multiple_of(align.max(1) as u64)
}

const TAGS: [&str; 6] = ["struct", "union", "class", "enum", "interface", "__interface"];

/// Words that say nothing about layout.
fn noise(w: &str) -> bool {
    matches!(
        w,
        "const" | "volatile" | "extern" | "inline" | "register" | "mutable" | "explicit" | "constexpr" | "consteval" | "CONST" | "VOLATILE" | "static" | "restrict" | "auto" | "typename" | "final" | "friend" | "signed_"
            | "IN" | "OUT" | "OPTIONAL" | "FAR" | "NEAR" | "far" | "near" | "UNALIGNED" | "UNALIGNED64" | "POINTER_64" | "WINAPI" | "APIENTRY" | "CALLBACK" | "PASCAL" | "NTAPI" | "WINAPIV" | "WSAAPI" | "STDMETHODCALLTYPE" | "STDAPICALLTYPE" | "FASTCALL"
            | "NTSYSAPI" | "NTSYSCALLAPI" | "NTKERNELAPI" | "WINBASEAPI" | "WINUSERAPI" | "WINADVAPI" | "WINGDIAPI" | "DECLSPEC_IMPORT" | "EXTERN_C" | "MIDL_CONST" | "RPC_FAR" | "GCC_FORMAT_ATTR"
            | "DUMMYUNIONNAME" | "DUMMYUNIONNAME2" | "DUMMYUNIONNAME3" | "DUMMYUNIONNAME4" | "DUMMYUNIONNAME5" | "DUMMYUNIONNAME6" | "DUMMYUNIONNAME7" | "DUMMYUNIONNAME8" | "DUMMYUNIONNAME9" | "DUMMYSTRUCTNAME" | "DUMMYSTRUCTNAME2" | "DUMMYSTRUCTNAME3" | "DUMMYSTRUCTNAME4" | "DUMMYSTRUCTNAME5"
    ) || w.starts_with("__") && !matches!(w, "__int8" | "__int16" | "__int32" | "__int64" | "__int128" | "__interface" | "__ptr32" | "__ptr64" | "__wchar_t" | "__time32_t" | "__time64_t" | "__int64_t" | "__m128" | "__m128i" | "__m128d" | "__vfptr" | "__bitmask") && matches!(
        w,
        "__cdecl" | "__stdcall" | "__fastcall" | "__thiscall" | "__vectorcall" | "__clrcall" | "__usercall" | "__userpurge" | "__noreturn" | "__inline" | "__inline__" | "__forceinline" | "__unaligned" | "__restrict" | "__restrict__" | "__const" | "__volatile" | "__volatile__" | "__extension__" | "__hidden" | "__cppobj" | "__fixed" | "__w64" | "__signed__"
            | "__in" | "__out" | "__inout" | "__in_opt" | "__out_opt" | "__inout_opt" | "__reserved" | "__sptr" | "__uptr" | "__RPC_FAR" | "__RPC_STUB" | "__RPC_USER" | "__callback" | "__nullterminated" | "__nonvolatile" | "__unused" | "__shifted_" | "__declspec_"
    )
}

/// Annotations that may take arguments.
fn annotation(w: &str) -> bool {
    let b = w.as_bytes();
    b.len() > 2 && b[0] == b'_' && b[1].is_ascii_uppercase() && b[b.len() - 1] == b'_'
        || ["__field", "__in_", "__out_", "__inout_", "__deref", "__range", "__success", "__drv_", "__kernel_", "__checkReturn", "__shifted", "__struct_bcount", "__declspec_", "__out_data"].iter().any(|p| w.starts_with(p))
        || matches!(w, "DEPRECATED" | "_Struct_size_bytes_" | "__offset" | "__asm")
}

impl<'a, 'k> Parser<'a, 'k> {
    fn new(source: &'a str, ptr: u8, known: &'k Types, lenient: bool) -> Result<Self, String> {
        let mut lexer = Lexer::new(source, ptr);
        lexer.run()?;
        let mut p = Self::raw(lexer.toks, ptr, known, lenient);
        p.defines = lexer.defines;
        Ok(p)
    }

    fn raw(toks: Vec<(T<'a>, u32)>, ptr: u8, known: &'k Types, lenient: bool) -> Self {
        Self { toks, at: 0, ptr, known, lenient, problems: vec![], defines: HashMap::new(), consts: HashMap::new(), raw: vec![], index: HashMap::new(), state: vec![], pack: 8, packs: vec![], depth: 0 }
    }

    fn peek(&self) -> T<'a> {
        self.ahead(0)
    }
    fn ahead(&self, n: usize) -> T<'a> {
        self.toks.get(self.at + n).map_or(T::End, |t| t.0)
    }
    fn next(&mut self) -> T<'a> {
        let t = self.peek();
        self.at += 1;
        t
    }
    fn line(&self) -> u32 {
        self.toks.get(self.at).or(self.toks.last()).map_or(1, |t| t.1)
    }
    fn is(&self, op: &str) -> bool {
        self.peek() == T::Op(op)
    }
    fn eat(&mut self, op: &str) -> bool {
        let yes = self.is(op);
        self.at += yes as usize;
        yes
    }
    fn err<X>(&self, msg: impl std::fmt::Display) -> Result<X, String> {
        Err(format!("line {}: {msg}", self.line()))
    }
    fn shown(&self) -> String {
        match self.peek() {
            T::Id(s) | T::Op(s) => format!("'{s}'"),
            T::Num(n) => format!("'{n}'"),
            T::Text(s) => format!("\"{s}\""),
            T::Pack(_) => "#pragma pack".into(),
            T::End => "the end".into(),
        }
    }
    fn expect(&mut self, op: &str, place: &str) -> Result<(), String> {
        if self.eat(op) {
            return Ok(());
        }
        // The mistake is usually at the end of the line before.
        let line = self.at.checked_sub(1).and_then(|i| self.toks.get(i)).map_or(1, |t| t.1);
        Err(format!("line {line}: expected '{op}' {place}, found {}", self.shown()))
    }

    fn deeper(&mut self) -> Result<(), String> {
        self.depth += 1;
        if self.depth > MAX_DEPTH { self.err("nested too deeply") } else { Ok(()) }
    }

    /// Past a balanced group starting at the current token.
    fn group(&mut self) {
        let mut depth = 0i32;
        loop {
            match self.next() {
                T::Op("(" | "[" | "{") => depth += 1,
                T::Op(")" | "]" | "}") => depth -= 1,
                T::End => return,
                _ => {}
            }
            if depth <= 0 {
                return;
            }
        }
    }

    /// Past the `;` that ends this declaration, or the body of a function.
    fn skip_declaration(&mut self) {
        loop {
            match self.peek() {
                T::End | T::Op("}") => return,
                T::Op(";") => {
                    self.at += 1;
                    return;
                }
                T::Op("{") => {
                    self.group();
                    self.eat(";");
                    return;
                }
                T::Op("(" | "[") => self.group(),
                T::Op("=") => {
                    // An initialiser's braces do not end the declaration.
                    self.at += 1;
                    if self.is("{") {
                        self.group();
                    }
                }
                _ => self.at += 1,
            }
        }
    }

    fn set_pack(&mut self, args: &'a str) -> Result<(), String> {
        for arg in args.split(',').map(str::trim) {
            match arg {
                "push" => self.packs.push((self.pack, "")),
                "pop" => {
                    if let Some(p) = self.packs.pop() {
                        self.pack = p.0;
                    }
                }
                "" if args.trim().is_empty() => self.pack = 8,
                "" | "show" => {}
                _ => match arg.parse::<u32>().ok().or_else(|| self.lookup(arg).map(|v| v as u32)) {
                    Some(n @ (1 | 2 | 4 | 8 | 16)) => self.pack = n,
                    Some(n) => return self.err(format!("packing must be 1, 2, 4, 8 or 16, not {n}")),
                    // A label. Popping by label unwinds to where it was pushed.
                    None if args.trim_start().starts_with("pop") => {
                        while let Some(p) = self.packs.last().copied().filter(|_| self.packs.iter().any(|p| p.1 == arg)) {
                            self.packs.pop();
                            self.pack = p.0;
                            if p.1 == arg {
                                break;
                            }
                        }
                    }
                    None => {
                        if let Some(p) = self.packs.last_mut() {
                            p.1 = arg;
                        }
                    }
                },
            }
        }
        if self.packs.len() > 10_000 {
            return self.err("too many #pragma pack(push)");
        }
        Ok(())
    }

    // Whole source.

    fn unit(&mut self) -> Result<(), String> {
        loop {
            let from = self.at;
            let depth = self.depth;
            match self.declaration() {
                Ok(true) => {}
                Ok(false) => return Ok(()),
                Err(e) if self.lenient => {
                    self.problems.push(e);
                    self.depth = depth;
                    self.at = from;
                    self.skip_declaration();
                    if self.at == from {
                        self.at += 1;
                    }
                }
                Err(e) => return Err(e),
            }
        }
    }

    /// Is this a function, going by its shape? Those are skipped without being understood.
    fn function_ahead(&self) -> bool {
        let mut i = 0;
        let mut words = 0;
        loop {
            match self.ahead(i) {
                T::Id("typedef" | "using") => return false,
                T::Id(w) if TAGS.contains(&w) => return false,
                T::Id(w) => {
                    words += 1;
                    if annotation(w) || matches!(w, "__declspec" | "__attribute__" | "alignas") {
                        words -= 1;
                        if self.ahead(i + 1) == T::Op("(") {
                            i = self.group_end(i + 1);
                            continue;
                        }
                    }
                }
                T::Op("(") => return words > 0 && !matches!(self.ahead(i + 1), T::Op("*")),
                T::Op("*" | "&" | "::" | "~") => {}
                _ => return false,
            }
            i += 1;
        }
    }

    fn group_end(&self, mut i: usize) -> usize {
        let mut depth = 0;
        loop {
            match self.ahead(i) {
                T::Op("(" | "[" | "{") => depth += 1,
                T::Op(")" | "]" | "}") => depth -= 1,
                T::End => return i,
                _ => {}
            }
            i += 1;
            if depth <= 0 {
                return i;
            }
        }
    }

    fn declaration(&mut self) -> Result<bool, String> {
        match self.peek() {
            T::End => return Ok(false),
            T::Op(";") => self.at += 1,
            // The end of a namespace or `extern "C"`.
            T::Op("}") if self.depth > 0 => {
                self.depth -= 1;
                self.at += 1;
            }
            T::Op("}") => return self.err("this '}' closes nothing"),
            T::Pack(a) => {
                self.set_pack(a)?;
                self.at += 1;
            }
            T::Id("extern") if matches!(self.ahead(1), T::Text(_)) => {
                self.at += 2;
                if self.eat("{") {
                    self.deeper()?;
                }
            }
            T::Id("namespace") => {
                while !matches!(self.peek(), T::Op("{" | ";") | T::End) {
                    self.at += 1;
                }
                if self.eat("{") {
                    self.deeper()?;
                }
            }
            T::Id("template") => {
                self.at += 1;
                self.angles();
                self.skip_declaration();
            }
            T::Id("using") => self.using()?,
            T::Id("__pragma" | "_Pragma") => self.pragma()?,
            T::Id("static_assert" | "_Static_assert" | "C_ASSERT" | "DEFINE_GUID" | "OPERATOR") => self.skip_declaration(),
            T::Id("DECLARE_HANDLE") if self.ahead(1) == T::Op("(") => {
                if let T::Id(n) = self.ahead(2) {
                    let line = self.line();
                    self.declare(n.into(), RawKind::Alias(Type::Prim(Prim::Hex(self.ptr))), 0, line);
                }
                self.at += 1;
                self.group();
                self.eat(";");
            }
            T::Id("DEFINE_ENUM_FLAG_OPERATORS" | "DEFINE_ENUM_FLAG_OPERATORS_") if self.ahead(1) == T::Op("(") => {
                if let T::Id(n) = self.ahead(2) {
                    self.mark_flags(n);
                }
                self.at += 1;
                self.group();
                self.eat(";");
            }
            _ if self.function_ahead() => self.skip_declaration(),
            _ => self.plain()?,
        }
        Ok(true)
    }

    fn mark_flags(&mut self, name: &str) {
        let mut name: Arc<str> = name.into();
        for _ in 0..8 {
            match self.index.get(&name).map(|&i| &mut self.raw[i].kind) {
                Some(RawKind::Enum { flags, .. }) => *flags = true,
                // Already laid out.
                Some(RawKind::Opaque) => {
                    if let Some(State::Done(d)) = self.index.get(&name).map(|&i| &mut self.state[i])
                        && let Kind::Enum { flags, .. } = &mut d.kind
                    {
                        *flags = true;
                    }
                }
                Some(RawKind::Alias(Type::Named(n))) => {
                    name = n.clone();
                    continue;
                }
                _ => {}
            }
            return;
        }
    }

    fn pragma(&mut self) -> Result<(), String> {
        self.at += 1;
        let from = self.at;
        self.group();
        // The lexer only recognises the `#pragma` form.
        let mut inner = self.toks[from.min(self.toks.len())..self.at.min(self.toks.len())].iter().map(|t| t.0).skip(1);
        if inner.next() != Some(T::Id("pack")) {
            return Ok(());
        }
        for t in inner {
            match t {
                T::Id("push") => self.packs.push((self.pack, "")),
                T::Id("pop") => self.pack = self.packs.pop().map_or(8, |p| p.0),
                T::Num(n @ (1 | 2 | 4 | 8 | 16)) => self.pack = n as u32,
                _ => {}
            }
        }
        Ok(())
    }

    /// Past `<...>`.
    fn angles(&mut self) {
        if !self.is("<") {
            return;
        }
        let mut depth = 0i32;
        loop {
            match self.next() {
                T::Op("<") => depth += 1,
                T::Op(">") => depth -= 1,
                T::Op(">>") => depth -= 2,
                T::Op("(") => {
                    self.at -= 1;
                    self.group();
                }
                T::Op(";" | "{" | "}") | T::End => {
                    self.at -= 1;
                    return;
                }
                _ => {}
            }
            if depth <= 0 {
                return;
            }
        }
    }

    fn using(&mut self) -> Result<(), String> {
        if let (T::Id(name), T::Op("=")) = (self.ahead(1), self.ahead(2)) {
            let line = self.line();
            self.at += 3;
            let s = self.specifiers(Some(name))?;
            let (_, ty) = self.declarator(s.ty)?;
            self.declare(name.into(), RawKind::Alias(ty), 0, line);
        }
        self.skip_declaration();
        Ok(())
    }

    /// `typedef ...;`, a struct or enum, or a variable, which is ignored.
    fn plain(&mut self) -> Result<(), String> {
        let line = self.line();
        let before = self.at;
        let s = self.specifiers(None)?;
        if self.eat(";") {
            return Ok(());
        }
        loop {
            let (name, ty) = self.declarator(s.ty.clone())?;
            if name.is_empty() {
                // An unknown macro alone on a line.
                if matches!(self.peek(), T::End) && !s.defined && s.unnamed.is_none() && !s.typedef {
                    return self.err(format!("'{}' is not a declaration", self.toks.get(before).map_or(String::new(), |t| match t.0 {
                        T::Id(s) | T::Op(s) => s.into(),
                        _ => "this".into(),
                    })));
                }
                let missing = s.defined || s.unnamed.is_some();
                return if missing { self.expect(";", "after '}'") } else { self.err(format!("expected a name, found {}", self.shown())) };
            }
            if s.typedef {
                let same = matches!(&ty, Type::Named(n) if **n == *name);
                // `typedef struct _X X;` must not undo a definition of X.
                if !same {
                    self.declare(name.into(), RawKind::Alias(ty), s.align, line);
                }
            } else if matches!(ty, Type::Function) {
                self.skip_declaration();
                return Ok(());
            }
            if !s.typedef && self.is("=") {
                self.skip_declaration();
                return Ok(());
            }
            if !self.eat(",") {
                break;
            }
        }
        // GCC puts attributes here.
        self.attributes(&mut 0, &mut false)?;
        self.expect(";", "after this declaration")
    }

    fn declare(&mut self, name: Arc<str>, kind: RawKind<'a>, align: u32, line: u32) -> usize {
        let raw = Raw { name: name.clone(), kind, pack: self.pack, align, line, core: 0 };
        match self.index.get(&name) {
            Some(&i) => {
                // A forward declaration must not hide the real thing.
                if !matches!(raw.kind, RawKind::Opaque) {
                    self.raw[i] = raw;
                    self.state[i] = State::Waiting;
                }
                i
            }
            None => {
                self.index.insert(name, self.raw.len());
                self.raw.push(raw);
                self.state.push(State::Waiting);
                self.raw.len() - 1
            }
        }
    }

    // One declaration.

    /// `__declspec(...)` and friends at the current position, if any.
    fn attributes(&mut self, align: &mut u32, packed: &mut bool) -> Result<bool, String> {
        let mut any = false;
        loop {
            match self.peek() {
                T::Id("__declspec" | "__attribute__" | "__attribute" | "_declspec") => {
                    self.at += 1;
                    if !self.is("(") {
                        continue;
                    }
                    let end = self.at + self.group_end(0);
                    while self.at < end.min(self.toks.len()) {
                        match self.next() {
                            T::Id("align" | "aligned" | "__aligned__") => {
                                *align = (*align).max(if self.eat("(") {
                                    let n = self.alignment()?;
                                    self.expect(")", "after the alignment")?;
                                    n
                                } else {
                                    16
                                });
                            }
                            T::Id("packed" | "__packed__") => *packed = true,
                            _ => {}
                        }
                    }
                    self.at = end;
                }
                T::Id("alignas" | "_Alignas" | "DECLSPEC_ALIGN" | "__ALIGNED") => {
                    self.at += 1;
                    self.expect("(", "after alignas")?;
                    let n = if self.type_ahead() {
                        let t = self.type_name()?;
                        let line = self.line();
                        self.measure(&t, line)?.1
                    } else {
                        self.alignment()?
                    };
                    self.expect(")", "after the alignment")?;
                    *align = (*align).max(n);
                }
                T::Id("DECLSPEC_NOVTABLE" | "DECLSPEC_CACHEALIGN") => self.at += 1,
                T::Id("MIDL_INTERFACE" | "DECLSPEC_UUID" | "DECLSPEC_XFGVIRT") if self.ahead(1) == T::Op("(") => {
                    self.at += 1;
                    self.group();
                }
                T::Id("__pragma" | "_Pragma") => self.pragma()?,
                T::Id(w) if annotation(w) => {
                    self.at += 1;
                    if self.is("(") {
                        self.group();
                    }
                }
                T::Op("[") if self.ahead(1) == T::Op("[") => self.group(),
                _ => return Ok(any),
            }
            any = true;
        }
    }

    fn alignment(&mut self) -> Result<u32, String> {
        let n = self.expression()?;
        if (1..=8192).contains(&n) && (n as u64).is_power_of_two() { Ok(n as u32) } else { self.err(format!("alignment must be a power of two up to 8192, not {n}")) }
    }

    /// Everything before the declarator. `owner` names the enclosing struct.
    fn specifiers(&mut self, owner: Option<&str>) -> Result<Specifiers, String> {
        let mut s = Specifiers { ty: Type::Prim(Prim::Int(4, true)), typedef: false, skip: false, align: 0, unnamed: None, defined: false };
        let mut found = false;
        let (mut signed, mut unsigned, mut long, mut short) = (false, false, 0, false);
        let mut word: Option<&str> = None;
        loop {
            if self.attributes(&mut s.align, &mut false)? {
                continue;
            }
            match self.peek() {
                T::Id("typedef") => s.typedef = true,
                T::Id("static" | "friend") => s.skip = true,
                T::Id("signed" | "__signed") => signed = true,
                T::Id("unsigned") => unsigned = true,
                T::Id("long") if !found => long += 1,
                T::Id("short") if !found => short = true,
                T::Id(w @ ("int" | "char" | "float" | "double" | "void" | "bool" | "_Bool" | "__int8" | "__int16" | "__int32" | "__int64" | "__int128")) if !found && word.is_none() => word = Some(w),
                T::Id(w) if noise(w) => {}
                T::Id(w) if TAGS.contains(&w) && !found => {
                    self.at += 1;
                    self.aggregate(w, owner, &mut s)?;
                    found = true;
                    continue;
                }
                T::Id(w) if !found && word.is_none() && !signed && !unsigned && long == 0 && !short => {
                    // `FOO_API struct X`: an unknown macro.
                    if matches!(self.ahead(1), T::Id(t) if TAGS.contains(&t)) {
                        self.at += 1;
                        continue;
                    }
                    if self.ahead(1) == T::Op("(") && let Some(ty) = self.leading(w)? {
                        s.ty = ty;
                        found = true;
                        continue;
                    }
                    if self.ahead(1) == T::Op("(") && !matches!(self.ahead(2), T::Op("*") | T::Id(_)) {
                        return self.err(format!("'{w}(' is not understood here"));
                    }
                    let name = self.qualified();
                    s.ty = self.spelled(&name);
                    found = true;
                    continue;
                }
                _ => break,
            }
            self.at += 1;
        }
        if found {
            return Ok(s);
        }
        let int = |n| Type::Prim(Prim::Int(n, !unsigned));
        s.ty = match word {
            Some("void") => Type::Prim(Prim::Void),
            Some("bool" | "_Bool") => Type::Prim(Prim::Bool(1)),
            Some("float") => Type::Prim(Prim::Float(4)),
            Some("double") => Type::Prim(Prim::Float(8)),
            Some("char") if !signed && !unsigned => Type::Prim(Prim::Char(1)),
            // What IDA calls __int8 is text about as often as it is a number.
            Some("__int8") if !signed && !unsigned => Type::Prim(Prim::Char(1)),
            Some("char" | "__int8") => int(1),
            Some("__int16") => int(2),
            Some("__int64") => int(8),
            Some("__int128") => Type::Array(Box::new(Type::Prim(Prim::Hex(8))), 2),
            _ if short => int(2),
            _ if long >= 2 => int(8),
            None if long == 0 && !signed && !unsigned => {
                return self.err(match self.peek() {
                    T::End => "the declaration is unfinished".into(),
                    _ => format!("expected a type, found {}", self.shown()),
                });
            }
            _ => int(4),
        };
        Ok(s)
    }

    /// `RVA(T)` and the like, or `LIST_ENTRY(T, Links)`. None if `word` is neither, or a type of
    /// that name in front of a declarator: `RVA (*get)(int)`.
    fn leading(&mut self, word: &str) -> Result<Option<Type>, String> {
        let inside = (2..).map(|n| self.ahead(n)).find(|t| !matches!(t, T::Id(w) if noise(w)));
        if matches!(inside, Some(T::Op("*" | "^" | "&"))) {
            return Ok(None);
        }
        if word == "LIST_ENTRY" {
            self.at += 2;
            let owner = self.qualified();
            let owner = self.intern(&owner);
            self.expect(",", "after the struct the entries are in")?;
            let T::Id(field) = self.next() else { return self.err("expected the field that holds the entry") };
            self.expect(")", "after the field")?;
            return Ok(Some(Type::List(owner, field.into())));
        }
        let Some(&(_, anchor, size)) = OFFSETS.iter().find(|o| o.0 == word) else { return Ok(None) };
        self.at += 2;
        self.deeper()?;
        let to = self.type_name()?;
        self.depth -= 1;
        self.expect(")", "after what the offset leads to")?;
        Ok(Some(Type::Offset(anchor, size, Box::new(to))))
    }

    /// `a::b<c>::d` as written, without spaces.
    fn qualified(&mut self) -> std::borrow::Cow<'a, str> {
        let mut name: std::borrow::Cow<'a, str> = match self.next() {
            T::Id(s) => s.into(),
            _ => "".into(),
        };
        loop {
            if self.is("<") {
                let from = self.at;
                self.angles();
                let text: Vec<&str> = self.toks[from..self.at.min(self.toks.len())].iter().map(|t| if let T::Id(s) | T::Op(s) = t.0 { s } else { "" }).collect();
                // Only if somebody knows this exact instance; otherwise the name alone must do.
                let full = format!("{name}{}", text.concat());
                if self.known.get(&full).is_some() {
                    name = full.into();
                }
            }
            match (self.peek(), self.ahead(1)) {
                (T::Op("::"), T::Id(s)) => {
                    self.at += 2;
                    name = format!("{name}::{s}").into();
                }
                _ => return name,
            }
        }
    }

    /// Plain C names become numbers right away; the rest is settled once everything was read.
    fn spelled(&self, name: &str) -> Type {
        match name {
            "int8_t" | "int16_t" | "int32_t" | "int64_t" | "uint8_t" | "uint16_t" | "uint32_t" | "uint64_t" | "__wchar_t" | "wchar_t" | "char16_t" | "char32_t" if !self.index.contains_key(name) => base(name, self.ptr).unwrap_or(Type::Function),
            _ => Type::Named(self.intern(name)),
        }
    }

    fn intern(&self, name: &str) -> Arc<str> {
        match self.index.get_key_value(name) {
            Some((k, _)) => k.clone(),
            None => self.known.get(name).map_or_else(|| name.into(), |d| d.name.clone()),
        }
    }

    /// After `struct`, `enum` and so on.
    fn aggregate(&mut self, word: &str, owner: Option<&str>, s: &mut Specifiers) -> Result<(), String> {
        let line = self.line();
        let mut align = 0;
        let mut packed = false;
        let mut flags = false;
        let mut name = String::new();
        loop {
            if self.attributes(&mut align, &mut packed)? {
                continue;
            }
            match self.peek() {
                T::Id("__bitmask") => {
                    flags = true;
                    self.at += 1;
                }
                T::Id(w) if noise(w) => self.at += 1,
                T::Id("class" | "struct") if word == "enum" => self.at += 1,
                T::Id(_) if name.is_empty() => name = self.qualified().into_owned(),
                // `struct EXPORT_MACRO Name {`
                T::Id(_) if matches!(self.ahead(1), T::Op("{" | ":")) => name = self.qualified().into_owned(),
                _ => break,
            }
        }
        let bitfield = owner.is_some() && matches!((self.peek(), self.ahead(1), self.ahead(2)), (T::Op(":"), T::Num(_), T::Op(";" | ",")));
        let body = self.is("{") || self.is(":") && !bitfield;
        if name.is_empty() && !body {
            return self.err(format!("expected a name or '{{' after '{word}', found {}", self.shown()));
        }
        if !body {
            s.ty = Type::Named(self.intern(&name));
            if self.is(";") || s.typedef {
                if !self.index.contains_key(&*name) && self.known.get(&name).is_none() {
                    // A forward-declared enum is an int; anything else could be any size.
                    let kind = if word == "enum" { RawKind::Enum { flags: false, values: vec![], size: 4 } } else { RawKind::Opaque };
                    self.declare(name.as_str().into(), kind, 0, line);
                }
                s.defined = true;
            }
            return Ok(());
        }
        self.deeper()?;
        let (kind, pack) = if word == "enum" { (self.enumeration(flags)?, self.pack) } else { self.record(word, &name)? };
        self.depth -= 1;
        // `} __attribute__((packed))`
        self.attributes(&mut align, &mut packed)?;
        align = align.max(std::mem::take(&mut s.align));
        let unnamed = name.is_empty();
        let key: Arc<str> = if unnamed {
            match (self.name_ahead(), owner) {
                (Some(n), Some(o)) => format!("{o}::{n}").into(),
                (Some(n), None) if matches!(self.peek(), T::Id(_)) => n.into(),
                (Some(n), None) => format!("{n}::{word}").into(),
                (None, _) => format!("{}::{word}{}", owner.unwrap_or(""), self.raw.len()).into(),
            }
        } else if owner.is_some() && self.index.get(&*name).is_some_and(|&i| !matches!(self.raw[i].kind, RawKind::Opaque)) {
            format!("{}::{name}", owner.unwrap_or("")).into()
        } else {
            name.into()
        };
        let i = self.declare(key.clone(), kind, align, line);
        self.raw[i].pack = if packed { 1 } else { pack };
        s.ty = Type::Named(key);
        s.unnamed = unnamed.then_some(i);
        s.defined = !unnamed;
        Ok(())
    }

    /// The name the coming declarator introduces.
    fn name_ahead(&self) -> Option<&'a str> {
        (0..16).find_map(|i| match self.ahead(i) {
            T::Id(w) if noise(w) => None,
            T::Id(w) => Some(Some(w)),
            T::Op("*" | "(") => None,
            _ => Some(None),
        })?
    }

    fn enumeration(&mut self, mut flags: bool) -> Result<RawKind<'a>, String> {
        let mut size = 4;
        if self.eat(":") {
            let s = self.specifiers(None)?;
            let line = self.line();
            size = self.measure(&s.ty, line)?.0 as u32;
            if !matches!(size, 1 | 2 | 4 | 8) {
                return self.err("an enum must be based on an integer type");
            }
            if self.is(";") {
                return Ok(RawKind::Enum { flags, values: vec![], size });
            }
        }
        self.expect("{", "to start the enum")?;
        let mask = if size == 8 { u64::MAX } else { (1 << (size * 8)) - 1 };
        let mut values: Vec<(Arc<str>, u64)> = vec![];
        let mut next = 0i128;
        let mut explicit = 0;
        while !self.eat("}") {
            self.attributes(&mut 0, &mut false)?;
            let name = match self.peek() {
                T::Id(n) => n,
                T::Pack(_) => {
                    self.at += 1;
                    continue;
                }
                T::End => return self.err("the source ends inside an enum; is a '}' missing?"),
                _ => return self.err(format!("expected a name in the enum, found {}", self.shown())),
            };
            self.at += 1;
            self.attributes(&mut 0, &mut false)?;
            if self.eat("=") {
                next = self.expression()?;
                explicit += 1;
            }
            let name: Arc<str> = name.into();
            self.consts.insert(name.clone(), next as u64);
            values.push((name, next as u64 & mask));
            next = next.wrapping_add(1);
            if !self.eat(",") && !self.is("}") {
                return self.err(format!("expected ',' or '}}' after '{}', found {}", values.last().map_or("", |v| &v.0), self.shown()));
            }
        }
        // Distinct single bits, written out, are meant to be combined.
        let mut seen = 0u64;
        let bits = values.iter().filter(|v| v.1 != 0).all(|v| {
            let fresh = v.1.is_power_of_two() && seen & v.1 == 0;
            seen |= v.1;
            fresh
        });
        flags |= bits && explicit + 1 >= values.len() && seen.count_ones() >= 3;
        Ok(RawKind::Enum { flags, values, size })
    }

    fn record(&mut self, word: &str, name: &str) -> Result<(RawKind<'a>, u32), String> {
        let mut bases = vec![];
        if self.eat(":") {
            loop {
                while let T::Id(w @ ("public" | "private" | "protected" | "virtual")) = self.peek() {
                    if w == "virtual" {
                        return self.err("virtual base classes are not supported");
                    }
                    self.at += 1;
                }
                let line = self.line();
                if !matches!(self.peek(), T::Id(_)) {
                    return self.err(format!("expected a base class, found {}", self.shown()));
                }
                let base = self.qualified();
                bases.push((self.spelled(&base), line));
                if !self.eat(",") {
                    break;
                }
            }
        }
        self.expect("{", "to start the body")?;
        let pack = self.pack;
        let mut fields: Vec<RawField> = vec![];
        let mut vtable = false;
        let short = name.rsplit("::").next().unwrap_or(name);
        let owner = if name.is_empty() { format!("{word}{}", self.raw.len()) } else { name.to_string() };
        // `struct Tag {...};` inside a struct: a member in MSVC's C, only a type in C++.
        let mut tagged: Vec<(usize, Arc<str>)> = vec![];
        while !self.eat("}") {
            let line = self.line();
            match self.peek() {
                T::End => return Err(format!("line {line}: the source ends inside {}; is a '}}' missing?", if name.is_empty() { format!("a {word}") } else { format!("'{name}'") })),
                T::Op(";") => {
                    self.at += 1;
                    continue;
                }
                T::Pack(a) => {
                    self.set_pack(a)?;
                    self.at += 1;
                    continue;
                }
                T::Id("public" | "private" | "protected" | "signals" | "BEGIN_INTERFACE" | "END_INTERFACE") => {
                    self.at += 1;
                    self.eat(":");
                    continue;
                }
                T::Id("virtual") => {
                    vtable = true;
                    self.skip_declaration();
                    continue;
                }
                T::Id("using" | "friend" | "static" | "static_assert" | "template") => {
                    if self.eat_word("template") {
                        self.angles();
                    }
                    self.skip_declaration();
                    continue;
                }
                T::Op("~") => {
                    self.skip_declaration();
                    continue;
                }
                T::Id(n) if n == short && self.ahead(1) == T::Op("(") => {
                    self.skip_declaration();
                    continue;
                }
                // Clang puts `struct {` contents behind macros too; methods are only recognised by shape.
                _ if self.method_ahead() => {
                    self.skip_declaration();
                    continue;
                }
                _ => {}
            }
            let s = self.specifiers(Some(&owner))?;
            if s.typedef {
                while let (n, ty) = self.declarator(s.ty.clone())?
                    && !n.is_empty()
                {
                    self.declare(n.into(), RawKind::Alias(ty), 0, line);
                    if !self.eat(",") {
                        break;
                    }
                }
                self.expect(";", "after the typedef")?;
                continue;
            }
            // Without a name this is an anonymous member, unless it only declares a type.
            self.quiet();
            if self.is(";") {
                let body = s.defined && self.toks.get(self.at.wrapping_sub(1)).is_some_and(|t| t.0 == T::Op("}"));
                if body && let Type::Named(n) = &s.ty && !self.index.get(n).is_some_and(|&i| matches!(self.raw[i].kind, RawKind::Enum { .. })) {
                    tagged.push((fields.len(), n.clone()));
                }
                let enumeration = matches!(&s.ty, Type::Named(n) if self.index.get(n).is_some_and(|&i| matches!(self.raw[i].kind, RawKind::Enum { .. })));
                if matches!(s.ty, Type::Named(_)) && (!s.defined || body) && !enumeration {
                    fields.push(RawField { name: "", ty: s.ty, bits: None, align: s.align, line });
                }
                self.at += 1;
                continue;
            }
            loop {
                let line = self.line();
                let (n, ty) = if self.is(":") { ("", s.ty.clone()) } else { self.declarator(s.ty.clone())? };
                if matches!(ty, Type::Function) {
                    self.skip_declaration();
                    break;
                }
                let mut align = s.align;
                self.attributes(&mut align, &mut false)?;
                let bits = if self.eat(":") {
                    let n = self.expression()?;
                    Some(u64::try_from(n).map_err(|_| format!("line {line}: a bitfield cannot be {n} bits wide"))?)
                } else {
                    None
                };
                self.attributes(&mut align, &mut false)?;
                if n.is_empty() && bits.is_none() {
                    return self.err(format!("expected a field name, found {}", self.shown()));
                }
                fields.push(RawField { name: n, ty, bits, align, line });
                if fields.len() > 100_000 {
                    return self.err("too many fields");
                }
                if self.is("=") || bits.is_none() && self.is("{") {
                    // Default member initialiser.
                    while !matches!(self.peek(), T::Op("," | ";" | "}") | T::End) {
                        if matches!(self.peek(), T::Op("(" | "{" | "[")) { self.group() } else { self.at += 1 }
                    }
                }
                if self.eat(",") {
                    continue;
                }
                self.expect(";", &if n.is_empty() { "after the bitfield".into() } else { format!("after '{n}'") })?;
                break;
            }
        }
        let cpp = vtable || !bases.is_empty() || word == "class";
        for (i, tag) in tagged.into_iter().rev() {
            fn mentions(ty: &Type, tag: &str) -> bool {
                match ty {
                    Type::Named(n) => **n == *tag,
                    Type::Pointer(t) | Type::Array(t, _) | Type::Offset(_, _, t) | Type::Counted(t, _) => mentions(t, tag),
                    _ => false,
                }
            }
            if cpp || fields.iter().enumerate().any(|(j, f)| j != i && mentions(&f.ty, &tag)) {
                fields.remove(i);
            }
        }
        // `#pragma pack` counts where the struct ends.
        let pack = if self.pack != pack { self.pack } else { pack };
        Ok((RawKind::Record { union: word == "union", fields, bases, vtable }, pack))
    }

    fn eat_word(&mut self, w: &str) -> bool {
        let yes = self.peek() == T::Id(w);
        self.at += yes as usize;
        yes
    }

    /// Past words that carry no meaning.
    fn quiet(&mut self) {
        while matches!(self.peek(), T::Id(w) if noise(w)) {
            self.at += 1;
        }
    }

    /// `T name(...)` with a plain name, or an operator.
    fn method_ahead(&self) -> bool {
        let mut names = 0;
        for i in 0.. {
            match self.ahead(i) {
                T::Id("operator") => return true,
                T::Id(w) if annotation(w) || TAGS.contains(&w) || matches!(w, "__declspec" | "alignas" | "__attribute__" | "DECLSPEC_ALIGN") => return false,
                T::Id(w) if noise(w) => {}
                T::Id(_) => names += 1,
                T::Op("*" | "&" | "::" | "<" | ">") => {}
                T::Op("(") => return names >= 2 && !matches!(self.ahead(i + 1), T::Op("*")) && !matches!((self.ahead(i + 1), self.ahead(i + 2)), (T::Id(w), T::Op("*")) if noise(w)),
                _ => return false,
            }
        }
        false
    }

    /// Pointers, name, arrays and parameters around `ty`. The name may be empty.
    fn declarator(&mut self, mut ty: Type) -> Result<(&'a str, Type), String> {
        let mut stars = 0;
        loop {
            match self.peek() {
                T::Op("*" | "&" | "&&" | "^") => {
                    ty = Type::Pointer(Box::new(ty));
                    stars += 1;
                    if stars > 32 {
                        return self.err("too many levels of pointers");
                    }
                }
                // Fixed-width pointers do not follow the target's size.
                T::Id("__ptr32" | "POINTER_32") if self.ptr == 8 && matches!(ty, Type::Pointer(_)) => ty = Type::Prim(Prim::Hex(4)),
                T::Id("__ptr64" | "POINTER_64") if self.ptr == 4 && matches!(ty, Type::Pointer(_)) => ty = Type::Prim(Prim::Hex(8)),
                T::Id("__ptr32" | "__ptr64" | "POINTER_32") => {}
                T::Id(w) if noise(w) => {}
                T::Id(w) if annotation(w) => {
                    self.at += 1;
                    if self.is("(") {
                        self.group();
                    }
                    continue;
                }
                _ => break,
            }
            self.at += 1;
        }
        let mut inner = None;
        let mut name = "";
        let grouped = self.is("(") && matches!(self.ahead(1), T::Op("*" | "(" | "&" | "^") | T::Id(_)) && !matches!(self.ahead(1), T::Id(w) if w == "void" || w == "int");
        if grouped {
            inner = Some(self.at + 1);
            self.group();
        } else if let T::Id(n) = self.peek() {
            name = n;
            self.at += 1;
            while self.is("::") {
                self.at += 1;
                if let T::Id(n) = self.next() {
                    name = n;
                }
            }
        }
        let mut dims = vec![];
        loop {
            if self.is("[") {
                self.at += 1;
                self.attributes(&mut 0, &mut false)?;
                dims.push(if self.is("]") { Ok(0) } else { self.length()? });
                self.expect("]", "after the array size")?;
                if dims.len() > 16 {
                    return self.err("too many array dimensions");
                }
            } else if self.is("(") {
                self.group();
                ty = Type::Function;
                dims.clear();
            } else {
                break;
            }
        }
        for n in dims.into_iter().rev() {
            ty = array(ty, n);
        }
        let Some(inner) = inner else { return Ok((name, ty)) };
        self.deeper()?;
        let after = std::mem::replace(&mut self.at, inner);
        let r = self.declarator(ty)?;
        self.at = after;
        self.depth -= 1;
        Ok(r)
    }

    /// The length of an array: a constant, or a rule about fields such as `Count` or `Size / 4`.
    fn length(&mut self) -> Result<Result<u32, Arc<str>>, String> {
        let (from, depth) = (self.at, self.depth);
        let failed = match self.count() {
            Ok(n) => return Ok(Ok(n)),
            Err(e) => e,
        };
        (self.at, self.depth) = (from, depth);
        let mut rule = String::new();
        loop {
            match self.peek() {
                T::Op("]") | T::End if !rule.is_empty() => return Ok(Err(rule.into())),
                T::Op(o @ ("(" | ")")) => rule += o,
                T::Op(o @ ("+" | "-" | "*" | "/")) => rule += &format!(" {o} "),
                T::Id(n) if n != "sizeof" => rule += n,
                T::Num(n) => rule += &n.to_string(),
                _ => return Err(failed),
            }
            self.at += 1;
        }
    }

    fn count(&mut self) -> Result<u32, String> {
        let n = self.expression()?;
        if n < 0 {
            return self.err(format!("an array cannot have {n} elements"));
        }
        if n > MAX_SIZE as i128 { self.err(format!("an array of {n} elements is too large")) } else { Ok(n as u32) }
    }

    // Constant expressions.

    fn expression(&mut self) -> Result<i128, String> {
        self.deeper()?;
        let v = self.binary(0)?;
        let v = if self.eat("?") {
            let a = self.expression()?;
            self.expect(":", "in the condition")?;
            let b = self.expression()?;
            if v != 0 { a } else { b }
        } else {
            v
        };
        self.depth -= 1;
        Ok(v)
    }

    fn binary(&mut self, min: u8) -> Result<i128, String> {
        let mut a = self.unary()?;
        loop {
            let T::Op(op) = self.peek() else { return Ok(a) };
            let level = match op {
                "||" => 1,
                "&&" => 2,
                "|" => 3,
                "^" => 4,
                "&" => 5,
                "==" | "!=" => 6,
                "<" | ">" | "<=" | ">=" => 7,
                "<<" | ">>" => 8,
                "+" | "-" => 9,
                "*" | "/" | "%" => 10,
                _ => return Ok(a),
            };
            if level <= min {
                return Ok(a);
            }
            self.at += 1;
            let b = self.binary(level)?;
            let shift = |b: i128| u32::try_from(b).ok().filter(|&b| b < 64);
            a = match op {
                "||" => (a != 0 || b != 0) as i128,
                "&&" => (a != 0 && b != 0) as i128,
                "|" => a | b,
                "^" => a ^ b,
                "&" => a & b,
                "==" => (a == b) as i128,
                "!=" => (a != b) as i128,
                "<" => (a < b) as i128,
                ">" => (a > b) as i128,
                "<=" => (a <= b) as i128,
                ">=" => (a >= b) as i128,
                "<<" => shift(b).map_or(0, |b| a.wrapping_shl(b)),
                ">>" => shift(b).map_or(0, |b| a >> b),
                "+" => a.wrapping_add(b),
                "-" => a.wrapping_sub(b),
                "*" => a.wrapping_mul(b),
                _ if b == 0 => return self.err("division by zero"),
                "/" => a.wrapping_div(b),
                _ => a.wrapping_rem(b),
            };
        }
    }

    fn unary(&mut self) -> Result<i128, String> {
        self.deeper()?;
        let line = self.line();
        let v = match self.next() {
            T::Num(n) => n as i128,
            T::Op("-") => self.unary()?.wrapping_neg(),
            T::Op("+") => self.unary()?,
            T::Op("&") => match self.null_member(line)? {
                Some((at, _)) => at as i128,
                None => return Err(format!("line {line}: an address is not a constant")),
            },
            T::Op("~") => !self.unary()?,
            T::Op("!") => (self.unary()? == 0) as i128,
            T::Op("(") => {
                if self.type_ahead() {
                    let ty = self.type_name()?;
                    self.expect(")", "after the type")?;
                    let v = self.unary()?;
                    self.cast(&ty, v, line)?
                } else {
                    let v = self.expression()?;
                    self.expect(")", "to close the '('")?;
                    v
                }
            }
            T::Id(w @ ("sizeof" | "alignof" | "_Alignof" | "__alignof" | "TYPE_ALIGNMENT" | "__builtin_alignof")) => {
                if let Some((_, size)) = self.null_member(line)? {
                    self.depth -= 1;
                    return Ok(size as i128);
                }
                let paren = self.eat("(");
                if let T::Text(t) = self.peek() {
                    self.at += 1 + paren as usize;
                    self.depth -= 1;
                    return Ok(t.replace("\\\\", ".").replace('\\', "").len() as i128 + 1);
                }
                let ty = self.type_name()?;
                if paren {
                    self.expect(")", "after the type")?;
                }
                let (size, align) = self.measure(&ty, line)?;
                if w == "sizeof" { size as i128 } else { align as i128 }
            }
            T::Id(w @ ("offsetof" | "FIELD_OFFSET" | "UFIELD_OFFSET" | "__builtin_offsetof" | "RTL_SIZEOF_THROUGH_FIELD" | "RTL_FIELD_SIZE")) => {
                self.expect("(", "after offsetof")?;
                let ty = self.type_name()?;
                self.expect(",", "between type and field")?;
                let T::Id(field) = self.next() else { return Err(format!("line {line}: expected a field name")) };
                self.expect(")", "after the field")?;
                let (at, size) = self.field(&ty, field, line)?;
                (match w {
                    "RTL_SIZEOF_THROUGH_FIELD" => at + size,
                    "RTL_FIELD_SIZE" => size,
                    _ => at,
                }) as i128
            }
            T::Id(n) => {
                let n = if self.is("::") {
                    // `Color::Red`
                    while self.eat("::") {}
                    match self.next() {
                        T::Id(n) => n,
                        _ => n,
                    }
                } else {
                    n
                };
                match self.lookup(n) {
                    Some(v) => v,
                    None => return Err(format!("line {line}: '{n}' has no known value")),
                }
            }
            t => {
                self.at -= 1;
                return if t == T::End { self.err("the expression is unfinished") } else { self.err(format!("expected a number, found {}", self.shown())) };
            }
        };
        self.depth -= 1;
        Ok(v)
    }

    /// `((T *)0)->a.b`, the old way to say offsetof. Gives offset and size.
    fn null_member(&mut self, line: u32) -> Result<Option<(u64, u64)>, String> {
        let from = self.at;
        let mut open = 0;
        while self.eat("(") {
            open += 1;
        }
        let ty = if open > 0 && self.type_ahead() { self.type_name().ok() } else { None };
        let ty = ty.filter(|_| self.is(")") && self.ahead(1) == T::Num(0));
        let ty = ty.map(|t| if self.measure(&t, line).is_ok() { self.shape(&t) } else { t });
        let Some(Type::Pointer(ty)) = ty else {
            self.at = from;
            return Ok(None);
        };
        self.at += 2;
        open -= 1;
        let (mut at, mut size, mut ty) = (0, 0, *ty);
        loop {
            match (self.peek(), self.ahead(1)) {
                (T::Op(")"), _) if open > 0 => {
                    self.at += 1;
                    open -= 1;
                }
                (T::Op("->" | "."), T::Id(f)) => {
                    self.at += 2;
                    let (d, s, t) = self.member(&ty, f, line)?;
                    (at, size, ty) = (at + d, s, t);
                }
                (T::Op("["), T::Num(n)) if self.ahead(2) == T::Op("]") && matches!(ty, Type::Array(..)) => {
                    self.at += 3;
                    if let Type::Array(t, _) = ty {
                        size = self.measure(&t, line)?.0;
                        at += n.min(MAX_SIZE) * size;
                        ty = *t;
                    }
                }
                _ => break,
            }
        }
        Ok(Some((at, size)))
    }

    fn cast(&mut self, ty: &Type, v: i128, line: u32) -> Result<i128, String> {
        let (size, _) = self.measure(ty, line)?;
        let mut ty = ty.clone();
        for _ in 0..16 {
            ty = match &ty {
                Type::Named(n) => match self.index.get(n).map(|&i| &self.raw[i].kind) {
                    Some(RawKind::Alias(t)) => t.clone(),
                    Some(_) => break,
                    None => match self.known.get(n) {
                        Some(Def { kind: Kind::Alias(t), .. }) => t.clone(),
                        _ => match base(n, self.ptr) {
                            Some(t) => t,
                            None => break,
                        },
                    },
                },
                _ => break,
            };
        }
        Ok(match size {
            1 | 2 | 4 | 8 => {
                let raw = v as u64 & if size == 8 { u64::MAX } else { (1 << (size * 8)) - 1 };
                let shift = 64 - size as u32 * 8;
                if matches!(ty, Type::Prim(Prim::Int(_, true) | Prim::Char(1))) { (((raw << shift) as i64) >> shift) as i128 } else { raw as i128 }
            }
            _ => v,
        })
    }

    /// The value of a name: enum constant, `#define`, or something every header has.
    fn lookup(&mut self, name: &str) -> Option<i128> {
        if let Some(&v) = self.consts.get(name) {
            return Some(v as i64 as i128);
        }
        if let Some(&text) = self.defines.get(name) {
            // Cut off self-reference; anything still nested after that is nonsense.
            if self.depth > MAX_DEPTH - 8 || text.is_empty() {
                return None;
            }
            let mut lexer = Lexer::new(text, self.ptr);
            lexer.run().ok()?;
            let toks = std::mem::replace(&mut self.toks, lexer.toks);
            let at = std::mem::replace(&mut self.at, 0);
            let depth = self.depth;
            self.depth += 7;
            let v = self.expression().ok().filter(|_| self.peek() == T::End);
            (self.toks, self.at, self.depth) = (toks, at, depth);
            return v;
        }
        if let Some(c) = CONSTANTS.iter().find(|c| c.0 == name) {
            return Some(c.1 as i128);
        }
        if name == "GDI_HANDLE_BUFFER_SIZE" {
            return Some(if self.ptr == 8 { 60 } else { 34 });
        }
        self.known.libs.iter().flat_map(|l| &l.defs).find_map(|d| match &d.kind {
            Kind::Enum { values, .. } => values.iter().find(|v| *v.0 == *name).map(|v| v.1 as i128),
            _ => None,
        })
    }

    fn type_ahead(&self) -> bool {
        match self.peek() {
            T::Id(w) => {
                TAGS.contains(&w)
                    || matches!(w, "unsigned" | "signed" | "const" | "volatile" | "long" | "short" | "int" | "char" | "__int8" | "__int16" | "__int32" | "__int64" | "float" | "double" | "void" | "bool")
                    || !self.consts.contains_key(w) && !self.defines.contains_key(w) && (self.index.contains_key(w) || self.known.get(w).is_some() || base(w, self.ptr).is_some())
            }
            _ => false,
        }
    }

    fn type_name(&mut self) -> Result<Type, String> {
        let s = self.specifiers(None)?;
        Ok(self.declarator(s.ty)?.1)
    }

    // Layout. Runs on demand, so order of declaration does not matter.

    /// Turn a name into a type we have, by any convention. `None` if there is none.
    fn settle(&mut self, name: &Arc<str>) -> Option<Type> {
        if self.index.contains_key(name) || self.known.get(name).is_some() {
            return Some(Type::Named(name.clone()));
        }
        if let Some(t) = base(name, self.ptr) {
            // Keep the name: it says more than the number of bytes does.
            let keyword = name.bytes().all(|b| !b.is_ascii_uppercase()) && !matches!(t, Type::Prim(Prim::UnixTime(_)));
            if keyword {
                return Some(t);
            }
            self.declare(name.clone(), RawKind::Alias(t), 0, 0);
            return Some(Type::Named(name.clone()));
        }
        if let Some(&text) = self.defines.get(&**name)
            && self.depth < MAX_DEPTH - 8
        {
            // `#define REAL float`
            let mut p = Parser::new(text, self.ptr, self.known, false).ok()?;
            p.depth = self.depth + 7;
            let ty = p.type_name().ok().filter(|_| p.peek() == T::End)?;
            return match ty {
                Type::Named(n) if n != *name => {
                    self.depth += 7;
                    let t = self.settle(&n);
                    self.depth -= 7;
                    t
                }
                Type::Named(_) => None,
                t => Some(t),
            };
        }
        let (index, known, ptr) = (&self.index, self.known, self.ptr);
        variants(name, |n| index.get_key_value(n).map(|k| Type::Named(k.0.clone())).or_else(|| known.get(n).map(|d| Type::Named(d.name.clone()))).or_else(|| base(n, ptr)))
    }

    /// Settle every name in `ty`. Those behind pointers may stay unknown.
    fn resolve(&mut self, ty: &mut Type, line: u32, pointed: bool) -> Result<(), String> {
        match ty {
            Type::Named(n) => match self.settle(n) {
                Some(t) => *ty = t,
                None if pointed => {}
                None => {
                    let hint = similar(n, self.known).map_or(String::new(), |s| format!(". Did you mean {s}?"));
                    return Err(format!("line {line}: unknown type '{n}'{hint}"));
                }
            },
            Type::Pointer(t) => self.resolve(t, line, true)?,
            Type::Array(t, _) | Type::Counted(t, _) => self.resolve(t, line, pointed)?,
            Type::Offset(_, _, t) => self.resolve(t, line, true)?,
            _ => {}
        }
        Ok(())
    }

    /// Size and alignment.
    fn measure(&mut self, ty: &Type, line: u32) -> Result<(u64, u32), String> {
        Ok(match ty {
            Type::Prim(p) => (p.size() as u64, prim_align(*p)),
            Type::Pointer(_) => (self.ptr as u64, self.ptr as u32),
            Type::Function => (0, 1),
            Type::Offset(_, size, _) => (*size as u64, *size as u32),
            Type::List(..) => (2 * self.ptr as u64, self.ptr as u32),
            Type::Counted(t, _) => (0, self.measure(t, line)?.1),
            Type::Array(t, n) => {
                let (size, align) = self.measure(t, line)?;
                match size.checked_mul(*n as u64).filter(|&s| s <= MAX_SIZE) {
                    Some(s) => (s, align),
                    None => return Err(format!("line {line}: this array is too large")),
                }
            }
            Type::Named(n) => match self.index.get(n) {
                Some(&i) => {
                    if self.opaque(ty) {
                        return Err(format!("line {line}: '{n}' is declared, but not what is in it"));
                    }
                    self.layout(i, line)?;
                    match &self.state[i] {
                        State::Done(d) => (d.size as u64, d.align),
                        _ => return Err(format!("line {line}: '{n}' could not be laid out")),
                    }
                }
                None => match self.known.get(n) {
                    Some(d) => (d.size as u64, d.align),
                    None => {
                        let mut t = ty.clone();
                        self.resolve(&mut t, line, false)?;
                        if t == *ty && !self.index.contains_key(n) {
                            return Err(format!("line {line}: unknown type '{n}'"));
                        }
                        return self.measure(&t, line);
                    }
                },
            },
        })
    }

    fn field(&mut self, ty: &Type, name: &str, line: u32) -> Result<(u64, u64), String> {
        self.member(ty, name, line).map(|m| (m.0, m.1))
    }

    /// Offset, size and type of a field, looking into anonymous members.
    fn member(&mut self, ty: &Type, name: &str, line: u32) -> Result<(u64, u64, Type), String> {
        self.measure(ty, line)?;
        let mut stack = vec![(ty.clone(), 0u64)];
        let mut steps = 0;
        while let Some((ty, at)) = stack.pop() {
            steps += 1;
            let Type::Named(n) = &ty else { continue };
            let def = match self.index.get(n).map(|&i| &self.state[i]) {
                Some(State::Done(d)) => d,
                _ => match self.known.get(n) {
                    Some(d) => d,
                    None => continue,
                },
            };
            match &def.kind {
                Kind::Alias(t) if steps < 1000 => stack.push((t.clone(), at)),
                Kind::Struct(f) | Kind::Union(f) => {
                    if let Some(f) = f.iter().find(|f| *f.name == *name) {
                        let (at, ty) = (at + f.offset as u64, f.ty.clone());
                        let size = self.measure(&ty, line)?.0;
                        return Ok((at, size, ty));
                    }
                    stack.extend(f.iter().filter(|f| f.name.is_empty()).map(|f| (f.ty.clone(), at + f.offset as u64)));
                }
                _ => {}
            }
        }
        Err(format!("line {line}: there is no field '{name}'"))
    }

    fn layout(&mut self, i: usize, line: u32) -> Result<(), String> {
        match self.state[i] {
            State::Done(_) => return Ok(()),
            State::Busy => return Err(format!("line {line}: '{}' contains itself; did you mean a pointer to it?", self.raw[i].name)),
            State::Failed => return Err(format!("line {line}: '{}' could not be laid out", self.raw[i].name)),
            State::Waiting => {}
        }
        self.state[i] = State::Busy;
        let depth = self.depth;
        let r = self.deeper().and_then(|_| self.lay(i, line));
        self.depth = depth;
        match r {
            Ok(d) => {
                self.state[i] = State::Done(Box::new(d));
                Ok(())
            }
            Err(e) => {
                self.state[i] = State::Failed;
                Err(e)
            }
        }
    }

    fn lay(&mut self, i: usize, line: u32) -> Result<Def, String> {
        let name = self.raw[i].name.clone();
        let (pack, forced) = (self.raw[i].pack, self.raw[i].align);
        // What it demands of everything around it: that of its own and of all that is in its bytes.
        let mut demanded = forced;
        let own = if self.raw[i].line == 0 { line } else { self.raw[i].line };
        let mut kind = std::mem::replace(&mut self.raw[i].kind, RawKind::Opaque);
        let (kind, size, align) = match &mut kind {
            RawKind::Opaque => {
                self.raw[i].kind = kind;
                return Err(format!("line {line}: '{name}' is declared, but not what is in it"));
            }
            RawKind::Enum { flags, values, size } => (Kind::Enum { flags: *flags, values: std::mem::take(values), }, *size as u64, *size),
            RawKind::Alias(ty) => {
                let mut ty = ty.clone();
                // An alias to something unknown is still worth having: pointers to it can be shown.
                self.resolve(&mut ty, own, true)?;
                self.lengths(&ty, &[], own)?;
                let (size, align) = if self.opaque(&ty) { (0, 1) } else { self.measure(&ty, own)? };
                demanded = demanded.max(self.forced(&ty));
                (Kind::Alias(ty), size, align.max(forced))
            }
            RawKind::Record { union, fields, bases, vtable } => {
                let (union, vtable) = (*union, *vtable);
                let mut out: Vec<Field> = Vec::with_capacity(fields.len() + bases.len());
                let (mut at, mut align) = (0u64, 1u32);
                // The bitfield being filled: unit size, its offset, bits used.
                let mut unit: Option<(u64, u64, u64)> = None;
                let mut end = 0u64;
                // What is in it demands, other than the class itself.
                let mut inside = 1;
                let table = vtable && !bases.first().is_some_and(|(t, _)| self.polymorphic(t));
                if table {
                    out.push(Field { name: "__vfptr".into(), ty: Type::Pointer(Box::new(Type::Pointer(Box::new(Type::Function)))), offset: 0, bits: None });
                }
                for (mut ty, line) in std::mem::take(bases) {
                    self.resolve(&mut ty, line, false)?;
                    let (size, natural) = self.measure(&ty, line)?;
                    // Packing lowers a base like any field.
                    let firm = self.forced(&ty);
                    let a = natural.min(pack.max(firm));
                    inside = inside.max(firm);
                    align = align.max(a);
                    if self.empty(&ty) {
                        continue;
                    }
                    at = round(at, a);
                    // What comes next goes into the bytes that only an alignment put at its end.
                    let core = if let Type::Named(n) = self.shape(&ty) { self.index.get(&n).map_or(0, |&i| self.raw[i].core) } else { 0 };
                    out.push(Field { name: "".into(), ty, offset: at as u32, bits: None });
                    at += if core > 0 { core } else { size };
                    end = at;
                }
                for f in std::mem::take(fields) {
                    let mut ty = f.ty;
                    self.resolve(&mut ty, f.line, false)?;
                    if matches!(self.shape(&ty), Type::Prim(Prim::Void) | Type::Function) {
                        return Err(format!("line {}: '{}' cannot be void", f.line, f.name));
                    }
                    let (size, natural) = self.measure(&ty, f.line)?;
                    let firm = self.forced(&ty);
                    let a = natural.min(pack.max(firm)).max(f.align);
                    inside = inside.max(firm).max(f.align);
                    let start = if union { 0 } else { at };
                    if let Some(width) = f.bits {
                        if !matches!(size, 1 | 2 | 4 | 8) || matches!(ty, Type::Array(..) | Type::Pointer(_)) {
                            return Err(format!("line {}: bitfield '{}' must have an integer type", f.line, f.name));
                        }
                        if width > size * 8 {
                            return Err(format!("line {}: '{}' is {width} bits wide, but its type has only {}", f.line, f.name, size * 8));
                        }
                        if width == 0 {
                            // Ends the unit; the next field starts a new one.
                            unit = None;
                            continue;
                        }
                        let (_, offset, used) = match unit {
                            // MSVC shares a unit only between types of one size.
                            Some(u @ (s, _, used)) if !union && s == size && used + width <= size * 8 => u,
                            _ => (size, round(start, a), 0),
                        };
                        unit = Some((size, offset, used + width));
                        align = align.max(a);
                        at = offset + size;
                        end = end.max(at);
                        if !f.name.is_empty() {
                            out.push(Field { name: f.name.into(), ty, offset: offset as u32, bits: Some((used as u8, width as u8)) });
                        }
                        continue;
                    }
                    unit = None;
                    let offset = round(start, a);
                    align = align.max(a);
                    // MSVC makes room for one element of a union's flexible array.
                    let size = match &ty {
                        Type::Array(t, 0) if union => self.measure(t, f.line)?.0,
                        _ => size,
                    };
                    at = offset + size;
                    end = end.max(at);
                    if end > MAX_SIZE {
                        return Err(format!("line {}: '{name}' is too large", f.line));
                    }
                    out.push(Field { name: f.name.into(), ty, offset: offset as u32, bits: None });
                }
                demanded = demanded.max(inside);
                if table {
                    // MSVC lays out everything else first and then moves it out of the way of the pointer, by as much as
                    // keeps it aligned. With 4-byte pointers and a double that is 8.
                    let by = round(self.ptr as u64, align.max(inside));
                    out[1..].iter_mut().for_each(|f| f.offset += by as u32);
                    (end, align) = (end + by, align.max((self.ptr as u32).min(pack)));
                }
                for f in &out {
                    self.lengths(&f.ty, &out, own)?;
                }
                self.raw[i].core = round(end, if pack < 8 { align.min(pack) } else { align });
                let align = align.max(forced);
                let size = if out.is_empty() { 1 } else { round(end, align) };
                (if union { Kind::Union(out) } else { Kind::Struct(out) }, size, align)
            }
        };
        if size > MAX_SIZE {
            return Err(format!("line {own}: '{name}' is too large"));
        }
        self.raw[i].align = demanded;
        Ok(Def { name, kind, size: size as u32, align })
    }

    /// Whether lengths that stand in fields name fields there are.
    fn lengths(&mut self, ty: &Type, fields: &[Field], line: u32) -> Result<(), String> {
        match ty {
            Type::Counted(t, rule) => {
                for word in rule.split(|c: char| !c.is_alphanumeric() && c != '_').filter(|w| w.starts_with(|c: char| !c.is_ascii_digit())) {
                    let inherited = |p: &mut Self| fields.iter().any(|f| f.name.is_empty() && p.member(&f.ty, word, line).is_ok());
                    if !fields.iter().any(|f| *f.name == *word) && !inherited(self) {
                        return Err(format!("line {line}: '{word}' has no known value"));
                    }
                }
                self.lengths(t, fields, line)
            }
            Type::Pointer(t) | Type::Array(t, _) | Type::Offset(_, _, t) => self.lengths(t, fields, line),
            _ => Ok(()),
        }
    }

    /// Something that was only declared, or that nobody knows, perhaps behind aliases.
    fn opaque(&mut self, ty: &Type) -> bool {
        let mut ty = ty.clone();
        for _ in 0..32 {
            ty = match ty {
                Type::Named(n) => match self.index.get(&n) {
                    Some(&i) => match (&self.raw[i].kind, &self.state[i]) {
                        (_, State::Done(d)) => match &d.kind {
                            Kind::Alias(t) => t.clone(),
                            _ => return false,
                        },
                        (RawKind::Alias(t), State::Waiting) => t.clone(),
                        (RawKind::Opaque, State::Waiting) => return true,
                        _ => return false,
                    },
                    None if self.known.get(&n).is_some() => return false,
                    None => match self.settle(&n) {
                        Some(t) => t,
                        None => return true,
                    },
                },
                Type::Array(t, _) => *t,
                _ => return false,
            };
        }
        true
    }

    fn shape(&self, ty: &Type) -> Type {
        let mut ty = ty.clone();
        for _ in 0..32 {
            let Type::Named(n) = &ty else { break };
            ty = match self.index.get(n).map(|&i| &self.state[i]) {
                Some(State::Done(d)) => match &d.kind {
                    Kind::Alias(t) => t.clone(),
                    _ => break,
                },
                Some(_) => break,
                None => return self.known.strip(&ty).clone(),
            };
        }
        ty
    }

    /// Alignment demanded with `__declspec(align)`, by the type itself or by anything in its bytes, which packing
    /// does not lower. The type has been laid out.
    fn forced(&self, ty: &Type) -> u32 {
        match ty {
            Type::Array(t, _) => self.forced(t),
            Type::Named(n) => match self.index.get(n) {
                Some(&i) => self.raw[i].align,
                // Nobody says it there, but nothing else comes to more than 8.
                None => {
                    let below = if let Type::Named(n) = self.known.strip(ty) { self.known.get(n) } else { None };
                    self.known.get(n).into_iter().chain(below).map(|d| d.align).filter(|a| *a > 8).max().unwrap_or(1)
                }
            },
            _ => 1,
        }
    }

    fn polymorphic(&mut self, ty: &Type) -> bool {
        let mut ty = ty.clone();
        for _ in 0..32 {
            if self.measure(&ty, 1).is_err() {
                return false;
            }
            let Type::Named(n) = self.shape(&ty) else { return false };
            let def = match self.index.get(&n).map(|&i| &self.state[i]) {
                Some(State::Done(d)) => &**d,
                _ => match self.known.get(&n) {
                    Some(d) => d,
                    None => return false,
                },
            };
            let Kind::Struct(fields) = &def.kind else { return false };
            match fields.first() {
                Some(f) if f.name.contains("vfptr") || &*f.name == "lpVtbl" => return true,
                Some(f) if f.name.is_empty() => ty = f.ty.clone(),
                _ => return false,
            }
        }
        false
    }

    fn empty(&self, ty: &Type) -> bool {
        let Type::Named(n) = self.shape(ty) else { return false };
        let def = match self.index.get(&n).map(|&i| &self.state[i]) {
            Some(State::Done(d)) => Some(&**d),
            _ => self.known.get(&n),
        };
        matches!(def, Some(Def { kind: Kind::Struct(f), .. }) if f.is_empty())
    }

    fn finish(&mut self, name: &str) -> Result<TypeLib, String> {
        self.depth = 0;
        let mut i = 0;
        // Laying out may add aliases for base types, so the end moves.
        while i < self.raw.len() {
            let line = self.raw[i].line;
            if !matches!(self.raw[i].kind, RawKind::Opaque) || !matches!(self.state[i], State::Waiting) {
                match self.layout(i, line) {
                    Ok(()) => {}
                    Err(e) if self.lenient => self.problems.push(e),
                    Err(e) => return Err(e),
                }
            }
            i += 1;
        }
        let mut lib = TypeLib::new(name, self.ptr);
        let mut defs: Vec<Option<Def>> = self.state.drain(..).map(|s| if let State::Done(d) = s { Some(*d) } else { None }).collect();
        // `typedef struct _X {} X`: X is the name people know, so let it be the struct and `_X` the alias.
        let mut renamed: HashMap<Arc<str>, Arc<str>> = HashMap::new();
        for i in 0..defs.len() {
            let Some(Def { name: nice, kind: Kind::Alias(Type::Named(tag)), .. }) = &defs[i] else { continue };
            let plain = tag.starts_with('_') || tag.starts_with("tag") || tag.eq_ignore_ascii_case(nice) && tag.bytes().any(|b| b.is_ascii_lowercase());
            let Some(&t) = self.index.get(tag).filter(|_| plain && !nice.starts_with('_') && !renamed.contains_key(tag) && !renamed.contains_key(nice)) else { continue };
            if t == i || !matches!(&defs[t], Some(d) if !matches!(d.kind, Kind::Alias(_))) {
                continue;
            }
            let (nice, tag) = (nice.clone(), tag.clone());
            renamed.insert(tag.clone(), nice.clone());
            defs.swap(i, t);
            if let Some(d) = &mut defs[i] {
                d.name = nice.clone();
            }
            if let Some(d) = &mut defs[t] {
                d.name = tag;
                d.kind = Kind::Alias(Type::Named(nice));
            }
        }
        fn rename(ty: &mut Type, map: &HashMap<Arc<str>, Arc<str>>) {
            match ty {
                Type::Named(n) => {
                    if let Some(to) = map.get(n) {
                        *n = to.clone();
                    }
                }
                Type::List(n, _) => {
                    if let Some(to) = map.get(n) {
                        *n = to.clone();
                    }
                }
                Type::Pointer(t) | Type::Array(t, _) | Type::Offset(_, _, t) | Type::Counted(t, _) => rename(t, map),
                _ => {}
            }
        }
        for mut d in defs.into_iter().flatten() {
            match &mut d.kind {
                _ if renamed.is_empty() => {}
                Kind::Struct(f) | Kind::Union(f) => f.iter_mut().for_each(|f| rename(&mut f.ty, &renamed)),
                Kind::Alias(t) => rename(t, &renamed),
                Kind::Enum { .. } => {}
            }
            lib.insert(d);
        }
        Ok(lib)
    }
}

fn prim_align(p: Prim) -> u32 {
    match p {
        Prim::Guid => 4,
        Prim::Void => 1,
        p => p.size().max(1) as u32,
    }
}
